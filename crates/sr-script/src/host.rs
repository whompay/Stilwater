// SPDX-License-Identifier: Apache-2.0
//! `ScriptHost`: one Lua 5.1 state running the game's scripts.
//!
//! Model (inferred from `ug_lib.lua`, see docs/sr-script.md):
//! - Scripts are Lua 5.0 source; Lua 5.1 with `LUA_COMPAT_VARARG` (the
//!   vendored default) gives the implicit `arg` table they rely on.
//! - Script threads: `thread_new(name, ...)` -> native
//!   `thread_new_do(name, argtable)` returns a handle; `thread_yield()`
//!   suspends until the next frame; `delay(s)` is Lua: it loops
//!   `thread_yield()` + `elapsed += delay_do()` until
//!   `delay_check_done(elapsed, s)`. So `delay_do()` = frame dt.
//!   We implement threads as Lua coroutines, resumed once per `tick(dt)`.
//! - Natives are plain globals. Rust registers them with
//!   [`ScriptHost::register`]. Any other global that is *called* somewhere
//!   in a loaded script and never defined in Lua resolves (via a `__index`
//!   metamethod on `_G`) to a logging stub returning nil (`true` for
//!   names ending in `_check_done`, so completion polls finish).
//! - A per-resume instruction budget kills threads that loop without
//!   yielding (the game would hang there; we log and drop the thread).

use crate::analysis;
use mlua::{Function, HookTriggers, Lua, MultiValue, Table, Thread, ThreadStatus, Value, VmState};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

/// Source provider: script file name (e.g. `ug_lib.lua`) -> bytes.
pub type SourceFn = Box<dyn Fn(&str) -> Option<Vec<u8>>>;

/// One log line produced by the host (stub calls, script messages, errors).
#[derive(Clone, Debug)]
pub struct LogEntry {
    pub frame: u64,
    pub time: f64,
    pub thread: String,
    pub text: String,
}

struct ScriptThread {
    handle: i64,
    name: String,
    co: Thread,
    start_args: Option<Vec<Value>>,
}

#[derive(Default)]
struct State {
    threads: Vec<ScriptThread>,
    pending: Vec<ScriptThread>,
    live: HashSet<i64>,
    next_handle: i64,
    dt: f64,
    time: f64,
    frame: u64,
    current: String,
    /// Native name -> call count (registered and stubbed).
    calls: BTreeMap<String, u64>,
    stubbed: HashSet<String>,
    /// Names called somewhere in loaded sources (candidates for stubs).
    called: HashSet<String>,
    log: Vec<LogEntry>,
    log_limit: usize,
    loaded: Vec<String>,
    errors: Vec<String>,
    instr: u64,
    instr_limit: u64,
}

impl State {
    fn push_log(&mut self, text: String) {
        log::debug!("[{:.2} {}] {}", self.time, self.current, text);
        if self.log.len() < self.log_limit {
            self.log.push(LogEntry { frame: self.frame, time: self.time, thread: self.current.clone(), text });
        }
    }
}

/// Short printable form of a Lua value for logs.
pub fn show(v: &Value) -> String {
    match v {
        Value::Nil => "nil".into(),
        Value::Boolean(b) => b.to_string(),
        Value::Integer(i) => i.to_string(),
        Value::Number(n) => format!("{n}"),
        Value::String(s) => format!("{:?}", s.to_string_lossy()),
        Value::Table(t) => format!("{{#{}}}", t.raw_len()),
        Value::Function(_) => "<function>".into(),
        other => format!("<{}>", other.type_name()),
    }
}

fn show_args(a: &MultiValue) -> String {
    a.iter().map(show).collect::<Vec<_>>().join(", ")
}

/// Lua prelude installed before any game script.
const PRELUDE: &str = r#"
function thread_yield() coroutine.yield() end
"#;

pub struct ScriptHost {
    lua: Lua,
    st: Rc<RefCell<State>>,
    source: SourceFn,
}

impl ScriptHost {
    /// New host; `source` resolves script names for loading and `include`.
    pub fn new(source: SourceFn) -> mlua::Result<Self> {
        let lua = Lua::new();
        let st = Rc::new(RefCell::new(State {
            next_handle: 1,
            log_limit: 200_000,
            instr_limit: 50_000_000,
            current: "main".into(),
            ..Default::default()
        }));
        let host = Self { lua, st, source };
        host.install_core()?;
        crate::defaults::install(&host)?;
        Ok(host)
    }

    /// Host backed by the packfiles (`misc`, `misc2`, ...).
    pub fn from_packset(packs: std::sync::Arc<sr_formats::vpp::PackSet>) -> mlua::Result<Self> {
        Self::new(Box::new(move |n| packs.read(n).ok()))
    }

    pub fn lua(&self) -> &Lua {
        &self.lua
    }

    fn install_core(&self) -> mlua::Result<()> {
        let lua = &self.lua;
        lua.load(PRELUDE).set_name("=prelude").exec()?;
        // Watchdog.
        let st = self.st.clone();
        lua.set_global_hook(HookTriggers::new().every_nth_instruction(1000), move |_, _| {
            let mut s = st.borrow_mut();
            s.instr += 1000;
            if s.instr > s.instr_limit {
                s.instr = 0;
                return Err(mlua::Error::RuntimeError("instruction budget exceeded (loop without thread_yield?)".into()));
            }
            Ok(VmState::Continue)
        })?;

        // Stub resolution: _G.__index.
        let stubs = lua.create_table()?;
        lua.set_named_registry_value("sw_stubs", stubs)?;
        let st = self.st.clone();
        let index = lua.create_function(move |lua, (_g, k): (Table, Value)| {
            let Value::String(k) = k else { return Ok(Value::Nil) };
            let name = k.to_string_lossy().to_string();
            if !st.borrow().called.contains(&name) {
                return Ok(Value::Nil);
            }
            let stubs: Table = lua.named_registry_value("sw_stubs")?;
            if let Value::Function(f) = stubs.raw_get::<Value>(name.as_str())? {
                return Ok(Value::Function(f));
            }
            st.borrow_mut().stubbed.insert(name.clone());
            let st2 = st.clone();
            let n2 = name.clone();
            // `*_check_done` polls (cutscene_play_check_done, ...) report
            // completion so waits finish; everything else returns nil.
            let ret = if name.ends_with("_check_done") { Value::Boolean(true) } else { Value::Nil };
            let f = lua.create_function(move |_, args: MultiValue| {
                let mut s = st2.borrow_mut();
                *s.calls.entry(n2.clone()).or_default() += 1;
                let line = format!("stub {}({})", n2, show_args(&args));
                s.push_log(line);
                Ok(ret.clone())
            })?;
            stubs.raw_set(name.as_str(), f.clone())?;
            Ok(Value::Function(f))
        })?;
        let mt = lua.create_table()?;
        mt.raw_set("__index", index)?;
        lua.globals().set_metatable(Some(mt))?;

        // Core natives.
        let st = self.st.clone();
        self.register("delay_do", move |_, _| Ok(MultiValue::from_iter([Value::Number(st.borrow().dt)])))?;
        self.register("delay_check_done", |_, a| {
            let e = a.get(0).and_then(num).unwrap_or(0.0);
            let d = a.get(1).and_then(num).unwrap_or(0.0);
            Ok(MultiValue::from_iter([Value::Boolean(e >= d)]))
        })?;
        let st = self.st.clone();
        let spawn = move |lua: &Lua, a: MultiValue| -> mlua::Result<MultiValue> {
            let name = a.get(0).map(|v| match v {
                Value::String(s) => s.to_string_lossy().to_string(),
                other => show(other),
            });
            let Some(name) = name else { return Ok(MultiValue::new()) };
            let args: Vec<Value> = match a.get(1) {
                Some(Value::Table(t)) => t.clone().sequence_values::<Value>().collect::<mlua::Result<_>>()?,
                _ => vec![],
            };
            match spawn_thread(lua, &st, &name, args)? {
                Some(h) => Ok(MultiValue::from_iter([Value::Integer(h)])),
                None => Ok(MultiValue::new()),
            }
        };
        let spawn = Rc::new(spawn);
        let s1 = spawn.clone();
        self.register("thread_new_do", move |l, a| s1(l, a))?;
        // Cutscene-shot threads: start immediately (no cutscene clock yet).
        let s2 = spawn.clone();
        self.register("thread_new_cutscene_shot_do", move |l, mut a| {
            let v: Vec<Value> = a.drain(..).collect();
            let mut m = MultiValue::new();
            if let Some(n) = v.first() {
                m.push_back(n.clone());
            }
            if let Some(t) = v.get(2) {
                m.push_back(t.clone());
            }
            s2(l, m)
        })?;
        let st = self.st.clone();
        self.register("thread_kill", move |_, a| {
            if let Some(h) = a.get(0).and_then(num) {
                st.borrow_mut().live.remove(&(h as i64));
            }
            Ok(MultiValue::new())
        })?;
        let st = self.st.clone();
        self.register("thread_check_done", move |_, a| {
            let done = a.get(0).and_then(num).is_none_or(|h| !st.borrow().live.contains(&(h as i64)));
            Ok(MultiValue::from_iter([Value::Boolean(done)]))
        })?;
        self.register("sizeof_table_do", |_, a| {
            // Called as sizeof_table_do(arg) where arg = {tbl, n=1}.
            let n = match a.get(0) {
                Some(Value::Table(args)) => match args.raw_get::<Value>(1)? {
                    Value::Table(t) => {
                        let l = t.raw_len();
                        if l > 0 { l } else { t.pairs::<Value, Value>().count() }
                    }
                    _ => 0,
                },
                _ => 0,
            };
            Ok(MultiValue::from_iter([Value::Integer(n as i64)]))
        })?;
        self.register("is_demo_execution", |_, _| Ok(MultiValue::from_iter([Value::Boolean(false)])))?;
        Ok(())
    }

    /// Register (or replace) a native. Calls are counted in [`Self::call_counts`].
    pub fn register<F>(&self, name: &str, f: F) -> mlua::Result<()>
    where
        F: Fn(&Lua, MultiValue) -> mlua::Result<MultiValue> + 'static,
    {
        let st = self.st.clone();
        let n = name.to_string();
        let func = self.lua.create_function(move |lua, args: MultiValue| {
            *st.borrow_mut().calls.entry(n.clone()).or_default() += 1;
            f(lua, args)
        })?;
        self.lua.globals().raw_set(name, func)
    }

    /// Register a native that only logs its arguments (like a stub, but
    /// explicit) and returns the given values.
    pub fn register_logged(&self, name: &str, ret: Vec<Value>) -> mlua::Result<()> {
        let st = self.st.clone();
        let n = name.to_string();
        self.register(name, move |_, a| {
            st.borrow_mut().push_log(format!("{}({})", n, show_args(&a)));
            Ok(MultiValue::from_iter(ret.clone()))
        })
    }

    fn read_source(&self, name: &str) -> Option<String> {
        (self.source)(name).map(|b| crate::decode_source(&b))
    }

    /// Compile without running (syntax check).
    pub fn compile(&self, name: &str, src: &str) -> mlua::Result<Function> {
        self.lua.load(crate::compat::rewrite(src).as_ref()).set_name(format!("@{name}")).into_function()
    }

    /// Load and run a script's top-level chunk (defines its functions).
    pub fn load_script(&self, name: &str) -> mlua::Result<()> {
        let src = self.read_source(name).ok_or_else(|| mlua::Error::RuntimeError(format!("script not found: {name}")))?;
        self.load_source(name, &src)
    }

    /// Like [`Self::load_script`] with explicit source.
    pub fn load_source(&self, name: &str, src: &str) -> mlua::Result<()> {
        {
            let info = analysis::analyse(name, src);
            let mut s = self.st.borrow_mut();
            for c in info.calls {
                if !analysis::LUA_BUILTINS.contains(&c.name.as_str()) {
                    s.called.insert(c.name);
                }
            }
            s.loaded.push(name.to_string());
        }
        let f = self.compile(name, src)?;
        self.st.borrow_mut().instr = 0;
        f.call::<()>(())
    }

    /// Install `include(file)` (used by level scripts) backed by the source
    /// provider. Must be called after construction if scripts use include.
    pub fn install_include(self: &Rc<Self>) -> mlua::Result<()> {
        let weak = Rc::downgrade(self);
        let st = self.st.clone();
        self.register("include", move |_, a| {
            let name = match a.get(0) {
                Some(Value::String(s)) => s.to_string_lossy().to_string(),
                _ => return Ok(MultiValue::new()),
            };
            st.borrow_mut().push_log(format!("include({name:?})"));
            if let Some(h) = weak.upgrade()
                && let Err(e) = h.load_script(&name)
            {
                let msg = format!("include {name}: {e}");
                let mut s = st.borrow_mut();
                s.push_log(msg.clone());
                s.errors.push(msg);
            }
            Ok(MultiValue::new())
        })
    }

    /// Start `func_name` as a script thread; it first runs on the next tick.
    pub fn spawn(&self, func_name: &str, args: Vec<Value>) -> mlua::Result<Option<i64>> {
        spawn_thread(&self.lua, &self.st, func_name, args)
    }

    /// Call a global function the way the engine calls init functions:
    /// as a thread resumed immediately; if it yields it keeps running
    /// on later ticks.
    pub fn call_now(&self, func_name: &str) -> mlua::Result<Option<i64>> {
        let h = self.spawn(func_name, vec![])?;
        if h.is_some() {
            let t = self.st.borrow_mut().pending.pop().expect("just spawned");
            let keep = self.resume(t);
            if let Some(t) = keep {
                self.st.borrow_mut().threads.push(t);
            }
        }
        Ok(h)
    }

    /// Resume one thread; returns it back if still alive.
    fn resume(&self, mut t: ScriptThread) -> Option<ScriptThread> {
        if !self.st.borrow().live.contains(&t.handle) {
            return None;
        }
        {
            let mut s = self.st.borrow_mut();
            s.current = t.name.clone();
            s.instr = 0;
        }
        let args = t.start_args.take().unwrap_or_default();
        let r = t.co.resume::<MultiValue>(MultiValue::from_iter(args));
        let mut s = self.st.borrow_mut();
        let name = std::mem::replace(&mut s.current, "main".into());
        match r {
            Err(e) => {
                let msg = format!("thread {name} error: {e}");
                s.push_log(msg.clone());
                s.errors.push(msg);
                s.live.remove(&t.handle);
                None
            }
            Ok(_) if t.co.status() == ThreadStatus::Resumable && s.live.contains(&t.handle) => Some(t),
            Ok(_) => {
                s.live.remove(&t.handle);
                None
            }
        }
    }

    /// Advance the world by `dt` seconds: resume every live thread once.
    pub fn tick(&self, dt: f64) {
        let threads = {
            let mut s = self.st.borrow_mut();
            s.dt = dt;
            s.time += dt;
            s.frame += 1;
            let mut t = std::mem::take(&mut s.threads);
            t.append(&mut s.pending);
            t
        };
        let mut keep = Vec::with_capacity(threads.len());
        for t in threads {
            if let Some(t) = self.resume(t) {
                keep.push(t);
            }
        }
        let mut s = self.st.borrow_mut();
        keep.append(&mut s.threads); // threads started via call_now during tick
        s.threads = keep;
    }

    /// Run `seconds` of simulated time at a fixed step.
    pub fn run_for(&self, seconds: f64, dt: f64) {
        let n = (seconds / dt).ceil() as usize;
        for _ in 0..n {
            self.tick(dt);
        }
    }

    pub fn live_threads(&self) -> Vec<String> {
        let s = self.st.borrow();
        s.threads.iter().chain(s.pending.iter()).filter(|t| s.live.contains(&t.handle)).map(|t| t.name.clone()).collect()
    }
    pub fn call_counts(&self) -> BTreeMap<String, u64> {
        self.st.borrow().calls.clone()
    }
    /// Names that resolved to stubs so far.
    pub fn stubbed(&self) -> Vec<String> {
        let mut v: Vec<_> = self.st.borrow().stubbed.iter().cloned().collect();
        v.sort();
        v
    }
    pub fn log(&self) -> Vec<LogEntry> {
        self.st.borrow().log.clone()
    }
    pub fn errors(&self) -> Vec<String> {
        self.st.borrow().errors.clone()
    }
    pub fn loaded(&self) -> Vec<String> {
        self.st.borrow().loaded.clone()
    }
    pub fn time(&self) -> f64 {
        self.st.borrow().time
    }
    pub fn set_instruction_limit(&self, n: u64) {
        self.st.borrow_mut().instr_limit = n;
    }
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        Value::String(s) => s.to_str().ok()?.trim().parse().ok(),
        _ => None,
    }
}

fn spawn_thread(lua: &Lua, st: &Rc<RefCell<State>>, name: &str, args: Vec<Value>) -> mlua::Result<Option<i64>> {
    let f = lua.globals().raw_get::<Value>(name)?;
    let Value::Function(f) = f else {
        st.borrow_mut().push_log(format!("thread_new: no Lua function {name:?}"));
        return Ok(None);
    };
    let co = lua.create_thread(f)?;
    let mut s = st.borrow_mut();
    let handle = s.next_handle;
    s.next_handle += 1;
    s.live.insert(handle);
    s.push_log(format!("thread_new {name} -> {handle}"));
    s.pending.push(ScriptThread { handle, name: name.to_string(), co, start_args: Some(args) });
    Ok(Some(handle))
}

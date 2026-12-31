// SPDX-License-Identifier: Apache-2.0
//! mods175: the sandbox for mods' Lua scripts (scripts/main.lua). Mods come from strangers, so a script gets its own small Lua state:
//! * only base functions, `table`, `math` and safe parts of `string`; no os, io, package, debug, coroutine, no load / require /
//!   dofile / string.dump (no files, no programs, no bytecode), no pcall (it could swallow the time limit);
//! * a memory limit, and an instruction limit per call: a script that loops forever is stopped, the game goes on;
//! * it never touches the engine: it reads a snapshot and asks for actions ([`Cmd`]), which mods175_app.rs checks and does.
//!
//! Script API (table `stilwater`, guide: docs/MODDING.md): functions the script may define: on_start(), on_tick(dt), on_key(key).

use mlua::{ChunkMode, Function, HookTriggers, Lua, LuaOptions, StdLib, Value, VmState};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const MEM_LIMIT: usize = 16 << 20;
/// Instructions for main.lua itself + on_start.
pub const START_BUDGET: u64 = 5_000_000;
/// Instructions per on_tick / on_key (well under half a millisecond).
pub const TICK_BUDGET: u64 = 50_000;
/// Actions per call.
const MAX_CMDS: usize = 32;
const MAX_TEXT: usize = 300;

/// What a script asks the game to do. Numbers are finite, texts are short and clean.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Message(String),
    Prompt(String),
    Log(String),
    Teleport([f32; 3], f32),
    Cash(i64),
    Heal,
    SetHour(f32),
    Person { kind: String, at: [f32; 3], facing: f32, hostile: bool },
    Car { at: [f32; 3], facing: f32 },
}
/// What a script can read.
#[derive(Clone, Copy, Debug, Default)]
pub struct Snap {
    pub pos: [f32; 3],
    pub facing: f32,
    pub health: f32,
    pub cash: i64,
    pub in_vehicle: bool,
    pub hour: f32,
}

pub struct Script {
    pub id: String,
    lua: Lua,
    left: Rc<Cell<i64>>,
    cmds: Rc<RefCell<Vec<Cmd>>>,
    snap: Rc<RefCell<Snap>>,
    dead: bool,
}

fn text(s: &mlua::String) -> String {
    s.to_string_lossy().chars().map(|c| if c.is_control() { ' ' } else { c }).take(MAX_TEXT).collect()
}
fn bad(m: &str) -> mlua::Error {
    mlua::Error::RuntimeError(m.to_owned())
}
fn num(v: f64) -> mlua::Result<f32> {
    if v.is_finite() && v.abs() < 1.0e6 { Ok(v as f32) } else { Err(bad("number out of range")) }
}

impl Script {
    /// Load main.lua (source text only) and run it once.
    pub fn new(id: &str, src: &[u8]) -> Result<Script, String> {
        let build = || -> mlua::Result<Script> {
            let lua = Lua::new_with(StdLib::TABLE | StdLib::STRING | StdLib::MATH, LuaOptions::default())?;
            let g = lua.globals();
            // keep-list: everything else in _G goes
            let keep = ["_G", "_VERSION", "assert", "error", "ipairs", "next", "pairs", "rawequal", "rawget", "rawset", "select", "setmetatable", "getmetatable", "tonumber", "tostring", "type", "unpack", "table", "string", "math"];
            let mut names = Vec::new();
            for p in g.pairs::<Value, Value>() {
                names.push(p?.0);
            }
            for n in names {
                if !matches!(&n, Value::String(s) if keep.contains(&s.to_string_lossy().as_str())) {
                    g.raw_set(n, Value::Nil)?;
                }
            }
            // string: no bytecode, no patterns (a pattern can run for minutes inside C, out of reach of the limit)
            let st: mlua::Table = g.get("string")?;
            for n in ["dump", "find", "match", "gmatch", "gfind", "gsub", "rep"] {
                st.raw_set(n, Value::Nil)?;
            }
            st.raw_set("rep", lua.create_function(|_, (s, n): (mlua::String, i64)| {
                let n = n.max(0) as usize;
                if s.as_bytes().len().saturating_mul(n) > 1 << 20 { return Err(bad("string.rep: too long")); }
                Ok(if s.as_bytes().is_empty() { String::new() } else { s.to_string_lossy().repeat(n) })
            })?)?;
            st.raw_set("find", lua.create_function(|_, (s, t): (mlua::String, mlua::String)| {
                Ok(s.to_string_lossy().find(&t.to_string_lossy()).map(|i| i as i64 + 1)) // plain text, not a pattern
            })?)?;
            lua.set_memory_limit(MEM_LIMIT)?;
            let left = Rc::new(Cell::new(START_BUDGET as i64));
            let l = left.clone();
            lua.set_global_hook(HookTriggers::new().every_nth_instruction(500), move |_, _| {
                l.set(l.get() - 500);
                if l.get() < 0 { Err(bad("the script ran too long (endless loop?)")) } else { Ok(VmState::Continue) }
            })?;
            let s = Script { id: id.to_owned(), lua, left, cmds: Rc::default(), snap: Rc::default(), dead: false };
            s.api()?;
            Ok(s)
        };
        let mut s = build().map_err(|e| e.to_string())?;
        let r = s.lua.load(src).set_name("=main.lua").set_mode(ChunkMode::Text).exec();
        if let Err(e) = r {
            s.dead = true;
            return Err(short(&e));
        }
        Ok(s)
    }

    fn api(&self) -> mlua::Result<()> {
        let lua = &self.lua;
        let t = lua.create_table()?;
        let push = |c: &Rc<RefCell<Vec<Cmd>>>, x: Cmd| -> mlua::Result<()> {
            let mut c = c.borrow_mut();
            if c.len() >= MAX_CMDS { return Err(bad("too many actions at once")); }
            c.push(x);
            Ok(())
        };
        macro_rules! cmd {
            ($name:literal, $args:ty, $f:expr) => {{
                let c = self.cmds.clone();
                let f: fn($args) -> mlua::Result<Cmd> = $f;
                t.raw_set($name, lua.create_function(move |_, a: $args| push(&c, f(a)?))?)?;
            }};
        }
        cmd!("message", mlua::String, |s| Ok(Cmd::Message(text(&s))));
        cmd!("prompt", mlua::String, |s| Ok(Cmd::Prompt(text(&s))));
        cmd!("log", mlua::String, |s| Ok(Cmd::Log(text(&s))));
        cmd!("teleport", (f64, f64, f64, Option<f64>), |(x, y, z, f)| Ok(Cmd::Teleport([num(x)?, num(y)?, num(z)?], num(f.unwrap_or(0.0))?)));
        cmd!("give_cash", f64, |n| if n.is_finite() { Ok(Cmd::Cash(n.clamp(-100_000.0, 100_000.0) as i64)) } else { Err(bad("give_cash: not a number")) });
        cmd!("heal", (), |()| Ok(Cmd::Heal));
        cmd!("set_hour", f64, |h| Ok(Cmd::SetHour(num(h)?.rem_euclid(24.0))));
        cmd!("spawn_car", (f64, f64, f64, Option<f64>), |(x, y, z, f)| Ok(Cmd::Car { at: [num(x)?, num(y)?, num(z)?], facing: num(f.unwrap_or(0.0))? }));
        cmd!("spawn_person", (mlua::String, f64, f64, f64, Option<f64>, Option<bool>), |(k, x, y, z, f, h)| {
            let kind = text(&k);
            if !valid_type(&kind) { return Err(bad("spawn_person: not a character type")); }
            Ok(Cmd::Person { kind, at: [num(x)?, num(y)?, num(z)?], facing: num(f.unwrap_or(0.0))?, hostile: h.unwrap_or(false) })
        });
        let s = self.snap.clone();
        t.raw_set("player", lua.create_function(move |lua, ()| {
            let s = *s.borrow();
            let p = lua.create_table()?;
            for (k, v) in [("x", s.pos[0]), ("y", s.pos[1]), ("z", s.pos[2]), ("facing", s.facing), ("health", s.health)] {
                p.raw_set(k, v)?;
            }
            p.raw_set("cash", s.cash)?;
            p.raw_set("in_vehicle", s.in_vehicle)?;
            Ok(p)
        })?)?;
        let s = self.snap.clone();
        t.raw_set("distance_to", lua.create_function(move |_, (x, y, z): (f64, f64, f64)| {
            let p = s.borrow().pos;
            Ok(((p[0] as f64 - x).powi(2) + (p[1] as f64 - y).powi(2) + (p[2] as f64 - z).powi(2)).sqrt())
        })?)?;
        let s = self.snap.clone();
        t.raw_set("hour", lua.create_function(move |_, ()| Ok(s.borrow().hour))?)?;
        t.raw_set("game", "sr1")?;
        t.raw_set("api", 1)?;
        lua.globals().raw_set("stilwater", t)
    }

    /// Call a function of the script, if it has it. Err = the script is stopped until the next game start.
    pub fn call(&mut self, f: &str, arg: Option<Arg>, snap: Snap) -> Result<Vec<Cmd>, String> {
        if self.dead {
            return Ok(Vec::new());
        }
        *self.snap.borrow_mut() = snap;
        self.left.set(if f == "on_start" { START_BUDGET } else { TICK_BUDGET } as i64);
        let r = match self.lua.globals().raw_get::<Value>(f) {
            Ok(Value::Function(fun)) => run(&fun, arg),
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        };
        let cmds = std::mem::take(&mut *self.cmds.borrow_mut());
        match r {
            Ok(()) => Ok(cmds),
            Err(e) => {
                self.dead = true;
                Err(format!("{f}: {}", short(&e)))
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum Arg {
    Num(f32),
    Str(String),
}
fn run(f: &Function, a: Option<Arg>) -> mlua::Result<()> {
    match a {
        None => f.call::<()>(()),
        Some(Arg::Num(n)) => f.call::<()>(n),
        Some(Arg::Str(s)) => f.call::<()>(s),
    }
}
/// First line of a Lua error.
fn short(e: &mlua::Error) -> String {
    let t = match e {
        mlua::Error::CallbackError { cause, .. } => cause.to_string(),
        e => e.to_string(),
    };
    t.lines().next().unwrap_or("script error").chars().take(200).collect()
}
/// A character type name as the game writes them (it goes into generated mission files).
pub fn valid_type(s: &str) -> bool {
    (3..=48).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(src: &str) -> Script {
        Script::new("t", src.as_bytes()).unwrap_or_else(|e| panic!("{src}: {e}"))
    }
    fn err(src: &str) -> String {
        Script::new("t", src.as_bytes()).err().unwrap_or_else(|| panic!("{src}: was allowed"))
    }

    #[test]
    fn mods175_lua_has_no_way_out() {
        ok("for _, n in ipairs({'os','io','package','debug','require','dofile','loadfile','load','loadstring','module','pcall','xpcall','coroutine','collectgarbage','getfenv','setfenv','newproxy','print','ffi','jit'}) do assert(_G[n] == nil, n) end \
            assert(string.dump == nil and string.gsub == nil and string.match == nil and string.gmatch == nil and string.format('%d', 5) == '5') \
            assert(string.find('abc.d', '.') == 4 and ('x'):rep(3) == 'xxx' and ('ab'):upper() == 'AB')");
        for s in ["os.exit()", "io.open('x')", "require('x')", "loadstring('x=1')()", "debug.getregistry()", "string.dump(function() end)"] {
            err(s);
        }
        // bytecode is refused
        assert!(Script::new("t", b"\x1bLua\x51\x00\x01\x04\x08\x04\x08\x00").is_err());
    }

    #[test]
    fn mods175_lua_endless_loops_stop() {
        assert!(err("while true do end").contains("too long"));
        assert!(err("local function f() return f() end f()").contains("too long"));
        err("local function f() f() end f()"); // stack
        let mut s = ok("function on_tick(dt) while true do end end");
        let t = std::time::Instant::now();
        assert!(s.call("on_tick", Some(Arg::Num(0.1)), Snap::default()).unwrap_err().contains("too long"));
        assert!(t.elapsed().as_millis() < 500);
        assert_eq!(s.call("on_tick", None, Snap::default()), Ok(vec![])); // stopped for good
    }

    #[test]
    fn mods175_lua_memory_is_limited() {
        err("local t = {} for i = 1, 1e9 do t[i] = 'x' .. i end");
        err("local s = 'x' while true do s = s .. s end");
        err("string.rep('x', 1e9)");
        ok("string.rep('', 1e9)");
        err("local t = {} for i = 1, 40 do t[i] = string.rep('x', 1000000) .. i end");
    }

    #[test]
    fn mods175_lua_api_gives_checked_actions() {
        let mut s = ok("function on_start() local p = stilwater.player() stilwater.message('Hi\\n' .. p.cash) stilwater.teleport(p.x + 1, p.y, p.z) stilwater.give_cash(5000000) end \
            function on_key(k) if k == 'K' then stilwater.spawn_person('LC_X_M_Thug1-01', 1, 2, 3, 90, true) end end \
            function on_tick(dt) if stilwater.distance_to(1, 2, 3) < 1 then stilwater.prompt('near') end end");
        let snap = Snap { pos: [1.0, 2.0, 3.0], cash: 7, ..Default::default() };
        assert_eq!(s.call("on_start", None, snap).unwrap(), [Cmd::Message("Hi 7".into()), Cmd::Teleport([2.0, 2.0, 3.0], 0.0), Cmd::Cash(100_000)]);
        assert_eq!(s.call("on_key", Some(Arg::Str("K".into())), snap).unwrap(), [Cmd::Person { kind: "LC_X_M_Thug1-01".into(), at: [1.0, 2.0, 3.0], facing: 90.0, hostile: true }]);
        assert_eq!(s.call("on_tick", Some(Arg::Num(0.1)), snap).unwrap(), [Cmd::Prompt("near".into())]);
        for bad in ["stilwater.teleport(0/0, 0, 0)", "stilwater.teleport(1e30, 0, 0)", "stilwater.give_cash(1/0)", "stilwater.spawn_person('a\"b\\r\\n', 0, 0, 0)", "stilwater.message()", "for i = 1, 100 do stilwater.heal() end"] {
            err(bad);
        }
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Static analysis of the game's Lua sources: a small Lua 5.0/5.1 lexer,
//! function definitions, call sites with crude argument-type inference, and
//! the resulting native API surface (called but never defined in Lua).

use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Name(String),
    Str(String),
    Num(String),
    /// Operators and punctuation (`(`, `..`, `==`, ...).
    P(String),
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
}

const KEYWORDS: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local", "nil", "not", "or",
    "repeat", "return", "then", "true", "until", "while",
];

pub fn is_keyword(s: &str) -> bool {
    KEYWORDS.contains(&s)
}

/// Lua 5.1 base library names (plus 5.0 leftovers); never natives.
pub const LUA_BUILTINS: &[&str] = &[
    "assert", "collectgarbage", "dofile", "error", "getfenv", "getmetatable", "ipairs", "load", "loadfile", "loadstring",
    "next", "pairs", "pcall", "print", "rawequal", "rawget", "rawset", "require", "select", "setfenv", "setmetatable",
    "tonumber", "tostring", "type", "unpack", "xpcall", "gcinfo", "module",
];

/// Length of a long bracket opener `[==[` at `i` -> number of `=`.
fn long_open(b: &[u8], i: usize) -> Option<usize> {
    if b.get(i) != Some(&b'[') {
        return None;
    }
    let mut j = i + 1;
    while b.get(j) == Some(&b'=') {
        j += 1;
    }
    (b.get(j) == Some(&b'[')).then_some(j - i - 1)
}

/// Find the end of a long bracket body starting at `i` (after the opener);
/// returns (content end, index after closer).
fn long_close(b: &[u8], mut i: usize, eq: usize) -> (usize, usize) {
    while i < b.len() {
        if b[i] == b']' {
            let mut j = i + 1;
            while j < b.len() && b[j] == b'=' {
                j += 1;
            }
            if j - i - 1 == eq && b.get(j) == Some(&b']') {
                return (i, j + 1);
            }
        }
        i += 1;
    }
    (b.len(), b.len())
}

/// Tokenize (comments dropped). Never fails; garbage becomes punctuation.
pub fn lex(src: &str) -> Vec<Token> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = 1u32;
    let count_lines = |s: &[u8]| s.iter().filter(|&&c| c == b'\n').count() as u32;
    while i < b.len() {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c == b'-' && b.get(i + 1) == Some(&b'-') {
            if let Some(eq) = long_open(b, i + 2) {
                let (_, end) = long_close(b, i + 2 + eq + 2, eq);
                line += count_lines(&b[i..end]);
                i = end;
            } else {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            continue;
        }
        if let Some(eq) = long_open(b, i) {
            let start = i + eq + 2;
            let (ce, end) = long_close(b, start, eq);
            out.push(Token { tok: Tok::Str(String::from_utf8_lossy(&b[start..ce]).into_owned()), line });
            line += count_lines(&b[i..end]);
            i = end;
            continue;
        }
        if c == b'"' || c == b'\'' {
            let mut j = i + 1;
            let mut s = Vec::new();
            while j < b.len() && b[j] != c && b[j] != b'\n' {
                if b[j] == b'\\' && j + 1 < b.len() {
                    s.push(b[j + 1]);
                    j += 2;
                } else {
                    s.push(b[j]);
                    j += 1;
                }
            }
            out.push(Token { tok: Tok::Str(String::from_utf8_lossy(&s).into_owned()), line });
            i = (j + 1).min(b.len());
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                j += 1;
            }
            out.push(Token { tok: Tok::Name(src[i..j].to_string()), line });
            i = j;
            continue;
        }
        if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let mut j = i;
            while j < b.len()
                && (b[j].is_ascii_alphanumeric() || b[j] == b'.' || ((b[j] == b'-' || b[j] == b'+') && matches!(b[j - 1], b'e' | b'E')))
            {
                j += 1;
            }
            out.push(Token { tok: Tok::Num(src[i..j].to_string()), line });
            i = j;
            continue;
        }
        let mut matched = false;
        for op in ["...", "..", "==", "~=", "<=", ">="] {
            if b[i..].starts_with(op.as_bytes()) {
                out.push(Token { tok: Tok::P(op.into()), line });
                i += op.len();
                matched = true;
                break;
            }
        }
        if !matched {
            out.push(Token { tok: Tok::P((c as char).to_string()), line });
            i += 1;
        }
    }
    out
}

/// Inferred kind of one call argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArgKind {
    Str,
    Num,
    Bool,
    Nil,
    Table,
    /// Bare identifier (variable/constant); type unknown.
    Var,
    /// Function value (`function ... end`).
    Func,
    /// `...` passthrough.
    Vararg,
    /// Any other expression (concatenation -> Str, arithmetic -> Num where obvious).
    Expr,
}

impl ArgKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Str => "string",
            Self::Num => "number",
            Self::Bool => "bool",
            Self::Nil => "nil",
            Self::Table => "table",
            Self::Var => "var",
            Self::Func => "function",
            Self::Vararg => "...",
            Self::Expr => "expr",
        }
    }
}

fn classify(arg: &[Token]) -> ArgKind {
    match arg {
        [] => ArgKind::Nil,
        [t] => match &t.tok {
            Tok::Str(_) => ArgKind::Str,
            Tok::Num(_) => ArgKind::Num,
            Tok::Name(n) if n == "true" || n == "false" => ArgKind::Bool,
            Tok::Name(n) if n == "nil" => ArgKind::Nil,
            Tok::Name(_) => ArgKind::Var,
            Tok::P(p) if p == "..." => ArgKind::Vararg,
            _ => ArgKind::Expr,
        },
        [minus, n] if matches!(&minus.tok, Tok::P(p) if p == "-") && matches!(n.tok, Tok::Num(_)) => ArgKind::Num,
        _ => {
            if matches!(&arg[0].tok, Tok::P(p) if p == "{") {
                return ArgKind::Table;
            }
            if matches!(&arg[0].tok, Tok::Name(n) if n == "function") {
                return ArgKind::Func;
            }
            let depth0_ops: Vec<&str> = arg.iter().filter_map(|t| if let Tok::P(p) = &t.tok { Some(p.as_str()) } else { None }).collect();
            if depth0_ops.contains(&"..") {
                ArgKind::Str
            } else if depth0_ops.iter().any(|p| matches!(*p, "+" | "-" | "*" | "/" | "%" | "^")) && !depth0_ops.contains(&"(") {
                ArgKind::Num
            } else if depth0_ops.iter().any(|p| matches!(*p, "==" | "~=" | "<" | ">" | "<=" | ">="))
                || arg.iter().any(|t| matches!(&t.tok, Tok::Name(n) if n == "not" || n == "and" || n == "or"))
            {
                ArgKind::Bool
            } else if matches!(&arg[0].tok, Tok::Name(_)) && arg.len() >= 3 && matches!(&arg[1].tok, Tok::P(p) if p == "[" || p == ".") {
                ArgKind::Var
            } else {
                ArgKind::Expr
            }
        }
    }
}

/// One call site.
#[derive(Clone, Debug)]
pub struct Call {
    pub name: String,
    pub file: String,
    pub line: u32,
    pub args: Vec<ArgKind>,
    /// String literal arguments (position, value) for examples.
    pub str_args: Vec<(usize, String)>,
}

/// Per-file results.
#[derive(Clone, Debug, Default)]
pub struct FileInfo {
    /// Global functions defined (`function name(`, `name = function`).
    pub defines: BTreeSet<String>,
    /// Local functions / locals (shadowing; not globals).
    pub locals: BTreeSet<String>,
    pub calls: Vec<Call>,
}

/// Analyse one source file.
pub fn analyse(file: &str, src: &str) -> FileInfo {
    let toks = lex(src);
    let mut info = FileInfo::default();
    let is_p = |i: usize, p: &str| toks.get(i).is_some_and(|t| matches!(&t.tok, Tok::P(x) if x == p));
    let name_at = |i: usize| toks.get(i).and_then(|t| if let Tok::Name(n) = &t.tok { Some(n.as_str()) } else { None });
    for i in 0..toks.len() {
        let Some(n) = name_at(i) else { continue };
        if n == "function" {
            // function a.b:c(  -> global only when no dot/colon
            if let Some(fname) = name_at(i + 1) {
                let is_local = i > 0 && name_at(i - 1) == Some("local");
                if is_local {
                    info.locals.insert(fname.to_string());
                } else if !is_p(i + 2, ".") && !is_p(i + 2, ":") {
                    info.defines.insert(fname.to_string());
                }
            }
            continue;
        }
        if n == "local" {
            let mut j = i + 1;
            while let Some(l) = name_at(j) {
                if l == "function" {
                    break;
                }
                info.locals.insert(l.to_string());
                if is_p(j + 1, ",") {
                    j += 2;
                } else {
                    break;
                }
            }
            continue;
        }
        if is_keyword(n) {
            continue;
        }
        let prev_is_member = i > 0 && (is_p(i - 1, ".") || is_p(i - 1, ":") || name_at(i - 1) == Some("function"));
        if prev_is_member {
            continue;
        }
        // name = function
        if is_p(i + 1, "=") && name_at(i + 2) == Some("function") {
            info.defines.insert(n.to_string());
            continue;
        }
        // call: name ( ... ) | name "str" | name { ... }
        let line = toks[i].line;
        if is_p(i + 1, "(") {
            let mut depth = 0i32;
            let mut j = i + 1;
            let mut args: Vec<Vec<Token>> = vec![vec![]];
            loop {
                j += 1;
                let Some(t) = toks.get(j) else { break };
                match &t.tok {
                    Tok::P(p) if p == "(" || p == "{" || p == "[" => depth += 1,
                    Tok::P(p) if (p == ")" || p == "}" || p == "]") && depth == 0 => break,
                    Tok::P(p) if p == ")" || p == "}" || p == "]" => depth -= 1,
                    Tok::Name(k) if k == "function" => depth += 1,
                    Tok::Name(k) if k == "end" => depth -= 1,
                    Tok::P(p) if p == "," && depth == 0 => {
                        args.push(vec![]);
                        continue;
                    }
                    _ => {}
                }
                args.last_mut().expect("arg").push(t.clone());
            }
            if args.len() == 1 && args[0].is_empty() {
                args.clear();
            }
            let str_args = args
                .iter()
                .enumerate()
                .filter_map(|(k, a)| if let [Token { tok: Tok::Str(s), .. }] = a.as_slice() { Some((k, s.clone())) } else { None })
                .collect();
            info.calls.push(Call {
                name: n.to_string(),
                file: file.to_string(),
                line,
                args: args.iter().map(|a| classify(a)).collect(),
                str_args,
            });
        } else if let Some(Token { tok: Tok::Str(s), .. }) = toks.get(i + 1) {
            // `name "x"` sugar — only when the previous token can't make this
            // an expression continuation (rare in these scripts).
            if i == 0 || !matches!(&toks[i - 1].tok, Tok::Name(_) | Tok::Str(_) | Tok::Num(_)) {
                info.calls.push(Call {
                    name: n.to_string(),
                    file: file.to_string(),
                    line,
                    args: vec![ArgKind::Str],
                    str_args: vec![(0, s.clone())],
                });
            }
        }
    }
    info
}

/// Aggregated statistics for one native function.
#[derive(Clone, Debug, Default)]
pub struct NativeStats {
    pub name: String,
    pub calls: usize,
    pub files: BTreeSet<String>,
    /// Per argument position: kind -> count.
    pub arg_kinds: Vec<BTreeMap<ArgKind, usize>>,
    /// Observed argument counts.
    pub arities: BTreeMap<usize, usize>,
    pub examples: Vec<(String, u32)>,
    /// Up to a few string literal values per position.
    pub str_samples: Vec<BTreeSet<String>>,
    /// Lua functions (ug_lib wrappers) that call this native.
    pub wrapped_by: BTreeSet<String>,
}

impl NativeStats {
    /// Best-guess type per argument position, e.g. `string`, `number|var`.
    pub fn signature(&self) -> Vec<String> {
        self.arg_kinds
            .iter()
            .map(|m| {
                let mut v: Vec<(&ArgKind, &usize)> = m.iter().filter(|(k, _)| !matches!(k, ArgKind::Var | ArgKind::Expr)).collect();
                v.sort_by(|a, b| b.1.cmp(a.1));
                let concrete: Vec<&str> = v.iter().take(2).map(|(k, _)| k.label()).collect();
                if concrete.is_empty() { "any".to_string() } else { concrete.join("|") }
            })
            .collect()
    }
}

/// Whole-corpus result.
#[derive(Default)]
pub struct ApiSurface {
    pub files: usize,
    pub defined: BTreeSet<String>,
    pub natives: BTreeMap<String, NativeStats>,
    /// Functions defined in ug_lib.lua (the engine's script library).
    pub ug_lib_functions: BTreeSet<String>,
    /// Total call sites of each Lua-defined function (for the library table).
    pub lua_call_counts: HashMap<String, usize>,
}

/// Analyse `(file name, source)` pairs. `ug_lib.lua` is recognised by name.
pub fn api_surface<'a>(sources: impl IntoIterator<Item = (&'a str, &'a str)>) -> ApiSurface {
    let mut infos = Vec::new();
    let mut api = ApiSurface::default();
    for (f, s) in sources {
        let info = analyse(f, s);
        if f.eq_ignore_ascii_case("ug_lib.lua") {
            api.ug_lib_functions = info.defines.clone();
        }
        api.defined.extend(info.defines.iter().cloned());
        infos.push((f.to_string(), s.to_string(), info));
        api.files += 1;
    }
    for (file, src, info) in &infos {
        // Map line -> enclosing global function, for "wrapped_by".
        let enclosing = enclosing_functions(src);
        for c in &info.calls {
            if api.defined.contains(&c.name) {
                *api.lua_call_counts.entry(c.name.clone()).or_default() += 1;
                continue;
            }
            if LUA_BUILTINS.contains(&c.name.as_str()) || info.locals.contains(&c.name) {
                continue;
            }
            let st = api.natives.entry(c.name.clone()).or_insert_with(|| NativeStats { name: c.name.clone(), ..Default::default() });
            st.calls += 1;
            st.files.insert(file.clone());
            *st.arities.entry(c.args.len()).or_default() += 1;
            if st.arg_kinds.len() < c.args.len() {
                st.arg_kinds.resize(c.args.len(), BTreeMap::new());
                st.str_samples.resize(c.args.len(), BTreeSet::new());
            }
            for (k, a) in c.args.iter().enumerate() {
                *st.arg_kinds[k].entry(*a).or_default() += 1;
            }
            for (k, s) in &c.str_args {
                if st.str_samples[*k].len() < 3 && s.len() < 48 {
                    st.str_samples[*k].insert(s.clone());
                }
            }
            if st.examples.len() < 3 && !st.examples.iter().any(|(f, _)| f == file) {
                st.examples.push((file.clone(), c.line));
            }
            if file.eq_ignore_ascii_case("ug_lib.lua")
                && let Some(f) = enclosing.range(..=c.line).next_back().map(|(_, f)| f)
            {
                st.wrapped_by.insert(f.clone());
            }
        }
    }
    api
}

/// line -> function name for every top-level `function name(` line.
fn enclosing_functions(src: &str) -> BTreeMap<u32, String> {
    let mut m = BTreeMap::new();
    for (i, l) in src.lines().enumerate() {
        if let Some(rest) = l.strip_prefix("function ") {
            let n: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            m.insert(i as u32 + 1, n);
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_and_defs() {
        let src = "-- c\nfunction foo(a, ...)\n  bar_do(\"x\", 1, -2, {1}, a..\"y\", true, nil, arg[1])\nend\nlocal function l() end\nobj:m(1)\nx.y(2)\n--[[ hidden(1) ]]\nbaz [[s]]";
        let i = analyse("t.lua", src);
        assert!(i.defines.contains("foo"));
        assert!(i.locals.contains("l"));
        let names: Vec<_> = i.calls.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["bar_do", "baz"]);
        use ArgKind::*;
        assert_eq!(i.calls[0].args, [Str, Num, Num, Table, Str, Bool, Nil, Var]);
        assert_eq!(i.calls[0].line, 3);
    }
}

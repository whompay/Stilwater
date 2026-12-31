// SPDX-License-Identifier: Apache-2.0
//! Default implementations for query natives whose results the scripts use
//! in comparisons/arithmetic (a nil stub would raise "compare nil with
//! number"). Installed by `ScriptHost::new`; `register` overrides them.
//! Chosen from a scan of all scripts for `native(...) <op>` patterns.

use crate::host::ScriptHost;
use mlua::{MultiValue, Value};
use std::cell::Cell;
use std::rc::Rc;

fn one(v: Value) -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_iter([v]))
}

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        _ => None,
    }
}

pub fn install(host: &ScriptHost) -> mlua::Result<()> {
    // Fade: ug_lib fade_out_block waits for fade_get_percent() >= 1,
    // fade_in_block for <= 0. Fades complete instantly here.
    let fade = Rc::new(Cell::new(0.0f64));
    let f = fade.clone();
    host.register("fade_out_do", move |_, _| {
        f.set(1.0);
        Ok(MultiValue::new())
    })?;
    // cutscene_out calls the native fade_in(duration) directly.
    let f = fade.clone();
    host.register("fade_in", move |_, _| {
        f.set(0.0);
        Ok(MultiValue::new())
    })?;
    let f = fade.clone();
    host.register("fade_in_do", move |_, _| {
        f.set(0.0);
        Ok(MultiValue::new())
    })?;
    let f = fade.clone();
    host.register("fade_get_percent", move |_, _| one(Value::Number(f.get())))?;

    // Distances: "far away" so proximity waits keep waiting.
    for n in ["get_dist_char_to_char", "get_dist_char_to_nav", "get_dist_char_to_vehicle", "get_dist_vehicle_to_nav", "get_dist"] {
        host.register(n, |_, _| one(Value::Number(1000.0)))?;
    }
    for (n, v) in [
        ("get_vehicle_speed", 0.0),
        ("get_max_hit_points", 100.0),
        ("get_current_hit_points", 100.0),
        ("props_get", 0.0),
        ("notoriety_get", 0.0),
        ("notoriety_spawn_count", 0.0),
        ("coop_get_npc_slots_left", 0.0),
        ("vehicle_get_num_seats", 4.0),
        ("los_check_do", 0.0),
    ] {
        host.register(n, move |_, _| one(Value::Number(v)))?;
    }
    // Deterministic xorshift random.
    let seed = Rc::new(Cell::new(0x2545_F491_4F6C_DD1Du64));
    let next = move || {
        let mut x = seed.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        seed.set(x);
        (x >> 11) as f64 / (1u64 << 53) as f64
    };
    let next = Rc::new(next);
    let r = next.clone();
    host.register("rand_float", move |_, a| {
        let lo = num(a.get(0)).unwrap_or(0.0);
        let hi = num(a.get(1)).unwrap_or(1.0);
        one(Value::Number(lo + (hi - lo) * r()))
    })?;
    let r = next.clone();
    host.register("rand_int", move |_, a| {
        let lo = num(a.get(0)).unwrap_or(0.0) as i64;
        let hi = num(a.get(1)).unwrap_or(1.0) as i64;
        let span = (hi - lo + 1).max(1);
        one(Value::Integer(lo + ((r() * span as f64) as i64).min(span - 1)))
    })?;
    Ok(())
}

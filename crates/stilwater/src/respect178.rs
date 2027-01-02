// SPDX-License-Identifier: Apache-2.0
//! act178 (#254): the retail respect meter. STILWATER_RESPECT178 (default ON since s190; =0 old). VERIFIED in the exe + tables:
//! - every award goes through sub_824814E8: nothing before tss01 is done; award + round(award x clothing bonus); the balance stops at
//!   99 full bars; lifetime total and balance grow together. Clothing bonus = customization_respect_levels.xtbl (the highest level the
//!   respect of the worn clothes reaches, sub_82318EE8), in percent.
//! - killing a gang member who is not the player's own gang pays props.xtbl 'kill thug / killa / gangsta / kingpin' (sub_82482098).
//! - the last level of an activity played again pays cash but no respect (TUT_FINAL_ACT_LEVEL_COMPLETE).
//! - HUD (sub_822DD948): arc = the part of the running bar, 'x%d' = number of full bars, no text at 0.
//! - the price of a mission is taken when it starts and given back when it fails (sub_82212728 / sub_82211FC0).
//! Not retail: without the mission lock (respect176.rs, stays OFF) a mission only costs a bar when one is full.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::activity145::on() && std::env::var("STILWATER_RESPECT178").map_or(true, |v| v.trim() != "0"))
}
const BARS: i32 = 99;

/// (respect of one gang kill, [(least clothing respect, bonus)])
type Table = (i32, Vec<(i64, f32)>);
static TABLE: Mutex<Table> = Mutex::new((0, Vec::new()));
/// Respect of the clothes the player wears; story has begun (tss01 done).
static STYLE: AtomicI64 = AtomicI64::new(0);
static OPEN: AtomicBool = AtomicBool::new(false);
pub fn set_style(v: i64) { if STYLE.swap(v, Ordering::Relaxed) != v { log::info!("respect178: clothes are worth {v} respect -> bonus {:.0} %", bonus(v) * 100.0); } }
pub fn set_open(v: bool) { OPEN.store(v, Ordering::Relaxed); }

fn field<'a>(b: &'a str, t: &str) -> &'a str { b.split(&format!("<{t}>")).nth(1).and_then(|r| r.split('<').next()).unwrap_or("").trim() }

pub fn parse(props: &str, levels: &str) -> Table {
    let kill = props.split("<Name>").find(|r| r.starts_with("kill thug<")).map_or(0, |r| field(r, "Num_Props").parse().unwrap_or(0));
    let body = levels.split("<TableDescription>").next().unwrap_or("");
    let v = body.split("<Element>").skip(1).filter_map(|e| Some((field(e, "Respect").parse().ok()?, field(e, "Bonus").parse::<f32>().ok()? / 100.0))).collect();
    (kill, v)
}
pub fn load(props: &str, levels: &str) {
    let t = parse(props, levels);
    log::info!("respect178: gang kill {} respect, clothing levels {:?}", t.0, t.1);
    *TABLE.lock().unwrap_or_else(|e| e.into_inner()) = t;
}

fn bonus_of(t: &[(i64, f32)], style: i64) -> f32 { t.iter().filter(|l| l.0 <= style).map(|l| l.1).fold(0.0, f32::max) }
pub fn bonus(style: i64) -> f32 { bonus_of(&TABLE.lock().unwrap_or_else(|e| e.into_inner()).1, style) }

/// What an award really pays at this balance.
fn award(amount: i32, bonus: f32, balance: i32, bar: i32) -> i32 {
    let max = BARS * bar;
    if amount == 0 || balance >= max { return 0; }
    (amount + (amount as f32 * bonus).round() as i32).min(max - balance)
}

/// Pay respect with the clothing bonus; the sum that was added.
pub fn add(amount: i32, why: &str) -> i32 {
    if !OPEN.load(Ordering::Relaxed) { return 0; }
    let mut p = crate::activity145::progress();
    let n = award(amount, bonus(STYLE.load(Ordering::Relaxed)), p.balance(), crate::activity145::RESPECT_BAR);
    if n == 0 { return 0; }
    p.respect = p.respect.saturating_add(n);
    log::info!("respect178: +{n} ({why}), balance {} = x{} + {:.0} %", p.balance(), p.bars(), p.bar() * 100.0);
    crate::activity145::set_progress(p);
    n
}

/// The player killed a member of a rival gang (combat.rs note175).
pub fn gang_kill() {
    if !on() { return; }
    let n = TABLE.lock().unwrap_or_else(|e| e.into_inner()).0;
    add(n, "gang member killed");
}

/// HUD text beside the weapon disc without a gun in the hand: 'x2' = two full bars.
pub fn hud_text() -> Option<String> {
    if !on() { return None; }
    let n = crate::activity145::progress().bars();
    Some(if n > 0 { format!("x{n}") } else { String::new() })
}

/// The bar a running story mission took.
#[derive(Default)]
pub struct Price { mission: String, active: bool, paid: i32 }
impl Price {
    /// Once per frame outside an activity: `active` = the mission runs, `failed` = it ended in a failure.
    pub fn frame(&mut self, mission: &str, active: bool, failed: bool) {
        if active && (!self.active || self.mission != mission) {
            self.mission = mission.to_owned();
            self.paid = 0;
            let c = crate::respect176::cost(mission);
            let mut p = crate::activity145::progress();
            if c > 0 && p.balance() >= c {
                self.paid = c;
                p.spent += c;
                log::info!("respect178: {mission} starts, {c} respect used, {} left", p.balance());
                crate::activity145::set_progress(p);
            }
        }
        self.active = active;
        if failed && self.paid > 0 && self.mission == mission {
            let mut p = crate::activity145::progress();
            p.spent = (p.spent - self.paid).max(0);
            log::info!("respect178: {mission} failed, {} respect given back, balance {}", self.paid, p.balance());
            crate::activity145::set_progress(p);
            self.paid = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn respect178_rules() {
        let t = [(0, 0.0), (101, 0.10), (401, 0.15), (1801, 0.25)];
        assert_eq!((bonus_of(&t, 100), bonus_of(&t, 101), bonus_of(&t, 5000)), (0.0, 0.10, 0.25));
        assert_eq!((award(700, 0.15, 0, 2000), award(10, 0.0, 0, 2000)), (805, 10));
        assert_eq!((award(700, 0.0, 197_700, 2000), award(700, 0.0, 198_000, 2000), award(0, 0.2, 0, 2000)), (300, 0, 0));
    }
    #[test]
    fn respect178_tables() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let p = sr_formats::vpp::PackSet::open_dir(&dir).unwrap();
        let s = |n: &str| String::from_utf8_lossy(&p.read(n).unwrap()).into_owned();
        let t = parse(&s("props.xtbl"), &s("customization_respect_levels.xtbl"));
        println!("{t:?}");
        assert!(t.0 > 0 && t.1.len() >= 4 && t.1.iter().all(|l| l.1 < 1.0));
    }
}

// SPDX-License-Identifier: Apache-2.0
//! cam143 #235: the SR1 plastic surgeon "Image As Designed" = the player creation morph pages on the
//! current look, inside the shop.
//!
//! RETAIL (VERIFIED, recompiled exe): `0x82300838` entry question SURGEON_CONFIRM_ENTRY_TEXT with the fee
//! `[0x827AEFC0]` = 3000 and the cash, or SURGEON_INSUFFICIENT_FUNDS_TEXT; `0x82300988` YES takes the fee and
//! opens the pages PRESETS / HEAD / EYES / BODY / SKIN; leaving asks SURGEON_FINISHED_FULL; the surgery also
//! removes the notoriety (TUT_STORE_INTRO_SURGEON text). Retail edits the player at once and has no undo.
//! GUESSED: BACK asks "save your changes before exiting?" and NO restores the old look AND pays the fee back.
//!
//! STILWATER_SURGEON143=0 = the old "(not yet)" menu.

use super::*;
use crate::creator::{Creator, CreatorExit, PlayerLook};
use std::cell::RefCell;

/// Surgery fee ($, VERIFIED exe float 0x827AEFC0).
pub const FEE: i64 = 3000;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SURGEON143").map(|v| v.trim() != "0").unwrap_or(true))
}

thread_local! {
    /// The open morph pages (main thread: shops, app and HUD read it).
    static EDIT: RefCell<Option<Creator>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Ask { yes: bool },
    Broke,
    /// Fee paid: app.rs opens the pages with the current look.
    Opening,
    Edit,
}

/// cam143: the visit in progress (`Shops::surgeon143`).
#[derive(Clone, Debug)]
pub struct Visit {
    site: usize,
    stage: Stage,
    /// Look text before the surgery (exactly as saved).
    before: String,
}

/// What app.rs has to do after `surgeon_frame143`.
#[derive(Clone, Debug)]
pub enum Act {
    None,
    /// Show this look on the player (preview).
    Show(PlayerLook),
    /// The visit ended: use this look text from now on (None = it did not change), `preview` = the body must be rebuilt.
    Done(Option<String>),
}

/// The morph pages are on screen (they own keys and mouse).
pub fn editing() -> bool {
    EDIT.with_borrow(|e| e.is_some())
}

/// HUD: the screen instead of the store panel.
pub fn quads(font: Option<&sr_ui::FontAtlas>, w: f32, h: f32) -> Option<Vec<sr_ui::UiQuad>> {
    EDIT.with_borrow(|e| e.as_ref().map(|c| c.quads(font, w as u32, h as u32)))
}

/// Mouse over the pages: Some((x, y)) moved, None = left button; returns true when the press hit the UI.
pub fn mouse_move(x: f32, y: f32) {
    EDIT.with_borrow_mut(|e| if let Some(c) = e.as_mut() { c.mouse_move(x, y) });
}

pub fn mouse_up() {
    EDIT.with_borrow_mut(|e| if let Some(c) = e.as_mut() { c.mouse_up() });
}

/// The new look as save text, other modules' lines (`key=value` the creator does not know) kept.
fn merged(before: &str, look: &PlayerLook) -> String {
    let mut out = look.to_text();
    let known = |k: &str| {
        k.starts_with("slider.") || k.starts_with("morph.")
            || k == "wardrobe" || k == "owned" || k.starts_with("worn.") || k.starts_with("tattoo.") // app143: PlayerLook writes these itself
            || matches!(k, "sr1_player_look" | "preset" | "hair" | "hair_colour" | "eyebrows" | "sideburns" | "mustache" | "beard" | "eye_colour" | "body_muscle" | "body_fat")
    };
    for l in before.lines() {
        if let Some((k, _)) = l.split_once('=')
            && !known(k.trim())
        {
            if !out.ends_with('\n') { out.push('\n'); }
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}

impl Shops {
    pub(super) fn surgeon_site143(&self) -> Option<usize> {
        self.surgeon143.as_ref().map(|v| v.site)
    }

    /// Camera shot of the open page.
    pub(super) fn surgeon_shot143(&self) -> Option<(f32, f32, f32)> {
        EDIT.with_borrow(|e| e.as_ref().map(|c| c.surgeon_shot143()))
    }

    /// E at the surgeon: true = this module took the site.
    pub(super) fn surgeon_enter143(&mut self, site: usize, combat: &Combat) -> bool {
        if !on() || !retail() || self.cat.sites.get(site).is_none_or(|s| s.kind != SiteKind::Other("plastic surgeon".into())) {
            return false;
        }
        let cash = combat.ctl.wallet.cash;
        let stage = if cash >= FEE { Stage::Ask { yes: true } } else { Stage::Broke };
        log::info!("surgeon143: {} entered, cash ${cash}, fee ${FEE}: {stage:?}", self.cat.sites[site].label);
        self.surgeon143 = Some(Visit { site, stage, before: String::new() });
        crate::sfx::play_ui("SYS_MENU_SELECT");
        true
    }

    /// Drop the visit (death, mission, cutscene, out of reach): the old look comes back, fee returned.
    pub(super) fn surgeon_abort143(&mut self, combat: &mut Combat) {
        if let Some(v) = self.surgeon143.take() {
            let was = EDIT.with_borrow_mut(|e| e.take()).is_some();
            if was || v.stage == Stage::Opening {
                combat.ctl.wallet.add(FEE);
                self.surgeon_done143 = Some(None);
            }
            log::info!("surgeon143: visit ended from outside (editing {was})");
        }
    }

    /// Store key while the visit is open.
    pub(super) fn surgeon_key143(&mut self, code: KeyCode, combat: &mut Combat) -> Option<bool> {
        let v = self.surgeon143.as_mut()?;
        let accept = matches!(code, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space);
        let back = matches!(code, KeyCode::Escape | KeyCode::Backspace);
        match v.stage {
            Stage::Ask { yes } => {
                if accept && yes {
                    combat.ctl.wallet.remove(FEE);
                    v.stage = Stage::Opening;
                    log::info!("surgeon143: paid ${FEE}, cash now ${}", combat.ctl.wallet.cash);
                    crate::sfx::play_ui("SYS_STORE_PURCHASE");
                } else if accept || back {
                    self.surgeon143 = None;
                    crate::sfx::play_ui("SYS_MENU_NO");
                } else if matches!(code, KeyCode::KeyA | KeyCode::KeyD | KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::KeyW | KeyCode::KeyS | KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::KeyQ | KeyCode::KeyE) {
                    v.stage = Stage::Ask { yes: !yes };
                    crate::sfx::play_ui("SYS_MENU_SCROLL");
                }
            }
            Stage::Broke => {
                if accept || back {
                    self.surgeon143 = None;
                    crate::sfx::play_ui("SYS_MENU_OKAY");
                }
            }
            Stage::Opening => {}
            Stage::Edit => {
                let exit = EDIT.with_borrow_mut(|e| e.as_mut().map_or(CreatorExit::Quit, |c| c.key(code)));
                self.surgeon_exit143(exit, combat);
            }
        }
        Some(true)
    }

    /// Left click on the pages; true = it hit the UI (else the drag turns the player).
    pub fn surgeon_click143(&mut self, combat: &mut Combat) -> bool {
        let (hit, exit) = EDIT.with_borrow_mut(|e| e.as_mut().map_or((false, CreatorExit::None), |c| c.mouse_down()));
        self.surgeon_exit143(exit, combat);
        hit
    }

    fn surgeon_exit143(&mut self, exit: CreatorExit, combat: &mut Combat) {
        if exit == CreatorExit::None { return; }
        let Some(v) = self.surgeon143.take() else { return };
        let Some(c) = EDIT.with_borrow_mut(|e| e.take()) else { return };
        if exit == CreatorExit::Start {
            let text = merged(&v.before, c.look());
            // TUT_STORE_INTRO_SURGEON: "It also removes your notoriety."
            let now = combat.ctl.now;
            for f in sr_gameplay::Faction::ALL { combat.ctl.notoriety.reset(f, now); }
            log::info!("surgeon143: new look kept (preset {}, {} chars, changed {}), notoriety cleared, cash ${}", c.look().preset, text.len(), text != v.before, combat.ctl.wallet.cash);
            self.surgeon_done143 = Some(Some(text));
        } else {
            combat.ctl.wallet.add(FEE);
            log::info!("surgeon143: cancelled, old look back, fee returned, cash ${}", combat.ctl.wallet.cash);
            self.surgeon_done143 = Some(None);
        }
    }

    /// app.rs each frame: opens the pages, hands out previews and the result. `look` = `saves.player_look`.
    pub fn surgeon_frame143(&mut self, look: &str, look_pending: bool, packs_dir: Option<&std::path::Path>) -> Act {
        if let Some(d) = self.surgeon_done143.take() { return Act::Done(d); }
        let Some(v) = self.surgeon143.as_mut() else { return Act::None };
        if v.stage == Stage::Opening {
            v.before = look.to_owned();
            v.stage = Stage::Edit;
            let made = packs_dir.and_then(|d| sr_formats::vpp::PackSet::open_dir(d).map_err(|e| log::error!("surgeon143: {e}")).ok()).and_then(|p| {
                Creator::new(std::sync::Arc::new(sr_character::Assets::from_packset(std::sync::Arc::new(p)))).map_err(|e| log::error!("surgeon143: {e}")).ok()
            });
            let Some(mut c) = made else {
                self.surgeon143 = None;
                self.surgeon_refund143 = true;
                return Act::None;
            };
            c.surgeon143 = true;
            if look.trim().is_empty() {
                log::info!("surgeon143: no saved look, starting from the default look");
            } else {
                match PlayerLook::from_text(look) {
                    Ok(l) => c.set_look(l),
                    Err(e) => log::warn!("surgeon143: look text: {e}"),
                }
            }
            c.selected = c.catalog.presets.iter().position(|p| p.name.eq_ignore_ascii_case(&c.look().preset)).unwrap_or(0);
            c.mark_preview_uploaded(); // the player already wears this look
            log::info!("surgeon143: pages open, preset {}", c.look().preset);
            EDIT.with_borrow_mut(|e| *e = Some(c));
            return Act::None;
        }
        if look_pending { return Act::None; }
        EDIT.with_borrow_mut(|e| match e.as_mut() {
            Some(c) if c.preview_dirty() => {
                c.mark_preview_uploaded();
                Act::Show(c.look().clone())
            }
            _ => Act::None,
        })
    }

    /// Look text to go back to while the visit runs (app.rs restores it on Done(None)).
    pub(super) fn surgeon_view143(&self, combat: &Combat) -> Option<ShopView> {
        let v = self.surgeon143.as_ref()?;
        let money = |n: i64| format!("${n}");
        let dialog = match v.stage {
            Stage::Ask { yes } => {
                let t = self.txt("SURGEON_CONFIRM_ENTRY_TEXT", "You have %s.  Surgery costs %s.\nWould you like to get surgery?");
                Some((self.txt("STORE_TITLE_PURCHASING", "PURCHASING"), t.replacen("%s", &money(combat.ctl.wallet.cash), 1).replacen("%s", &money(FEE), 1), yes, true))
            }
            Stage::Broke => Some((self.txt("STORE_TITLE_INSUFFICIENT_FUNDS", "INSUFFICIENT FUNDS"), self.txt("SURGEON_INSUFFICIENT_FUNDS_TEXT", "You don't have enough money\nto visit Image As Designed."), true, false)),
            Stage::Opening | Stage::Edit => None,
        };
        Some(ShopView {
            store: Some(StoreScreen { title: self.txt("SURGEON_STORE_NAME_1", "IMAGE AS DESIGNED"), cash: combat.ctl.wallet.cash, dialog, accept: self.txt("CONTROL_SELECT", "SELECT"), back: self.txt("CONTROL_BACK", "BACK"), ..Default::default() }),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surgery_keeps_foreign_look_lines_and_sliders() {
        let mut l = PlayerLook::default();
        l.set("fat", 0.5);
        let before = format!("{}worn143=coat_red\n", l.to_text()); // fix144b: the look text splits values on ';' - the test value held one
        l.set("fat", 1.0);
        let t = merged(&before, &l);
        assert!(t.contains("worn143=coat_red"));
        assert!(t.contains("slider.fat=1\n") && !t.contains("slider.fat=0.5"));
        assert_eq!(PlayerLook::from_text(&t).unwrap().get("fat"), Some(1.0));
    }
}

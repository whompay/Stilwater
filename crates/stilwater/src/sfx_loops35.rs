// SPDX-License-Identifier: Apache-2.0
//! police35: keyed looping 3D voices (police siren POLICE_SIREN_LOOP on response cars).
//! The caller hands the full set of loops it wants this frame (`loops35(tag, &[(id, cue, pos, vol)])`):
//! new keys start a looping voice at `pos`, existing ones follow the position, keys missing from the
//! set fade out. Retail foley.xtbl POLICE_SIREN_LOOP: bank 'Vehicle Sfx Streaming', sphere 5..100 m
//! Vol 0.75 (the loader takes the foley params), ApplyDoppler (not modelled).

use glam::Vec3;
use stilwater_audio::{Bus, VoiceId, VoiceUpdate};
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    static RUN: RefCell<HashMap<(String, u32), VoiceId>> = RefCell::new(HashMap::new());
}

/// police35: the looping voices of group `tag` this frame: (key, cue, world position, volume).
pub fn loops35(tag: &str, want: &[(u32, &str, Vec3, f32)]) {
    super::with(|s| s.loops35(tag, want));
}

impl super::Sfx {
    fn loops35(&mut self, tag: &str, want: &[(u32, &str, Vec3, f32)]) {
        let held = self.paused29;
        RUN.with(|r| {
            let mut run = r.borrow_mut();
            // drop voices no longer wanted
            let keys: Vec<(String, u32)> = run.keys().filter(|k| k.0 == tag).cloned().collect();
            for k in keys {
                if held || !want.iter().any(|w| w.0 == k.1) {
                    if let Some(v) = run.remove(&k) { self.out.fade_out(v, 0.15); }
                }
            }
            if held { return; }
            for &(id, cue, pos, vol) in want {
                let k = (tag.to_owned(), id);
                match run.get(&k).copied() {
                    Some(v) if self.out.is_active(v) => self.out.update(v, VoiceUpdate { volume: None, pitch: None, position: Some(pos) }),
                    _ => {
                        if self.ready(cue).is_none() { self.request(cue); continue; }
                        if let Some(v) = self.start(cue, Some(pos), vol, Bus::Sfx, true) {
                            log::info!("police35: loop {cue} started ({tag} {id}) at {pos:.0}");
                            run.insert(k, v);
                        }
                    }
                }
            }
        });
    }
}

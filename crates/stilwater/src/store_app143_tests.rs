// SPDX-License-Identifier: Apache-2.0
//! app143: the stock model over the real tables (skipped without SR1_PACKFILES) + save text round trip.
use super::*;
use crate::creator::PlayerLook;

fn assets() -> Option<(Arc<sr_character::Assets>, Arc<crate::creator::CreatorCatalog>)> {
    let dir = std::env::var_os("SR1_PACKFILES").map(std::path::PathBuf::from)?;
    crate::creator::shared_assets(&dir).ok()
}

#[test]
fn app143_text_round_trip() {
    // a look saved before this session: no wardrobe lines = the default outfit
    let old = PlayerLook::from_text("sr1_player_look=3\npreset=black1\nhair=afro\n").unwrap();
    assert_eq!(old.wardrobe, Wardrobe::default());
    assert!(!old.to_text().contains("worn."));
    let mut l = old.clone();
    l.wardrobe.worn.remove("undershirt");
    l.wardrobe.worn.insert("overshirt".into(), Worn { item: "a;b|c".into(), wear: "CUST_WEAR_UNTUCKED".into(), variant: "cap_black bill_gray".into() });
    l.wardrobe.owned.insert(("a;b|c".into(), "cap_black bill_gray".into()));
    l.wardrobe.tattoos.insert("Left Shoulder".into(), "tattoo left shoulder1".into());
    let back = PlayerLook::from_text(&l.to_text()).unwrap();
    assert_eq!(back, l);
    // everything taken off stays off
    l.wardrobe.worn.clear();
    assert_eq!(PlayerLook::from_text(&l.to_text()).unwrap().wardrobe.worn.len(), 0);
}

#[test]
fn app143_stock() {
    let Some((a, _)) = assets() else { return };
    let t = &a.tables;
    let s = Stock::build(t).unwrap();
    // defaults = customization_default_items.xtbl
    let d = t.get("customization_default_items").unwrap();
    let mut rows: Vec<(String, String, String)> = Vec::new();
    for r in d.records() {
        for e in kids(r, "Defaults_List") {
            rows.push((txt(e, "Item"), stem(&txt(e, "Wear_Option")), txt(e, "Variant")));
        }
    }
    let o = resolve(&s, &Wardrobe::default());
    assert!(o.blocked.is_empty());
    assert_eq!(rows.len(), o.pieces.len());
    for (item, mesh, variant) in rows {
        assert!(o.pieces.iter().any(|p| s.items[p.item].name == item && s.items[p.item].wears[p.wear].mesh == mesh && p.variant == variant), "{item} {mesh} {variant}: {o:?}");
    }
    let w = Wardrobe::default();
    for shop in ["Saint's Row Low Clothing", "Downtown Clothing", "High End Retail Clothing", "Arena Clothing", "Docks Tattoo", "Suburbs Jewelry", "High End Retail Hair", "Apartments Hair"] {
        let st = s.store_of(shop).unwrap_or_else(|| panic!("{shop}"));
        let lines: usize = st.items.iter().map(|x| x.1.len()).sum();
        let list = s.sorted(st.items.clone());
        let mut tabs: Vec<String> = Vec::new();
        let mut blocked = Vec::new();
        for (i, _) in &list {
            let k = s.tab_key(&s.items[*i]);
            if !tabs.contains(&k) {
                tabs.push(k);
            }
            if s.items[*i].tattoo.is_empty() {
                for x in &s.items[*i].wears {
                    assert!(a.exists(&format!("{}.cmesh_xbox2", x.mesh)), "{} {}", s.items[*i].name, x.mesh);
                }
                if wear_choices(&s, &w, *i).is_empty() {
                    blocked.push(s.items[*i].name.clone());
                }
            } else {
                assert!(a.exists(&format!("{}.peg_xbox2", s.items[*i].tattoo)), "{}", s.items[*i].tattoo);
            }
        }
        println!("{shop} = {} ({}): {} items, {lines} variants, tabs {tabs:?}, not wearable over the default outfit {blocked:?}", st.name, st.display, st.items.len());
        assert!(lines >= st.items.len() && !tabs.is_empty());
    }
    // flag rules: an open shirt goes untucked over a tucked tee; low pants pick the low mesh; sweat pants block a belt
    let idx = |n: &str| s.find(n).unwrap_or_else(|| panic!("{n}"));
    let shirt = put_on(&s, &w, idx("long sleeve casual shirts"), 0, 0).unwrap();
    let mesh = |w: &Wardrobe, slot: &str| resolve(&s, w).pieces.iter().find(|p| p.slot == slot).map(|p| s.items[p.item].wears[p.wear].mesh.clone());
    assert_eq!(mesh(&shirt, "overshirt").as_deref(), Some("covrs_casbuttonls_op"));
    let belt = put_on(&s, &w, idx("crown belt"), 0, 0).unwrap();
    assert_eq!(mesh(&belt, "belts").as_deref(), Some("bbelt_crown_nh"));
    let sweat = put_on(&s, &belt, idx("sweat pants"), 0, 0).unwrap();
    assert_eq!(mesh(&sweat, "belts"), None);
    assert_eq!(resolve(&s, &sweat).blocked, ["belts"]);
    let tucked = wear_choices(&s, &shirt, idx("long sleeve casual shirts")).iter().position(|c| c.0 == "CUST_WEAR_TUCKED_BUTTONED").unwrap();
    let t2 = put_on(&s, &shirt, idx("long sleeve casual shirts"), 0, tucked).unwrap();
    assert_eq!(mesh(&t2, "overshirt").as_deref(), Some("covrs_casbuttonls_th"));
    assert!(put_on(&s, &w, idx("peace medallion"), 0, 0).is_none(), "medallion needs a chain");
    let chain = put_on(&s, &w, idx("long chain"), 0, 0).unwrap();
    assert!(put_on(&s, &chain, idx("peace medallion"), 0, 0).is_some());
    let hat = put_on(&s, &w, idx("baseball caps"), 0, 0).unwrap();
    assert_eq!(hat_hair(&s, &resolve(&s, &hat), "afro").as_deref(), Some("htop_flatafro"));
}

/// CPU pictures of outfits and tattoos: out/s143/app143/cpu_*.ppm (STILWATER_APP143_SHEET=1).
#[test]
fn app143_sheet() {
    use glam::{Mat4, Vec3};
    use sr_character::raster::{Canvas, view_proj};
    if std::env::var_os("STILWATER_APP143_SHEET").is_none() {
        return;
    }
    let Some((a, c)) = assets() else { return };
    let s = Stock::of(&a.tables).unwrap();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(std::env::var("STILWATER_APP143_SHEET_OUT").unwrap_or_else(|_| "../../out/s143/app143".into())); // fix144b: own output dir
    let (w, h) = (300, 450);
    let shot = |look: &PlayerLook, yaw: f32, y: f32, dist: f32| -> Canvas {
        let (ch, tex) = crate::creator::build_look(&a, &c, look).unwrap();
        let map: HashMap<String, Arc<sr_formats::peg::DecodedTexture>> = tex
            .into_iter()
            .map(|t| (t.name.to_ascii_lowercase(), Arc::new(sr_formats::peg::DecodedTexture { name: t.name.clone(), format: 400, width: t.width as usize, height: t.height as usize, rgba: t.rgba, has_cutout: false })))
            .collect();
        let idle = a.locomotion_clip(&ch.anim_set, sr_character::Locomotion::Idle).unwrap().1;
        let mut cv = Canvas::new(w, h, [70, 76, 88, 255]);
        let eye = Vec3::new(yaw.sin() * dist, y + 0.1 * dist, yaw.cos() * dist);
        cv.draw_character(&ch, &ch.pose(&idle, 0.0), Mat4::IDENTITY, view_proj(eye, Vec3::new(0.0, y, 0.0), 40.0, w as f32 / h as f32), &map);
        cv
    };
    let save = |name: &str, shots: Vec<Canvas>| {
        let cols = 8;
        let rows = shots.len().div_ceil(cols);
        let mut sheet = Canvas::new(w * cols, h * rows, [0, 0, 0, 255]);
        for (i, c) in shots.iter().enumerate() {
            sheet.blit(c, (i % cols) * w, (i / cols) * h);
        }
        let mut b = format!("P6\n{} {}\n255\n", sheet.width, sheet.height).into_bytes();
        b.extend(sheet.rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
        std::fs::write(out.join(format!("cpu_{name}.ppm")), b).unwrap();
    };
    let base = c.defaults();
    let i = |n: &str| s.find(n).unwrap();
    let wear = |w: &Wardrobe, n: &str, v: usize, ch: usize| put_on(&s, w, i(n), v, ch).unwrap_or_else(|| panic!("{n}"));
    let with = |w: Wardrobe| PlayerLook { wardrobe: w, ..base.clone() };
    let d = Wardrobe::default();
    let mut v = Vec::new();
    v.push(shot(&base, 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&wear(&d, "baseball caps", 1, 0), "hoodies", 5, 0)), 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&wear(&d, "zoot pants", 4, 0), "pimp hats", 2, 0)), 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&wear(&d, "long sleeve casual shirts", 2, 0), "cargo shorts", 1, 0)), 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&wear(&d, "football jerseys", 2, 0), "fishing caps", 2, 0)), 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&wear(&d, "double breasted suit coats", 0, 0), "oxfords", 0, 0)), 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&wear(&d, "letterman jackets", 1, 0), "track pants", 2, 0)), 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&wear(&d, "fluffy collared jackets", 5, 0), "long chain", 0, 0)), 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&wear(&d, "tank tops", 0, 0), "crown belt", 2, 0)), 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&d, "polos", 3, 1)), 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&wear(&d, "puffy coats", 1, 1), "knit caps", 1, 0)), 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&wear(&d, "sport coats", 1, 0), "turtlenecks", 0, 1)), 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&d, "basketball jerseys", 3, 0)), 0.4, 0.95, 3.0));
    v.push(shot(&with(wear(&wear(&d, "fedoras", 10, 0), "pimp shades", 2, 0)), 0.4, 1.35, 1.6));
    v.push(shot(&with(wear(&wear(&wear(&d, "long chain", 2, 0), "peace medallion", 1, 0), "circular watches", 2, 0)), 0.4, 1.2, 1.8));
    v.push(shot(&with(Wardrobe { worn: Default::default(), ..d.clone() }), 0.4, 0.95, 3.0));
    // fix144b CAPS144: every baseball cap colour, head close-up (was: all purple)
    for k in 0..8 {
        if let Some(w) = put_on(&s, &d, i("baseball caps"), k, 0) { v.push(shot(&with(w), 0.6, 1.62, 1.1)); }
    }
    save("outfits", v);
    let tat = |list: &[(&str, &str)], strip: u8| {
        let mut w = d.clone();
        let off: &[&str] = if strip > 1 { &["undershirt", "pants", "shoes", "socks"] } else { &["undershirt"] };
        w.hidden = off.iter().map(|x| x.to_string()).collect();
        for (r, n) in list {
            assert!(s.find(n).is_some(), "{n}");
            w.tattoos.insert(r.to_string(), n.to_string());
        }
        with(w)
    };
    let pi = std::f32::consts::PI;
    let v = vec![
        shot(&tat(&[("Chest", "tattoo chest10"), ("Right Shoulder", "tattoo right shoulder1")], 1), 0.0, 1.25, 1.6),
        shot(&tat(&[("Chest", "tattoo chest3")], 1), 0.0, 1.25, 1.6),
        shot(&tat(&[("Back", "tattoo back42")], 1), pi, 1.25, 1.6),
        shot(&tat(&[("Back", "tattoo back9")], 1), pi, 1.25, 1.6),
        shot(&tat(&[("Right Shoulder", "tattoo right shoulder1"), ("Right Forearm", "tattoo right forearm1")], 1), 1.4, 1.2, 1.6),
        shot(&tat(&[("Right Shoulder", "tattoo right shoulder1"), ("Right Forearm", "tattoo right forearm1")], 1), -1.4, 1.2, 1.6),
        shot(&tat(&[("Left Shoulder", "tattoo left shoulder1"), ("Left Forearm", "tattoo left forearm1")], 1), 1.4, 1.2, 1.6),
        shot(&tat(&[("Left Shoulder", "tattoo left shoulder1"), ("Left Forearm", "tattoo left forearm1")], 1), -1.4, 1.2, 1.6),
        shot(&tat(&[("Right Leg", "tattoo right leg12"), ("Left Leg", "tattoo left leg5")], 2), 0.0, 0.45, 1.8),
        shot(&tat(&[("Right Leg", "tattoo right leg12"), ("Left Leg", "tattoo left leg5")], 2), 1.4, 0.45, 1.8),
        shot(&tat(&[("Right Leg", "tattoo right leg12"), ("Left Leg", "tattoo left leg5")], 2), -1.4, 0.45, 1.8),
        shot(&tat(&[("Chest", "tattoo chest16"), ("Back", "tattoo back15")], 1), 0.0, 1.25, 1.6),
        shot(&tat(&[("Chest", "tattoo chest34")], 1), 0.0, 1.25, 1.6),
        shot(&tat(&[("Back", "tattoo back15")], 1), pi, 1.25, 1.6),
        shot(&tat(&[("Back", "tattoo back39")], 1), pi, 1.25, 1.6),
        shot(&tat(&[("Chest", "tattoo chest12")], 1), 0.0, 1.25, 1.6),
    ];
    save("tattoos", v);
}

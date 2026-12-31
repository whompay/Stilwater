// mods175: tests of the mods/ folder rules (manifest, order, paths, limits). Child of mods175.rs.
use super::*;

const OK: &str = "format = 1\nid = \"demo\"\nname = \"Demo\"\nauthor = \"Someone\"\ngame = \"sr1\"\n";

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mods175_{}_{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn put(p: PathBuf, b: impl AsRef<[u8]>) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b).unwrap();
}
fn m(id: &str, order: i64) -> Mod {
    Mod { order, default_on: true, ..Mod::blank(id) }
}

#[test]
fn mods175_manifest_reads_all_keys() {
    let t = "\u{feff}# my mod\r\nformat = 1\r\nid = \"demo\" # same as the folder\r\nname = \"De\\\"mo\"\r\nauthor = 'Some One'\r\nversion = \"1.2\"\r\ngame = \"both\"\r\norder = -5\r\ndefault = true\r\nrequires = [\"a\", \"b-2\"]\r\nconflicts = [\r\n  \"c\", # why\r\n]\r\ndescription = \"\"\"\r\nLine one\r\nline two\"\"\"\r\nfuture_key = 3.5\r\n[later]\r\nthing = { x = 1 }\r\nday = 2030-01-01\r\n";
    let x = from_manifest("demo", t);
    assert_eq!(x.error, None);
    assert_eq!((x.name.as_str(), x.author.as_str(), x.version.as_str(), x.game, x.order, x.default_on), ("De\"mo", "Some One", "1.2", GameTag::Both, -5, true));
    assert_eq!(x.requires, ["a", "b-2"]);
    assert_eq!(x.conflicts, ["c"]);
    assert_eq!(x.description, "Line one\nline two");
    assert_eq!(x.warnings.len(), 3, "{:?}", x.warnings); // unknown keys are only warnings
}

#[test]
fn mods175_bad_manifests_have_a_reason() {
    for (t, want) in [
        ("format = 1\nid = \"demo\"\ngame = sr1\n", "quotes"),
        ("format = 1\nid = \"demo\"\ngame = \"sr3\"\n", "sr3"),
        ("format = 1\nid = \"other\"\ngame = \"sr1\"\n", "folder"),
        ("format = 99\nid = \"demo\"\ngame = \"sr1\"\n", "newer"),
        ("id = \"demo\"\ngame = \"sr1\"\n", "format"),
        ("format = 1\nid = \"demo\"\n", "game"),
        ("format = 1\ngame = \"sr1\"\nname = 5\n", "name"),
        ("format = 1\ngame = \"sr1\"\nname = \"open\n", "end quote"),
        ("format = 1\ngame = \"sr1\"\nformat = 1\n", "twice"),
        ("format = 1\ngame = \"sr1\"\nrequires = [\"../x\"]\n", "mod id"),
        ("format = 1\ngame = \"sr1\"\nfeatures = [\"flying\"]\n", "flying"),
        ("hello", "line 1"),
        ("", "format"),
    ] {
        let e = from_manifest("demo", t).error.unwrap_or_default();
        assert!(e.contains(want), "{t:?} -> {e:?}");
    }
    // no input may panic
    for t in ["[", "[[", "a=", "a=\"", "a=[", "a={", "a='''", "=", "\"", "a=\"\\", "a=[[[", "#", "[a]\n[b", "a = -", "a = 99999999999999999999"] {
        let _ = from_manifest("demo", t);
    }
}

#[test]
fn mods175_paths_stay_inside_the_mod() {
    let root = tmp("paths");
    let base = root.join("good");
    put(base.join("sub/a.txt"), "x");
    put(root.join("secret.txt"), "x");
    assert!(safe_file(&base, "sub/a.txt", 10).is_ok());
    assert!(safe_file(&base, "sub\\a.txt", 10).is_ok());
    for bad in ["../secret.txt", "sub/../../secret.txt", "..\\secret.txt", "/etc/passwd", "\\\\server\\x", "C:\\Windows\\win.ini", "C:x", "", " ", ".", "sub//a.txt", "sub/./a.txt", "a\0b", "sub", "sub/a.txt:stream", "nothing.txt", "sub/a.txt. "] {
        assert!(safe_file(&base, bad, 10).is_err(), "{bad:?} was let in");
    }
    let secret = root.join("secret.txt").to_string_lossy().into_owned();
    assert!(safe_file(&base, &secret, 10).is_err());
    assert!(safe_file(&base, "sub/a.txt", 0).unwrap_err().contains("too big"));
    // a link that leaves the folder
    #[cfg(windows)]
    let linked = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(base.join("out")).arg(&root).output().is_ok_and(|o| o.status.success());
    #[cfg(not(windows))]
    let linked = std::os::unix::fs::symlink(&root, base.join("out")).is_ok();
    assert!(linked, "could not make the test link");
    assert!(safe_file(&base, "out/secret.txt", 10).unwrap_err().contains("outside"));
    #[cfg(windows)]
    let _ = std::fs::remove_dir(base.join("out")); // the link only
    #[cfg(not(windows))]
    let _ = std::fs::remove_file(base.join("out"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn mods175_a_broken_mod_does_not_hurt_the_others() {
    let root = tmp("scan");
    let mods = root.join("mods");
    put(mods.join("demo/mod.toml"), OK);
    put(mods.join("demo/textures/Wall_01.png"), "x");
    put(mods.join("broken/mod.toml"), "what is this");
    put(mods.join("nomanifest/readme.txt"), "x");
    put(mods.join("Bad Name/mod.toml"), OK);
    put(mods.join("binary/mod.toml"), [0xffu8, 0xfe, 0x00, 0xd8]);
    put(mods.join("luafile/mod.toml"), OK.replace("demo", "luafile"));
    put(mods.join("luafile/files/ug_lib.lua"), "os.exit()");
    put(mods.join("script/mod.toml"), OK.replace("demo", "script") + "default = true\n");
    put(mods.join("script/scripts/main.lua"), "x = 1");
    put(mods.join("_draft/mod.toml"), OK);
    let v = scan(&mods, &root.join("buildmods"));
    let get = |id: &str| v.iter().find(|m| m.id == id).unwrap_or_else(|| panic!("{id} not listed"));
    assert_eq!(get("demo").error, None);
    assert_eq!(get("demo").content.textures[0].0, "wall_01");
    for id in ["broken", "nomanifest", "Bad Name", "binary"] {
        assert!(get(id).error.is_some(), "{id}");
    }
    assert!(get("luafile").error.as_ref().unwrap().contains("ug_lib.lua")); // game scripts can not be replaced
    assert!(!get("script").default_on, "a script may not start by itself");
    assert!(!v.iter().any(|m| m.id == "_draft"));
    // no bowling content anywhere: no Bowling entry; Basketball is part of the engine
    assert!(!v.iter().any(|m| m.id == "bowling"));
    assert_eq!((get("basketball").author.as_str(), get("basketball").game), ("Whompay", GameTag::Sr1));
    assert!(get("basketball").description.contains("CMU"));
    put(root.join("buildmods/bowling.bld"), "x");
    assert_eq!(scan(&mods, &root.join("buildmods")).iter().find(|m| m.id == "bowling").unwrap().author, "Whompay");
    assert!(scan(&root.join("not there"), &root.join("no")).len() == 1);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn mods175_requires_conflicts_and_order() {
    let mut v = vec![m("a", 1), m("b", 2), m("c", 3), m("d", 4)];
    v[1].requires = vec!["a".into()];
    v[2].requires = vec!["b".into()];
    v[3].conflicts = vec!["a".into()];
    let mut c = Choices::new();
    let st = resolve(&v, &c, GameTag::Sr1);
    assert_eq!(st[..3], [Status::Active, Status::Active, Status::Active]);
    assert!(matches!(&st[3], Status::Blocked(w) if w.contains('a'))); // later one stops
    c.insert("a".into(), false);
    let st = resolve(&v, &c, GameTag::Sr1);
    assert!(matches!(st[1], Status::Blocked(_)) && matches!(st[2], Status::Blocked(_)), "{st:?}"); // c needs b needs a
    assert_eq!(st[3], Status::Active);
    // the menu: turning c on brings a and b and stops d
    let msg = set_choice(&v, &mut c, "c", true).unwrap();
    assert!(chosen(&v[0], &c) && chosen(&v[1], &c) && !chosen(&v[3], &c), "{msg}");
    assert_eq!(resolve(&v, &c, GameTag::Sr1)[..3], [Status::Active, Status::Active, Status::Active]);
    // circles end
    v[0].requires = vec!["c".into()];
    assert_eq!(resolve(&v, &c, GameTag::Sr1)[0], Status::Active);
    set_choice(&v, &mut c, "a", true);
    v[0].requires = vec!["gone".into()];
    assert!(matches!(&resolve(&v, &c, GameTag::Sr1)[0], Status::Blocked(w) if w.contains("not installed")));
    // the wrong game
    let mut s = vec![m("x", 1)];
    s[0].game = GameTag::Sr2;
    assert_eq!(resolve(&s, &Choices::new(), GameTag::Sr1), [Status::OtherGame]);
    assert_eq!(resolve(&s, &Choices::new(), GameTag::Sr2), [Status::Active]);
}

#[test]
fn mods175_choices_round_trip() {
    let c = parse_choices("# x\nbowling = off\r\nbasketball=on\nold-mod = 1\nBad Id = on\nx = maybe\n");
    assert_eq!(c.len(), 3);
    assert_eq!(parse_choices(&choices_text(&c)), c);
    assert!(!c["bowling"] && c["basketball"]);
}

#[test]
fn mods175_active_set() {
    let mut b = m("bowling", 10);
    b.features = vec!["bowling".into()];
    b.content.buildings = vec!["mods/bowling/buildings/Bowling.bld".into()];
    let mut t1 = m("t1", 20);
    t1.content.textures = vec![("wall".into(), "one".into())];
    let mut t2 = m("t2", 30);
    t2.content.textures = vec![("wall".into(), "two".into())];
    let v = vec![b, t1, t2];
    let mut c = Choices::new();
    let a = build_active(&v, &resolve(&v, &c, GameTag::Sr1));
    assert_eq!(a.features, [true, true]); // basketball: nobody claims it -> as before mods
    assert_eq!(a.textures["wall"], PathBuf::from("two")); // the later mod wins
    assert_eq!(a.buildings.len(), 1);
    c.insert("bowling".into(), false);
    let a = build_active(&v, &resolve(&v, &c, GameTag::Sr1));
    assert_eq!(a.features, [false, true]);
    assert!(a.buildings.is_empty() && a.no_old_bowling);
    assert!(a.owned.contains("bowling.bld")); // buildmods/bowling.bld must not come back
}

#[test]
fn mods176_an_edited_mod_is_noticed() {
    let root = tmp("stamp");
    put(root.join("demo/mod.toml"), OK);
    put(root.join("demo/props/bin.obj"), "v 0 0 0");
    let a = load_mod(&root.join("demo"));
    assert_eq!((a.content.props.len(), a.stamp), (1, load_mod(&root.join("demo")).stamp));
    put(root.join("demo/props/bin.obj"), "v 0 0 0 ");
    let b = load_mod(&root.join("demo"));
    assert_ne!(a.stamp, b.stamp);
    let set = |mut m: Mod| {
        m.default_on = true;
        build_active(&[m], &[Status::Active])
    };
    assert_ne!(set(a), set(b)); // so the next game start makes a new set
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn mods175_images_have_limits() {
    let png = |w: u32, h: u32, data: bool| {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgb);
        let mut wr = e.write_header().unwrap();
        if data {
            wr.write_image_data(&vec![200u8; (w * h * 3) as usize]).unwrap();
        }
        drop(wr);
        out
    };
    let (w, h, px) = decode_png(&png(5, 3, true), 64).unwrap();
    assert_eq!((w, h, px.len()), (5, 3, 60));
    assert_eq!(px[..4], [200, 200, 200, 255]);
    assert!(decode_png(&png(65, 3, true), 64).unwrap_err().contains("65x3"));
    // a header that promises 100000 x 100000 pixels must not allocate them
    assert!(decode_png(&png(100_000, 100_000, false), MAX_IMAGE_DIM).is_err());
    assert!(decode_png(b"not a png", 64).is_err());
    let mut cut = png(40, 40, true);
    cut.truncate(cut.len() / 2);
    assert!(decode_png(&cut, 64).is_err());
}

#[test]
fn mods175_tables_are_checked() {
    assert!(check_table("a.xtbl", b"<?xml version=\"1.0\"?><root><Table><!-- <x> --><Name>A</Name><E/></Table></root>").is_ok());
    for bad in ["<root><a></root>", "<root>", "</root>", "plain text", "<a", "<!-- x"] {
        assert!(check_table("a.xtbl", bad.as_bytes()).is_err(), "{bad}");
    }
    assert!(check_table("a.xtbl", "<a>".repeat(500).as_bytes()).is_err());
    assert!(check_table("US_Strings.txt", b"anything").is_ok());
}

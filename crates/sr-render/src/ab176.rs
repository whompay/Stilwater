// SPDX-License-Identifier: Apache-2.0
//! world176 QA harness (#314): old / new game runs back to back under ONE hold of the game slot, so that nothing else runs in between.
//! `cargo test -p sr-render --lib ab176_runs -- --ignored --nocapture`, env EXE (set by the job .bat), AB176_FILE = text file with lines
//! 'env NAME=VALUE' or game arguments, AB176_OUT = log file, AB176_QUIET=1 = also hold the second build slot (no build during the runs).
#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};
    struct Lock(PathBuf);
    impl Drop for Lock {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }
    /// Same protocol as the .bat files: mkdir = mine, owner.txt = who.
    fn take(p: PathBuf, max: Duration) -> Option<Lock> {
        let t = Instant::now();
        while std::fs::create_dir(&p).is_err() {
            if t.elapsed() > max { return None; }
            std::thread::sleep(Duration::from_millis(400));
        }
        let _ = std::fs::write(p.join("owner.txt"), "scene12\r\n");
        Some(Lock(p))
    }
    /// (busy, total) CPU time of the whole PC, and the CPU time of one process, in 100 ns.
    #[cfg(windows)]
    fn cpu(p: Option<&std::process::Child>) -> (u64, u64, u64) {
        use std::os::windows::io::AsRawHandle;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetSystemTimes(i: *mut u64, k: *mut u64, u: *mut u64) -> i32;
            fn GetProcessTimes(h: isize, c: *mut u64, e: *mut u64, k: *mut u64, u: *mut u64) -> i32;
        }
        let (mut i, mut k, mut u) = (0u64, 0u64, 0u64);
        let (mut c, mut e, mut pk, mut pu) = (0u64, 0u64, 0u64, 0u64);
        unsafe {
            GetSystemTimes(&mut i, &mut k, &mut u); // kernel time includes idle time
            if let Some(p) = p { GetProcessTimes(p.as_raw_handle() as isize, &mut c, &mut e, &mut pk, &mut pu); }
        }
        (k + u - i, k + u, pk + pu)
    }
    #[cfg(not(windows))]
    fn cpu(_: Option<&std::process::Child>) -> (u64, u64, u64) { (0, 1, 0) }
    /// Wait (at most 45 s) until the rest of the PC is quiet: < 12 % CPU for 3 s.
    fn calm() {
        let t = Instant::now();
        let mut ok = 0;
        while ok < 3 && t.elapsed() < Duration::from_secs(45) {
            let a = cpu(None);
            std::thread::sleep(Duration::from_secs(1));
            let b = cpu(None);
            if (b.0 - a.0) as f64 / ((b.1 - a.1).max(1) as f64) < 0.12 { ok += 1; } else { ok = 0; }
        }
    }
    #[test]
    #[ignore = "QA: starts the game"]
    fn ab176_runs() {
        let v = |n: &str| std::env::var(n).unwrap_or_default().trim().to_string();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let ipc = root.join("claude_ipc");
        let list = std::fs::read_to_string(root.join(v("AB176_FILE"))).expect("AB176_FILE");
        let out = root.join(v("AB176_OUT"));
        let _quiet = (v("AB176_QUIET") == "1").then(|| ["build.slot1", "build.slot2"].iter().find_map(|s| {
            let mine = std::fs::read_to_string(ipc.join(s).join("owner.txt")).is_ok_and(|o| o.trim() == "scene12");
            (!mine).then(|| take(ipc.join(s), Duration::from_secs(1500))).flatten()
        }));
        let _game = take(ipc.join("gpu.lock"), Duration::from_secs(2400)).expect("game slot");
        let mut env: Vec<(String, String)> = Vec::new();
        let log = std::fs::OpenOptions::new().create(true).append(true).open(&out).expect("log");
        use std::io::Write;
        let t0 = Instant::now(); // hard limit: the slots go back after 10 minutes at most, whatever hangs
        for l in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if let Some((k, x)) = l.strip_prefix("env ").and_then(|e| e.split_once('=')) {
                env.retain(|e| e.0 != k);
                env.push((k.into(), x.into()));
                let _ = writeln!(&log, "ENV {k}={x}");
                continue;
            }
            if t0.elapsed() > Duration::from_secs(540) { println!("ab176: time is up, skipped {l}"); continue; }
            let _ = writeln!(&log, "RUN {l}");
            let mut c = std::process::Command::new(v("EXE"));
            c.current_dir(root.join("stilwater")).args(l.split_whitespace()).stdout(log.try_clone().expect("log")).stderr(log.try_clone().expect("log"));
            for (k, x) in &env { if x.is_empty() { c.env_remove(k); } else { c.env(k, x); } }
            if v("AB176_QUIET") == "1" { calm(); }
            let c0 = cpu(None);
            let t = Instant::now();
            let mut p = c.spawn().expect("start");
            let code = loop {
                if let Ok(Some(s)) = p.try_wait() { break s.code(); }
                if t.elapsed() > Duration::from_secs(120) { let _ = p.kill(); let _ = p.wait(); break None; }
                std::thread::sleep(Duration::from_millis(200));
            };
            // CPU use of everything except the game: a run with much of it is not clean
            let c1 = cpu(Some(&p));
            let tot = (c1.1 - c0.1).max(1) as f64;
            let other = (c1.0 - c0.0).saturating_sub(c1.2) as f64 / tot * 100.0;
            println!("ab176: {:.0} s exit {code:?} other load {other:.0} % game {:.0} % | {}", t.elapsed().as_secs_f32(), c1.2 as f64 / tot * 100.0, env.iter().find(|e| e.0.contains("FT175")).map_or(l, |e| e.1.as_str()));
            let _ = writeln!(&log, "EXIT {code:?}");
        }
        let _ = writeln!(&log, "ALL DONE");
    }
}

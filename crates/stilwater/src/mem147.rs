// SPDX-License-Identifier: Apache-2.0
//! perf147 MEM147 (diag, log only): process + system memory at a big hitch and every 5 s, to tell paging /
//! commit-limit stalls (pagefile growth holds the heap lock: every allocating thread freezes, the audio callback
//! keeps running = 14100 3.4 / 5.7 s freezes) from code stalls. Windows only; STILWATER_MEM147=0 = off.

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MEM147").map_or(true, |v| v.trim() != "0"))
}

#[cfg(windows)]
#[allow(non_snake_case)]
mod sys {
    #[repr(C)]
    pub struct MemStatus {
        pub dwLength: u32,
        pub dwMemoryLoad: u32,
        pub ullTotalPhys: u64,
        pub ullAvailPhys: u64,
        pub ullTotalPageFile: u64,
        pub ullAvailPageFile: u64,
        pub ullTotalVirtual: u64,
        pub ullAvailVirtual: u64,
        pub ullAvailExtendedVirtual: u64,
    }
    #[repr(C)]
    pub struct ProcMem {
        pub cb: u32,
        pub PageFaultCount: u32,
        pub PeakWorkingSetSize: usize,
        pub WorkingSetSize: usize,
        pub QuotaPeakPagedPoolUsage: usize,
        pub QuotaPagedPoolUsage: usize,
        pub QuotaPeakNonPagedPoolUsage: usize,
        pub QuotaNonPagedPoolUsage: usize,
        pub PagefileUsage: usize,
        pub PeakPagefileUsage: usize,
        pub PrivateUsage: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GlobalMemoryStatusEx(b: *mut MemStatus) -> i32;
        pub fn GetCurrentProcess() -> isize;
        pub fn K32GetProcessMemoryInfo(p: isize, c: *mut ProcMem, cb: u32) -> i32;
        pub fn SetProcessWorkingSetSizeEx(p: isize, min: usize, max: usize, flags: u32) -> i32; // world176
    }
}

/// One line: process private commit / working set / page faults since the last line, system commit used / limit, free RAM.
pub fn line(reason: &str) -> String {
    #[cfg(windows)]
    unsafe {
        static LAST_PF: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let mut m: sys::MemStatus = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<sys::MemStatus>() as u32;
        let mut p: sys::ProcMem = std::mem::zeroed();
        p.cb = std::mem::size_of::<sys::ProcMem>() as u32;
        let ok1 = sys::GlobalMemoryStatusEx(&mut m) != 0;
        let ok2 = sys::K32GetProcessMemoryInfo(sys::GetCurrentProcess(), &mut p, p.cb) != 0;
        if !(ok1 && ok2) {
            return format!("mem147 {reason}: query failed");
        }
        let gb = |b: u64| b as f64 / 1073741824.0;
        let pf = p.PageFaultCount.wrapping_sub(LAST_PF.swap(p.PageFaultCount, std::sync::atomic::Ordering::Relaxed));
        format!(
            "mem147 {reason}: proc private {:.2} GB ws {:.2} GB peak ws {:.2} GB pagefaults +{pf} | system commit {:.1}/{:.1} GB, RAM free {:.1}/{:.1} GB (load {}%){}",
            gb(p.PrivateUsage as u64), gb(p.WorkingSetSize as u64), gb(p.PeakWorkingSetSize as u64),
            gb(m.ullTotalPageFile - m.ullAvailPageFile), gb(m.ullTotalPageFile), gb(m.ullAvailPhys), gb(m.ullTotalPhys), m.dwMemoryLoad, crate::bigcache176::report()
        )
    }
    #[cfg(not(windows))]
    {
        format!("mem147 {reason}: n/a")
    }
}

/// STILWATER_MEM147=2: page faults per perf15 lap (diag; one process query per lap).
pub fn pf_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MEM147").is_ok_and(|v| v.trim() == "2"))
}

/// Process page-fault count (all threads).
pub fn faults() -> u32 {
    #[cfg(windows)]
    unsafe {
        let mut p: sys::ProcMem = std::mem::zeroed();
        p.cb = std::mem::size_of::<sys::ProcMem>() as u32;
        if sys::K32GetProcessMemoryInfo(sys::GetCurrentProcess(), &mut p, p.cb) != 0 {
            return p.PageFaultCount;
        }
    }
    0
}

thread_local!(static PF: std::cell::RefCell<(u32, u32, Vec<(&'static str, u64)>)> = const { std::cell::RefCell::new((0, 0, Vec::new())) });

/// perf15 lap hook: faults since the previous lap go to `name`.
pub fn pf_lap(name: &'static str) {
    let c = faults();
    PF.with(|p| {
        let mut p = p.borrow_mut();
        let d = c.wrapping_sub(p.0) as u64;
        let first = p.0 == 0;
        p.0 = c;
        if first || d > 10_000_000 {
            return;
        }
        match p.2.iter_mut().find(|e| e.0 == name) {
            Some(e) => e.1 += d,
            None => p.2.push((name, d)),
        }
    });
}

/// perf15 end-of-frame hook.
pub fn pf_frame() {
    pf_lap("end");
    PF.with(|p| p.borrow_mut().1 += 1);
}

/// Per-frame average faults by lap, biggest first (resets).
pub fn pf_report() -> String {
    PF.with(|p| {
        let mut p = p.borrow_mut();
        let n = p.1.max(1) as f64;
        let mut v = std::mem::take(&mut p.2);
        p.1 = 0;
        v.sort_by(|a, b| b.1.cmp(&a.1));
        let tot: u64 = v.iter().map(|e| e.1).sum();
        let mut s = format!("mem147 pf/frame {:.0} (x4 KB):", tot as f64 / n);
        for (k, c) in v.iter().take(10) {
            s += &format!(" {k}={:.0}", *c as f64 / n);
        }
        s
    })
}

/// world176 KEEPMEM176 (#314 / #259): when the PC runs low on RAM, Windows pages the game out (measured 18453: working set 3.0 -> 1.2 GB
/// of 4 GB, then 150-190 ms stalls in random main-thread steps that touch the paged-out memory). This asks Windows to keep at least
/// 1.5 GB of the game in RAM (GUESSED size; only on a PC with 12 GB or more). Default OFF until proven, STILWATER_KEEPMEM176=1 = on.
pub fn keep176() {
    if !std::env::var("STILWATER_KEEPMEM176").is_ok_and(|v| v.trim() == "1") { return; }
    #[cfg(windows)]
    unsafe {
        let mut m: sys::MemStatus = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<sys::MemStatus>() as u32;
        if sys::GlobalMemoryStatusEx(&mut m) == 0 || m.ullTotalPhys < 12 << 30 { return; }
        let (min, max) = (1536usize << 20, 8192usize << 20);
        // flags: 1 = hard minimum, 2 = soft minimum, 8 = no hard maximum
        let hard = sys::SetProcessWorkingSetSizeEx(sys::GetCurrentProcess(), min, max, 1 | 8) != 0;
        let soft = !hard && sys::SetProcessWorkingSetSizeEx(sys::GetCurrentProcess(), min, max, 2 | 8) != 0;
        log::info!("keepmem176: keep {} MB in RAM: hard {hard} soft {soft}", min >> 20);
    }
}

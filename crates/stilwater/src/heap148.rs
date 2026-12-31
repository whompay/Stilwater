// SPDX-License-Identifier: Apache-2.0
//! mem148 HEAP148 (#259 memory census, diag, default OFF; STILWATER_HEAP148=1 on): counting global allocator.
//! Live heap bytes + every live allocation >= BIG bytes with its tag (allocating thread name, '>' + the last
//! perf15 lap on the main thread = the section that ran after that lap), summed per tag in the 5 s perf15 report.
//! Off = one relaxed atomic load per alloc / free.
use std::alloc::{GlobalAlloc, Layout}; // world176: System is called in bigcache176.rs
use std::cell::{Cell, UnsafeCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};

pub struct Count148;

static ON: AtomicBool = AtomicBool::new(false);
static LIVE: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);
const BIG: usize = 256 << 10;
const N: usize = 1 << 16;
const TAGN: usize = 24;

#[derive(Clone, Copy)]
struct E {
    p: usize,
    size: usize,
    tag: [u8; TAGN],
}
const EMPTY: E = E { p: 0, size: 0, tag: [0; TAGN] };

struct Table {
    lock: AtomicBool,
    e: UnsafeCell<[E; N]>,
    n: UnsafeCell<usize>,
}
unsafe impl Sync for Table {}
static T: Table = Table { lock: AtomicBool::new(false), e: UnsafeCell::new([EMPTY; N]), n: UnsafeCell::new(0) };
static LOST: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static GUARD: Cell<bool> = const { Cell::new(false) };
    static LAP: Cell<&'static str> = const { Cell::new("") };
}

/// Call first thing in main (reads the env switch).
pub fn init() {
    if std::env::var("STILWATER_HEAP148").is_ok_and(|v| v.trim() == "1") {
        ON.store(true, Relaxed);
    }
}
pub fn on() -> bool {
    ON.load(Relaxed)
}
/// perf15 lap hook (main thread): big allocations after this lap are tagged main>name.
pub fn lap(name: &'static str) {
    if on() {
        let _ = LAP.try_with(|c| c.set(name));
    }
}

fn slot(p: usize) -> usize {
    ((p as u64 >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - 16)) as usize
}
fn lock() {
    while T.lock.compare_exchange_weak(false, true, Acquire, Relaxed).is_err() {
        std::hint::spin_loop();
    }
}
fn unlock() {
    T.lock.store(false, Release);
}

fn tag() -> [u8; TAGN] {
    let mut t = [0u8; TAGN];
    let mut at = 0;
    let mut put = |s: &str, at: &mut usize| {
        for b in s.bytes() {
            if *at < TAGN {
                t[*at] = b;
                *at += 1;
            }
        }
    };
    let reent = GUARD.try_with(|g| g.replace(true)).unwrap_or(true);
    if reent {
        put("reent", &mut at);
        return t;
    }
    let th = std::thread::current();
    put(th.name().unwrap_or("?"), &mut at);
    drop(th);
    let lap = LAP.try_with(|c| c.get()).unwrap_or("");
    if !lap.is_empty() {
        put(">", &mut at);
        put(lap, &mut at);
    }
    let _ = GUARD.try_with(|g| g.set(false));
    t
}

fn insert(p: usize, size: usize) {
    let tg = tag();
    lock();
    unsafe {
        let e = &mut *T.e.get();
        let n = &mut *T.n.get();
        if *n >= N * 3 / 4 {
            LOST.fetch_add(1, Relaxed);
        } else {
            let mut i = slot(p);
            while e[i].p != 0 {
                i = (i + 1) & (N - 1);
            }
            e[i] = E { p, size, tag: tg };
            *n += 1;
        }
    }
    unlock();
}

fn remove(p: usize) {
    lock();
    unsafe {
        let e = &mut *T.e.get();
        let n = &mut *T.n.get();
        let mut i = slot(p);
        let mut found = false;
        for _ in 0..N {
            if e[i].p == 0 {
                break;
            }
            if e[i].p == p {
                found = true;
                break;
            }
            i = (i + 1) & (N - 1);
        }
        if found {
            *n -= 1;
            // backward-shift delete (linear probing)
            loop {
                e[i] = EMPTY;
                let mut j = i;
                loop {
                    j = (j + 1) & (N - 1);
                    if e[j].p == 0 {
                        break;
                    }
                    let k = slot(e[j].p);
                    let skip = if i <= j { i < k && k <= j } else { i < k || k <= j };
                    if !skip {
                        e[i] = e[j];
                        i = j;
                        j = usize::MAX;
                        break;
                    }
                }
                if j != usize::MAX {
                    break;
                }
            }
        }
    }
    unlock();
}

fn add(size: usize) {
    let v = LIVE.fetch_add(size as isize, Relaxed) + size as isize;
    if v > PEAK.load(Relaxed) {
        PEAK.store(v, Relaxed);
    }
}

unsafe impl GlobalAlloc for Count148 {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { crate::bigcache176::alloc(l) };
        if !p.is_null() && ON.load(Relaxed) {
            add(l.size());
            if l.size() >= BIG {
                insert(p as usize, l.size());
            }
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { crate::bigcache176::alloc_zeroed(l) };
        if !p.is_null() && ON.load(Relaxed) {
            add(l.size());
            if l.size() >= BIG {
                insert(p as usize, l.size());
            }
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if ON.load(Relaxed) {
            LIVE.fetch_sub(l.size() as isize, Relaxed);
            if l.size() >= BIG {
                remove(p as usize);
            }
        }
        unsafe { crate::bigcache176::dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let q = unsafe { crate::bigcache176::realloc(p, l, new) };
        if !q.is_null() && ON.load(Relaxed) {
            LIVE.fetch_sub(l.size() as isize, Relaxed);
            add(new);
            if l.size() >= BIG {
                remove(p as usize);
            }
            if new >= BIG {
                insert(q as usize, new);
            }
        }
        q
    }
}

/// 5 s report: live heap, big allocations per tag (biggest first).
pub fn report() -> String {
    const K: usize = 96;
    let mut agg = [([0u8; TAGN], 0usize, 0usize); K];
    let mut used = 0usize;
    let (mut big, mut nbig) = (0usize, 0usize);
    lock();
    unsafe {
        let e = &*T.e.get();
        for x in e.iter() {
            if x.p == 0 {
                continue;
            }
            big += x.size;
            nbig += 1;
            let mut k = 0;
            while k < used && agg[k].0 != x.tag {
                k += 1;
            }
            if k == used {
                if used < K {
                    agg[k].0 = x.tag;
                    used += 1;
                } else {
                    k = K - 1;
                }
            }
            agg[k].1 += x.size;
            agg[k].2 += 1;
        }
    }
    unlock();
    let mut v: Vec<_> = agg[..used].to_vec();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    let gb = |b: f64| b / 1073741824.0;
    let mut s = format!(
        "heap148 live {:.2} GB peak {:.2} GB | big>=256K {:.2} GB n {nbig} lost {} | small {:.2} GB |",
        gb(LIVE.load(Relaxed) as f64),
        gb(PEAK.load(Relaxed) as f64),
        gb(big as f64),
        LOST.load(Relaxed),
        gb((LIVE.load(Relaxed) as f64) - big as f64)
    );
    for (t, b, n) in v.iter().take(18) {
        let end = t.iter().position(|&c| c == 0).unwrap_or(TAGN);
        s += &format!(" {}={:.0}MB/{n}", String::from_utf8_lossy(&t[..end]), *b as f64 / 1048576.0);
    }
    s
}

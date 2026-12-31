// SPDX-License-Identifier: Apache-2.0
//! world176 BIGCACHE176 (#314 / #259): keeps freed big heap blocks (128 KB - 16 MB) for the next allocation of the same size class.
//! WHY (measured s147 MEM147=2 + s176 18453): Windows gives every big block back to the system on free and maps fresh zeroed pages on the next
//! allocation: 5.4-6.7 million page faults per 45 s run (~22 GB of pages), 300 per frame standing, 1300-7000 per frame driving, and each
//! free / fault takes the process-wide memory lock that the main thread also needs.
//! At most CAP bytes are held. Default OFF until measured, STILWATER_BIGCACHE176=1 = on.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};

const MIN: usize = 128 << 10;
const MAX: usize = 16 << 20;
/// 8 steps per doubling (at most 12.5 % unused tail), 7 doublings + the top size.
const CLASSES: usize = 7 * 8 + 1;
const DEEP: usize = 24;
/// Bytes held at most (GUESSED: about two frames of the drive-route churn).
const CAP: usize = 96 << 20;

struct Pool {
    lock: AtomicBool,
    n: UnsafeCell<[usize; CLASSES]>,
    p: UnsafeCell<[[usize; DEEP]; CLASSES]>,
}
unsafe impl Sync for Pool {}
static POOL: Pool = Pool { lock: AtomicBool::new(false), n: UnsafeCell::new([0; CLASSES]), p: UnsafeCell::new([[0; DEEP]; CLASSES]) };
static HELD: AtomicUsize = AtomicUsize::new(0);
static HIT: AtomicUsize = AtomicUsize::new(0);
static MISS: AtomicUsize = AtomicUsize::new(0);
/// 0 = switch not read yet, 1 = off, 2 = on. Never changes after the first allocation (a block must be freed the way it was made).
static STATE: AtomicU8 = AtomicU8::new(0);

/// The switch, read without touching the Rust heap (this runs inside the allocator).
#[cfg(windows)]
fn read_switch() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetEnvironmentVariableA(name: *const u8, buf: *mut u8, n: u32) -> u32;
    }
    let mut b = [0u8; 8];
    let n = unsafe { GetEnvironmentVariableA(c"STILWATER_BIGCACHE176".as_ptr().cast(), b.as_mut_ptr(), 8) };
    n == 1 && b[0] == b'1'
}
#[cfg(not(windows))]
fn read_switch() -> bool { false }

pub fn on() -> bool {
    match STATE.load(Relaxed) {
        0 => {
            // two threads may both read it: same answer, the environment does not change before main
            let on = read_switch();
            STATE.store(if on { 2 } else { 1 }, Relaxed);
            on
        }
        s => s == 2,
    }
}

/// Size class of `size` (MIN..=MAX) and its real block size.
fn class(size: usize) -> (usize, usize) {
    let s = size.max(MIN);
    let oct = (usize::BITS - 1 - s.leading_zeros()) as usize; // 17..=24
    let step = 1usize << (oct - 3);
    let k = (s - (1usize << oct)).div_ceil(step); // 0..=8
    ((oct - 17) * 8 + k, (1usize << oct) + k * step)
}
fn fits(l: &Layout) -> bool { l.size() >= MIN && l.size() <= MAX && l.align() <= 16 }

fn lock() {
    while POOL.lock.compare_exchange_weak(false, true, Acquire, Relaxed).is_err() { std::hint::spin_loop(); }
}
fn unlock() { POOL.lock.store(false, Release); }

fn pop(c: usize, bytes: usize) -> *mut u8 {
    lock();
    let r = unsafe {
        let n = &mut (*POOL.n.get())[c];
        if *n == 0 { 0 } else { *n -= 1; (*POOL.p.get())[c][*n] }
    };
    unlock();
    if r != 0 { HELD.fetch_sub(bytes, Relaxed); HIT.fetch_add(1, Relaxed); } else { MISS.fetch_add(1, Relaxed); }
    r as *mut u8
}
fn push(c: usize, bytes: usize, p: *mut u8) -> bool {
    if HELD.fetch_add(bytes, Relaxed) + bytes > CAP { HELD.fetch_sub(bytes, Relaxed); return false; }
    lock();
    let ok = unsafe {
        let n = &mut (*POOL.n.get())[c];
        if *n < DEEP { (*POOL.p.get())[c][*n] = p as usize; *n += 1; true } else { false }
    };
    unlock();
    if !ok { HELD.fetch_sub(bytes, Relaxed); }
    ok
}

/// # Safety
/// Same contract as `GlobalAlloc::alloc`.
pub unsafe fn alloc(l: Layout) -> *mut u8 {
    if !fits(&l) || !on() { return unsafe { System.alloc(l) }; }
    unsafe { take(l.size()) }
}
/// A block of the class of `size` (reused or new, contents undefined).
unsafe fn take(size: usize) -> *mut u8 {
    let (c, b) = class(size);
    let p = pop(c, b);
    if !p.is_null() { return p; }
    unsafe { System.alloc(Layout::from_size_align_unchecked(b, 16)) }
}
unsafe fn give(p: *mut u8, size: usize) {
    let (c, b) = class(size);
    if !push(c, b, p) { unsafe { System.dealloc(p, Layout::from_size_align_unchecked(b, 16)) }; }
}
/// # Safety
/// Same contract as `GlobalAlloc::alloc_zeroed`.
pub unsafe fn alloc_zeroed(l: Layout) -> *mut u8 {
    if !fits(&l) || !on() { return unsafe { System.alloc_zeroed(l) }; }
    let (c, b) = class(l.size());
    let p = pop(c, b);
    if !p.is_null() {
        unsafe { p.write_bytes(0, l.size()) };
        return p;
    }
    unsafe { System.alloc_zeroed(Layout::from_size_align_unchecked(b, 16)) }
}
/// # Safety
/// Same contract as `GlobalAlloc::dealloc`.
pub unsafe fn dealloc(p: *mut u8, l: Layout) {
    if !fits(&l) || !on() { return unsafe { System.dealloc(p, l) }; }
    unsafe { give(p, l.size()) }
}
/// # Safety
/// Same contract as `GlobalAlloc::realloc`.
pub unsafe fn realloc(p: *mut u8, l: Layout, new: usize) -> *mut u8 {
    let Ok(nl) = Layout::from_size_align(new, l.align()) else { return std::ptr::null_mut() };
    let (was, is) = (fits(&l), fits(&nl));
    if (!was && !is) || !on() { return unsafe { System.realloc(p, l, new) }; }
    if was && is && class(l.size()).0 == class(new).0 { return p; }
    unsafe {
        let q = alloc(nl);
        if !q.is_null() {
            std::ptr::copy_nonoverlapping(p, q, l.size().min(new));
            dealloc(p, l);
        }
        q
    }
}

/// For the mem147 lines: reused / new blocks since the start, MB held.
pub fn report() -> String {
    if !on() { return String::new(); }
    format!(" | bigcache reused {} new {} held {} MB", HIT.load(Relaxed), MISS.load(Relaxed), HELD.load(Relaxed) >> 20)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bigcache176_classes() {
        let mut last = (0, 0);
        let mut s = MIN;
        while s <= MAX {
            let (c, b) = class(s);
            assert!(b >= s && b <= s + s / 8 + 1, "{s} -> {b}");
            assert!(c < CLASSES && c >= last.0 && b >= last.1);
            assert_eq!(class(b), (c, b), "a full block stays in its class");
            last = (c, b);
            s += 4093;
        }
        assert_eq!(class(MAX), (CLASSES - 1, MAX));
    }
    /// The pool itself; the switch stays off here (turning it on in a running process would mix exact and rounded blocks).
    #[test]
    fn bigcache176_reuse() {
        unsafe {
            let n = MAX - 5;
            let p = take(n);
            p.add(class(n).1 - 1).write(7);
            give(p, n);
            let q = take(MAX - 77);
            assert_eq!(p, q, "same class = same block");
            give(q, n);
            // more blocks than the pool keeps: the rest goes back to the system
            let v: Vec<*mut u8> = (0..DEEP + 3).map(|_| take(MAX)).collect();
            for x in v { give(x, MAX); }
        }
        assert!(HELD.load(Relaxed) <= CAP);
    }
}

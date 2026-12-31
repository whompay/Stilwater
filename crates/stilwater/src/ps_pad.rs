// SPDX-License-Identifier: Apache-2.0
//! pspad179: Sony pads (DualShock 4, DualSense, DualSense Edge) read directly over HID.
//!
//! XInput does not list these pads, so Windows' own HID stack is used (setupapi + hid.dll, no driver,
//! no new crate), by USB cable or Bluetooth. One scan thread looks for pads every 2 s; each pad has a
//! reader thread that blocks in ReadFile, so the frame loop only copies the latest state.
//! The state is converted to the XInput layout (cross = A, circle = B, square = X, triangle = Y,
//! L1 / R1 = LB / RB, Options = START, Share / Create / touchpad click = BACK), so every control
//! mapping behind `input_device::Pad` stays the same.
//! Pads are opened read-only: nothing is ever written to them (no rumble, no light bar).
//! Env: STILWATER_PSPAD=0 = off.

use crate::input_device::{self as dev, XGamepad};
use std::sync::{Mutex, OnceLock};

const SONY_VID: u16 = 0x054C;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    DualShock4,
    DualSense,
}

fn model(vid: u16, pid: u16) -> Option<Model> {
    if vid != SONY_VID {
        return None;
    }
    match pid {
        0x05C4 | 0x09CC | 0x0BA0 => Some(Model::DualShock4), // v1, v2, Sony USB wireless adaptor
        0x0CE6 | 0x0DF2 => Some(Model::DualSense),           // DualSense, DualSense Edge
        _ => None,
    }
}

/// 0..255 (128 = centre) -> XInput's signed 16 bit.
fn axis(v: u8) -> i16 {
    ((v as f32 - 127.5) / 127.5 * 32767.0).round().clamp(-32767.0, 32767.0) as i16
}

/// Decode one input report (`r[0]` = report id). None = not a pad state report.
pub fn parse(m: Model, r: &[u8]) -> Option<XGamepad> {
    // offsets of: left stick x, L2 analog, buttons (hat + faces, shoulders, PS / touchpad click)
    let (sticks, trig, btn) = match (m, *r.first()?) {
        // DualSense, USB: the full 64 byte report 0x01
        (Model::DualSense, 0x01) if r.len() == 64 => (1, 5, 8),
        // DualSense, Bluetooth, full report
        (Model::DualSense, 0x31) => (2, 6, 9),
        // DualShock 4, Bluetooth, full report
        (Model::DualShock4, 0x11) => (3, 10, 7),
        // DualShock 4 USB + the short Bluetooth report of both pads
        (_, 0x01) => (1, 8, 5),
        _ => return None,
    };
    if r.len() < (trig + 2).max(btn + 3) {
        return None;
    }
    let (b0, b1, b2) = (r[btn], r[btn + 1], r[btn + 2]);
    let mut h = match b0 & 0x0F {
        0 => dev::DPAD_UP,
        1 => dev::DPAD_UP | dev::DPAD_RIGHT,
        2 => dev::DPAD_RIGHT,
        3 => dev::DPAD_RIGHT | dev::DPAD_DOWN,
        4 => dev::DPAD_DOWN,
        5 => dev::DPAD_DOWN | dev::DPAD_LEFT,
        6 => dev::DPAD_LEFT,
        7 => dev::DPAD_LEFT | dev::DPAD_UP,
        _ => 0,
    };
    for (byte, bit, out) in [
        (b0, 0x10, dev::X), // square
        (b0, 0x20, dev::A), // cross
        (b0, 0x40, dev::B), // circle
        (b0, 0x80, dev::Y), // triangle
        (b1, 0x01, dev::LB),
        (b1, 0x02, dev::RB),
        (b1, 0x10, dev::BACK), // Share / Create
        (b1, 0x20, dev::START), // Options
        (b1, 0x40, dev::LS),
        (b1, 0x80, dev::RS),
        (b2, 0x02, dev::BACK), // touchpad click
    ] {
        if byte & bit != 0 {
            h |= out;
        }
    }
    Some(XGamepad {
        buttons: h as u16, // all of the bits above are real XInput bits (< 0x10000)
        lt: r[trig],
        rt: r[trig + 1],
        lx: axis(r[sticks]),
        ly: axis(255 - r[sticks + 1]), // HID: 0 = up
        rx: axis(r[sticks + 2]),
        ry: axis(255 - r[sticks + 3]),
    })
}

/// A connected pad with its latest state.
#[derive(Clone, Debug)]
struct Open {
    id: u32,
    path: Vec<u16>,
    #[allow(dead_code)] // read by the probe test
    model: Model,
    /// None until the first report arrives.
    state: Option<XGamepad>,
}

static PADS: Mutex<Vec<Open>> = Mutex::new(Vec::new());

fn pads() -> std::sync::MutexGuard<'static, Vec<Open>> {
    PADS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Start the scan thread (first call only).
pub fn start() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        if std::env::var("STILWATER_PSPAD").as_deref() == Ok("0") {
            return;
        }
        #[cfg(windows)]
        if let Err(e) = std::thread::Builder::new().name("pspad-scan".into()).spawn(win::scan) {
            log::warn!("pspad179: scan thread: {e}");
        }
    });
}

/// Latest state of every connected pad that has reported: (id, state). Ids are never reused.
pub fn states() -> Vec<(u32, XGamepad)> {
    pads().iter().filter_map(|p| Some((p.id, p.state?))).collect()
}

#[cfg(windows)]
mod win {
    use super::{Open, model, pads, parse};
    use core::ffi::c_void;

    type Handle = *mut c_void;
    const INVALID: Handle = -1isize as Handle;
    const GENERIC_READ: u32 = 0x8000_0000;
    const SHARE_RW: u32 = 3;
    const OPEN_EXISTING: u32 = 3;
    const DIGCF_PRESENT_INTERFACE: u32 = 0x02 | 0x10;
    const HIDP_STATUS_SUCCESS: i32 = 0x0011_0000;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Guid(u32, u16, u16, [u8; 8]);

    #[repr(C)]
    struct InterfaceData {
        size: u32,
        class: Guid,
        flags: u32,
        reserved: usize,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Attributes {
        size: u32,
        vid: u16,
        pid: u16,
        version: u16,
    }

    /// HIDP_CAPS: 32 u16 (usage, usage page, input report length, ...).
    #[repr(C)]
    struct Caps([u16; 32]);

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(name: *const u16, access: u32, share: u32, sec: *const c_void, how: u32, flags: u32, template: Handle) -> Handle;
        fn ReadFile(h: Handle, buf: *mut u8, len: u32, read: *mut u32, overlapped: *mut c_void) -> i32;
        fn CloseHandle(h: Handle) -> i32;
    }
    #[link(name = "setupapi")]
    unsafe extern "system" {
        fn SetupDiGetClassDevsW(class: *const Guid, enumerator: *const u16, parent: Handle, flags: u32) -> Handle;
        fn SetupDiEnumDeviceInterfaces(set: Handle, info: *const c_void, class: *const Guid, index: u32, out: *mut InterfaceData) -> i32;
        fn SetupDiGetDeviceInterfaceDetailW(set: Handle, iface: *const InterfaceData, detail: *mut u32, size: u32, needed: *mut u32, info: *mut c_void) -> i32;
        fn SetupDiDestroyDeviceInfoList(set: Handle) -> i32;
    }
    #[link(name = "hid")]
    unsafe extern "system" {
        fn HidD_GetHidGuid(guid: *mut Guid);
        fn HidD_GetAttributes(h: Handle, a: *mut Attributes) -> u8;
        fn HidD_GetPreparsedData(h: Handle, data: *mut *mut c_void) -> u8;
        fn HidD_FreePreparsedData(data: *mut c_void) -> u8;
        fn HidP_GetCaps(data: *mut c_void, caps: *mut Caps) -> i32;
    }

    struct File(Handle);
    impl File {
        fn open(path: &[u16], access: u32) -> Option<Self> {
            // SAFETY: `path` is NUL-terminated (see `paths`).
            let h = unsafe { CreateFileW(path.as_ptr(), access, SHARE_RW, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut()) };
            (h != INVALID).then_some(Self(h))
        }
    }
    impl Drop for File {
        fn drop(&mut self) {
            // SAFETY: the handle is owned by this value.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// NUL-terminated device paths of the present Sony HID interfaces (other devices are not opened).
    fn paths() -> Vec<Vec<u16>> {
        let mut v = Vec::new();
        // SAFETY: plain setupapi enumeration; every struct is sized as the API asks.
        unsafe {
            let mut guid = Guid::default();
            HidD_GetHidGuid(&mut guid);
            let set = SetupDiGetClassDevsW(&guid, std::ptr::null(), std::ptr::null_mut(), DIGCF_PRESENT_INTERFACE);
            if set == INVALID {
                return v;
            }
            for i in 0.. {
                let mut d = InterfaceData { size: size_of::<InterfaceData>() as u32, class: Guid::default(), flags: 0, reserved: 0 };
                if SetupDiEnumDeviceInterfaces(set, std::ptr::null(), &guid, i, &mut d) == 0 {
                    break;
                }
                let mut need = 0u32;
                SetupDiGetDeviceInterfaceDetailW(set, &d, std::ptr::null_mut(), 0, &mut need, std::ptr::null_mut());
                if need < 8 {
                    continue;
                }
                // SP_DEVICE_INTERFACE_DETAIL_DATA_W: u32 cbSize (8 on x64, 6 on x86), then the path
                let mut buf = vec![0u32; (need as usize).div_ceil(4) + 1];
                buf[0] = if cfg!(target_pointer_width = "64") { 8 } else { 6 };
                if SetupDiGetDeviceInterfaceDetailW(set, &d, buf.as_mut_ptr(), need, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
                    continue;
                }
                let mut p: Vec<u16> = buf[1..].iter().flat_map(|w| [*w as u16, (*w >> 16) as u16]).take_while(|c| *c != 0).collect();
                // USB "vid_054c&pid_....", Bluetooth "vid&0002054c_pid&...."
                if String::from_utf16_lossy(&p).to_ascii_lowercase().contains("054c") {
                    p.push(0);
                    v.push(p);
                }
            }
            SetupDiDestroyDeviceInfoList(set);
        }
        v
    }

    /// (model, input report length) when the interface is the game pad of a known Sony pad.
    fn probe(path: &[u16]) -> Option<(super::Model, usize)> {
        let f = File::open(path, 0)?; // no access rights needed to ask what it is
        let mut a = Attributes { size: size_of::<Attributes>() as u32, ..Default::default() };
        // SAFETY: valid handle and out pointers; the preparsed data is freed below.
        unsafe {
            if HidD_GetAttributes(f.0, &mut a) == 0 {
                return None;
            }
            let m = model(a.vid, a.pid)?;
            let mut data = std::ptr::null_mut();
            if HidD_GetPreparsedData(f.0, &mut data) == 0 {
                return None;
            }
            let mut c = Caps([0; 32]);
            let ok = HidP_GetCaps(data, &mut c) == HIDP_STATUS_SUCCESS;
            HidD_FreePreparsedData(data);
            // generic desktop page, joystick / game pad
            (ok && c.0[1] == 1 && matches!(c.0[0], 4 | 5) && c.0[2] >= 10).then_some((m, c.0[2] as usize))
        }
    }

    pub fn scan() {
        let mut next_id = 0u32;
        let mut refused: Vec<Vec<u16>> = Vec::new(); // logged once per pad
        loop {
            let present = paths();
            refused.retain(|p| present.contains(p));
            for path in present {
                if pads().iter().any(|p| p.path == path) {
                    continue;
                }
                let Some((m, len)) = probe(&path) else { continue };
                let Some(f) = File::open(&path, GENERIC_READ) else {
                    if !refused.contains(&path) {
                        log::warn!("pspad179: {m:?} found but it cannot be opened (another program has it exclusively?)");
                        refused.push(path);
                    }
                    continue;
                };
                let id = next_id;
                next_id += 1;
                log::info!("pspad179: {m:?} connected (id {id}, {len} byte reports)");
                pads().push(Open { id, path, model: m, state: None });
                let handle = f.0 as usize;
                std::mem::forget(f); // the reader owns the handle now
                let spawned = std::thread::Builder::new().name("pspad-read".into()).spawn(move || read(File(handle as Handle), id, m, len));
                if let Err(e) = spawned {
                    log::warn!("pspad179: reader thread: {e}");
                    drop(File(handle as Handle));
                    pads().retain(|p| p.id != id);
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    }

    fn read(f: File, id: u32, m: super::Model, len: usize) {
        let mut buf = vec![0u8; len];
        loop {
            let mut n = 0u32;
            // SAFETY: `buf` holds `len` bytes; blocking read of one report.
            let ok = unsafe { ReadFile(f.0, buf.as_mut_ptr(), len as u32, &mut n, std::ptr::null_mut()) };
            if ok == 0 {
                break; // unplugged / switched off
            }
            if let Some(s) = parse(m, &buf[..n as usize])
                && let Some(p) = pads().iter_mut().find(|p| p.id == id)
            {
                p.state = Some(s);
            }
        }
        pads().retain(|p| p.id != id);
        log::info!("pspad179: {m:?} disconnected (id {id})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A neutral report with sticks at `s`, buttons at `b`, triggers at `t`.
    fn report(id: u8, len: usize, s: usize, b: usize) -> Vec<u8> {
        let mut r = vec![0u8; len];
        r[0] = id;
        r[s..s + 4].fill(128);
        r[b] = 8; // hat released
        r
    }

    #[test]
    fn pspad179_every_report_layout() {
        // (model, report id, length, sticks, triggers, buttons)
        for (m, id, len, s, t, b) in [
            (Model::DualShock4, 0x01, 64, 1, 8, 5),  // USB
            (Model::DualShock4, 0x01, 10, 1, 8, 5),  // Bluetooth, short
            (Model::DualShock4, 0x11, 547, 3, 10, 7), // Bluetooth, full (padded by Windows)
            (Model::DualSense, 0x01, 64, 1, 5, 8),   // USB
            (Model::DualSense, 0x01, 78, 1, 8, 5),   // Bluetooth, short (padded by Windows)
            (Model::DualSense, 0x31, 78, 2, 6, 9),   // Bluetooth, full
        ] {
            let mut r = report(id, len, s, b);
            let g = parse(m, &r).unwrap();
            assert_eq!((g.buttons, g.lt, g.rt), (0, 0, 0), "{m:?} {id:#x} {len}");
            assert!(g.lx.abs() < 300 && g.ly.abs() < 300);
            r[s] = 255; // left stick right
            r[s + 1] = 0; // left stick up
            r[s + 3] = 255; // right stick down
            r[t] = 200;
            r[t + 1] = 40;
            r[b] = 0x20 | 1; // cross + d-pad up-right
            r[b + 1] = 0x20 | 0x02; // Options + R1
            let g = parse(m, &r).unwrap();
            assert_eq!(g.buttons as u32, dev::A | dev::DPAD_UP | dev::DPAD_RIGHT | dev::START | dev::RB, "{m:?} {id:#x} {len}");
            assert_eq!((g.lt, g.rt), (200, 40));
            assert_eq!((g.lx, g.ly, g.ry), (32767, 32767, -32767));
        }
    }

    #[test]
    fn pspad179_faces_and_rejects() {
        let mut r = report(0x01, 64, 1, 5);
        for (bit, want) in [(0x10, dev::X), (0x20, dev::A), (0x40, dev::B), (0x80, dev::Y)] {
            r[5] = 8 | bit;
            assert_eq!(parse(Model::DualShock4, &r).unwrap().buttons as u32, want);
        }
        assert!(parse(Model::DualShock4, &[]).is_none());
        assert!(parse(Model::DualShock4, &[0x01, 128, 128]).is_none());
        assert!(parse(Model::DualSense, &[0x05; 64]).is_none());
        assert!(model(0x045E, 0x02EA).is_none() && model(SONY_VID, 0x0268).is_none());
    }

    /// On the user's PC: lists the Sony pads and their state for a moment.
    /// `test -p stilwater --bin stilwater pspad179_probe -- --nocapture`
    #[test]
    fn pspad179_probe() {
        start();
        std::thread::sleep(std::time::Duration::from_millis(800));
        for p in pads().iter() {
            eprintln!("PSPAD179 id {} {:?} {:?}", p.id, p.model, p.state);
        }
        eprintln!("PSPAD179 {} pad(s)", pads().len());
    }
}

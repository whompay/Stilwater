// SPDX-License-Identifier: Apache-2.0
//! Best-effort shared-mode WASAPI sink. Every fallible COM operation disables
//! the sink and leaves the mixer running as a silent sink.
// verify9: rewritten from the s9-audio draft (Option inner, blocking write, status for the log).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Frames handed to the device so far (all channels count as one frame).
pub static FRAMES_WRITTEN: AtomicU64 = AtomicU64::new(0);
/// `Some((rate, channels, bits, float))` once the endpoint is open, or the error text.
pub static STATUS: Mutex<Option<Result<(u32, u16, u16, bool), String>>> = Mutex::new(None);

/// Frames written to the device so far.
pub fn frames_written() -> u64 {
    FRAMES_WRITTEN.load(Ordering::Relaxed)
}

/// Device status: `None` = not opened yet.
pub fn status() -> Option<Result<(u32, u16, u16, bool), String>> {
    STATUS.lock().ok().and_then(|s| s.clone())
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::E_FAIL;
    use windows::Win32::Media::Audio::{
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient,
        IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eConsole, eRender,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};

    pub struct Inner {
        client: IAudioClient,
        render: IAudioRenderClient,
        pub rate: u32,
        pub channels: u16,
        bits: u16,
        block_align: u16,
        float: bool,
        capacity: u32,
    }

    pub fn open() -> windows::core::Result<Inner> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let enumr: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumr.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let ptr = client.GetMixFormat()?;
            if ptr.is_null() {
                return Err(E_FAIL.into());
            }
            let format: WAVEFORMATEX = *ptr;
            // 0xFFFE = WAVE_FORMAT_EXTENSIBLE: the sub format GUID says float or PCM.
            let mut float = format.wFormatTag == 3;
            if format.wFormatTag == 0xFFFE && format.cbSize >= 22 {
                let ext: WAVEFORMATEXTENSIBLE = std::ptr::read_unaligned(ptr as *const WAVEFORMATEXTENSIBLE);
                let sub = ext.SubFormat;
                float = sub.data1 == 3; // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT = 00000003-0000-0010-8000-00aa00389b71
            }
            let r = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                1_000_000, // 100 ms buffer
                0,
                ptr,
                None,
            );
            CoTaskMemFree(Some(ptr as *const _));
            r?;
            if format.nChannels == 0 || format.nSamplesPerSec == 0 || format.nBlockAlign == 0 {
                return Err(E_FAIL.into());
            }
            let capacity = client.GetBufferSize()?;
            let render: IAudioRenderClient = client.GetService()?;
            client.Start()?;
            Ok(Inner {
                client,
                render,
                rate: format.nSamplesPerSec,
                channels: format.nChannels,
                bits: format.wBitsPerSample,
                block_align: format.nBlockAlign,
                float,
                capacity,
            })
        }
    }

    impl Inner {
        pub fn status(&self) -> (u32, u16, u16, bool) {
            (self.rate, self.channels, self.bits, self.float)
        }
        /// Writes interleaved stereo frames at the device rate; waits (bounded) for room.
        pub fn write(&mut self, input: &[i16]) -> bool {
            let total = input.len() / 2;
            let mut done = 0usize;
            let mut waited = 0;
            unsafe {
                while done < total {
                    let Ok(padding) = self.client.GetCurrentPadding() else { return false };
                    let avail = self.capacity.saturating_sub(padding) as usize;
                    if avail == 0 {
                        waited += 1;
                        if waited > 200 {
                            return true; // device stalled: drop the rest of this block
                        }
                        std::thread::sleep(std::time::Duration::from_millis(1));
                        continue;
                    }
                    let n = avail.min(total - done);
                    let Ok(buf) = self.render.GetBuffer(n as u32) else { return false };
                    let ch = usize::from(self.channels);
                    let bpsample = usize::from(self.bits / 8);
                    for f in 0..n {
                        let l = input[(done + f) * 2] as f32 / 32768.0;
                        let r = input[(done + f) * 2 + 1] as f32 / 32768.0;
                        for c in 0..ch {
                            let s = if c == 0 { l } else if c == 1 { r } else { 0.0 };
                            let dst = buf.add(f * usize::from(self.block_align) + c * bpsample);
                            if self.float && self.bits == 32 {
                                (dst as *mut f32).write_unaligned(s);
                            } else if self.bits == 16 {
                                (dst as *mut i16).write_unaligned((s * 32767.0) as i16);
                            } else if self.bits == 32 {
                                (dst as *mut i32).write_unaligned((s as f64 * 2147483647.0) as i32);
                            } else if self.bits == 24 {
                                let v = ((s * 8388607.0) as i32).to_le_bytes();
                                std::ptr::copy_nonoverlapping(v.as_ptr(), dst, 3);
                            }
                        }
                    }
                    if self.render.ReleaseBuffer(n as u32, 0).is_err() {
                        return false;
                    }
                    done += n;
                    FRAMES_WRITTEN.fetch_add(n as u64, Ordering::Relaxed);
                }
            }
            true
        }
        pub fn stop(&mut self) {
            unsafe {
                let _ = self.client.Stop();
            }
        }
    }
}

pub struct WasapiSink {
    #[cfg(windows)]
    inner: Option<imp::Inner>,
    /// Device rate (the mixer mixes at this rate). 48000 for the silent sink.
    pub rate: u32,
}

impl WasapiSink {
    pub fn open(fallback_rate: u32) -> Self {
        #[cfg(windows)]
        {
            match imp::open() {
                Ok(i) => {
                    if let Ok(mut s) = STATUS.lock() {
                        *s = Some(Ok(i.status()));
                    }
                    let rate = i.rate;
                    return Self { inner: Some(i), rate };
                }
                Err(e) => {
                    if let Ok(mut s) = STATUS.lock() {
                        *s = Some(Err(format!("{e}")));
                    }
                }
            }
            Self { inner: None, rate: fallback_rate }
        }
        #[cfg(not(windows))]
        {
            if let Ok(mut s) = STATUS.lock() {
                *s = Some(Err("no audio backend on this platform".into()));
            }
            Self { rate: fallback_rate }
        }
    }

    pub fn enabled(&self) -> bool {
        #[cfg(windows)]
        {
            self.inner.is_some()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Interleaved stereo i16 at `self.rate`. Silent sink: sleeps for the block's duration.
    pub fn write(&mut self, input: &[i16]) {
        #[cfg(windows)]
        if let Some(i) = &mut self.inner {
            if !i.write(input) {
                i.stop();
                self.inner = None;
            }
            return;
        }
        let ms = (input.len() / 2) as u64 * 1000 / u64::from(self.rate.max(1));
        std::thread::sleep(std::time::Duration::from_millis(ms.max(1)));
    }

    pub fn close(&mut self) {
        #[cfg(windows)]
        if let Some(mut i) = self.inner.take() {
            i.stop();
        }
    }
}

impl Drop for WasapiSink {
    fn drop(&mut self) {
        self.close();
    }
}

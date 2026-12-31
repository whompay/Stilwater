// SPDX-License-Identifier: Apache-2.0
//! fix176 BUGREP176 (SR1_ISSUES #149): F11 = one-key bug report. The next frame is written as a picture together with where the
//! player is, what runs (mission, cutscene, car, time of day), the STILWATER_* switches and the last part of stilwater.log to
//! `BugReports/<UTC date>_<time>/` next to the exe, + an empty note.txt for a line of text. Nothing leaves the PC.
//! STILWATER_BUGREP176=0 = F11 does nothing. QA: STILWATER_BUGREP176_QA=<s> = one report after <s> seconds of QA_LIVE.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The report text waiting for its frame.
static WAIT: Mutex<Option<String>> = Mutex::new(None);
/// Bytes of the log's end that are copied (30 s of normal play are ~60-150 KB).
const LOG_TAIL: u64 = 384 * 1024;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BUGREP176").map_or(true, |v| v.trim() != "0"))
}

/// QA only: true once, `STILWATER_BUGREP176_QA` seconds after the first call.
pub fn qa_due() -> bool {
    static AT: std::sync::OnceLock<Option<(std::time::Instant, f32)>> = std::sync::OnceLock::new();
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let Some((t0, s)) = AT.get_or_init(|| std::env::var("STILWATER_BUGREP176_QA").ok().and_then(|v| v.trim().parse().ok()).map(|s| (std::time::Instant::now(), s))) else { return false };
    t0.elapsed().as_secs_f32() >= *s && !DONE.swap(true, std::sync::atomic::Ordering::Relaxed)
}

pub fn request(info: String) {
    *WAIT.lock().unwrap_or_else(|e| e.into_inner()) = Some(info);
    crate::fps70::request_shot();
}
#[allow(dead_code)]
pub fn waiting() -> bool { WAIT.lock().unwrap_or_else(|e| e.into_inner()).is_some() }

/// `(secs since 1970)` -> "2026-12-23_00-05-12" (UTC; civil-from-days).
fn stamp(secs: u64) -> String {
    let (days, s) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// The last `max` bytes of a text file, from the first whole line on.
fn tail(path: &Path, max: u64) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let from = len.saturating_sub(max);
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut b = Vec::new();
    f.take(max).read_to_end(&mut b).ok()?;
    if from > 0 && let Some(i) = b.iter().position(|&c| c == b'\n') { b.drain(..=i); }
    Some(b)
}

fn switches() -> String {
    let mut v: Vec<String> = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.to_string_lossy().into_owned())))
        .filter(|(k, _)| k.starts_with("STILWATER_")).map(|(k, v)| format!("  {k}={v}")).collect();
    v.sort();
    if v.is_empty() { "  (none set, all defaults)".into() } else { v.join("\n") }
}

/// fps70::save_shot hook: true = this frame belonged to a bug report (written on a worker thread).
pub fn take_frame(w: u32, h: u32, rgba: &mut Vec<u8>) -> bool {
    let Some(info) = WAIT.lock().unwrap_or_else(|e| e.into_inner()).take() else { return false };
    let rgba = std::mem::take(rgba);
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    std::thread::spawn(move || match write(&root(), &stamp(secs), &info, w, h, &rgba) {
        Ok(dir) => {
            log::info!("bugrep176: saved {}", dir.display());
            crate::fps70::toast176(&format!("Bug report saved: BugReports/{}", dir.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())));
        }
        Err(e) => { log::error!("bugrep176: {e:#}"); crate::fps70::toast176("Bug report could not be saved"); }
    });
    true
}

fn root() -> PathBuf { std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default() }

fn write(root: &Path, stamp: &str, info: &str, w: u32, h: u32, rgba: &[u8]) -> anyhow::Result<PathBuf> {
    let dir = root.join("BugReports").join(stamp);
    std::fs::create_dir_all(&dir)?;
    sr_render::save_png(&dir.join("screenshot.png"), w, h, rgba)?;
    std::fs::write(dir.join("report.txt"), format!("Stilwater bug report {stamp} UTC\n\n{info}\nSwitches:\n{}\n", switches()))?;
    if !dir.join("note.txt").exists() { std::fs::write(dir.join("note.txt"), "What was wrong (write it here):\n")?; }
    log::logger().flush();
    for p in [root.join("stilwater.log"), PathBuf::from("stilwater.log")] {
        if let Some(b) = tail(&p, LOG_TAIL) { std::fs::write(dir.join("log_end.txt"), b)?; break; }
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bugrep176_stamp() {
        assert_eq!(stamp(0), "1970-01-01_00-00-00");
        assert_eq!(stamp(951_782_400), "2000-02-29_00-00-00");
        assert_eq!(stamp(1_798_066_800), "2026-12-23_23-00-00");
    }

    #[test]
    fn bugrep176_writes_all_files() {
        let root = std::env::temp_dir().join(format!("stilwater_bugrep176_{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("stilwater.log"), "first line\nlast line\n").unwrap();
        let dir = write(&root, "x", "pos 1 2 3", 2, 1, &[255; 8]).unwrap();
        for f in ["screenshot.png", "report.txt", "note.txt", "log_end.txt"] { assert!(dir.join(f).exists(), "{f}"); }
        assert!(std::fs::read_to_string(dir.join("report.txt")).unwrap().contains("pos 1 2 3"));
        assert_eq!(tail(&root.join("stilwater.log"), 14).unwrap(), b"last line\n");
        let _ = std::fs::remove_dir_all(&root);
    }
}

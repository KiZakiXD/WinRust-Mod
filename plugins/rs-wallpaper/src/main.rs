//! rs-wallpaper: video wallpapers behind the desktop icons, one window per display inside the desktop's "WorkerW" (the
//! place Wallpaper Engine uses; rust-explorer's desktop has it too). rust-settings writes what to play; the player follows
//! the file and exits once nothing is chosen.
#![windows_subsystem = "windows"]

use std::{ptr::null, ptr::null_mut, time::SystemTime};
use windows::Win32::{Media::MediaFoundation::*, System::Com::*};
use windows_core::{BSTR, Interface, implement};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute}, Gdi::*},
    System::{LibraryLoader::GetModuleHandleW, Threading::{CreateMutexW, GetCurrentThreadId}},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};
use winrust_common::live_wallpaper::{self, Display, Live, displays, fill_crop};

/// The video's size is known: the crop can be set.
const WM_LOADED: u32 = WM_APP + 1;
const WM_RESUMED: u32 = WM_APP + 2;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[implement(IMFMediaEngineNotify)]
struct Notify(u32);

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, p1: usize, p2: u32) -> windows_core::Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32 {
            unsafe { PostThreadMessageW(self.0, WM_LOADED, 0, 0) };
        } else if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            eprintln!("playback error {p1} {p2:#x}");
        }
        Ok(())
    }
}

/// Broadcasts go to top-level windows only; the surfaces are WorkerW
/// children, so a hidden top-level listener forwards resume (#1071).
unsafe extern "system" fn listener_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if winrust_common::power::power_event(msg, wp).is_some_and(|e| e.is_resume()) {
        unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_RESUMED, 0, 0) };
        return 1;
    }
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

/// The window behind the desktop icons, asking the desktop to make it first.
fn host() -> Option<HWND> {
    unsafe {
        let (progman, worker) = (wide("Progman"), wide("WorkerW"));
        let p = FindWindowW(progman.as_ptr(), null());
        if p.is_null() {
            return None;
        }
        SendMessageTimeoutW(p, 0x052C, 0xD, 1, SMTO_ABORTIFHUNG, 1000, null_mut());
        // rust-explorer's desktop and Windows 11 24H2: a child of Progman
        // shortcut: only tried on rust-explorer's desktop; Explorer's layered Progman may need a layered window here
        let child = FindWindowExW(p, null_mut(), worker.as_ptr(), null());
        if !child.is_null() {
            return Some(child);
        }
        // older Explorer: the top-level WorkerW after the one that holds the icons
        unsafe extern "system" fn find(w: HWND, out: LPARAM) -> i32 {
            unsafe {
                let view = wide("SHELLDLL_DefView");
                if FindWindowExW(w, null_mut(), view.as_ptr(), null()).is_null() {
                    return 1;
                }
                *(out as *mut HWND) = FindWindowExW(null_mut(), w, wide("WorkerW").as_ptr(), null());
                0
            }
        }
        let mut found: HWND = null_mut();
        EnumWindows(Some(find), &mut found as *mut _ as LPARAM);
        Some(found).filter(|h| !h.is_null())
    }
}

/// What hides the desktop: the screen of every maximized window (it stops above a bar, yet the wallpaper is all but gone)
/// and the rectangle of every other shown window. The shell's own windows do not count: the desktop
/// (Progman, also rust-explorer's), WorkerW, the tray, the bar and the island sit over the wallpaper by design.
fn covering_rects() -> Vec<(i32, i32, i32, i32)> {
    fn shown(w: HWND) -> bool {
        let mut cloaked = 0u32;
        unsafe {
            DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, &mut cloaked as *mut _ as _, 4);
            IsWindowVisible(w) != 0 && IsIconic(w) == 0 && cloaked == 0
        }
    }
    unsafe extern "system" fn one(w: HWND, out: LPARAM) -> i32 {
        unsafe {
            if !shown(w) {
                return 1;
            }
            let mut name = [0u16; 64];
            let n = GetClassNameW(w, name.as_mut_ptr(), 64).max(0) as usize;
            let class = String::from_utf16_lossy(&name[..n]);
            if ["Progman", "WorkerW", "Shell_TrayWnd", "topbar", "topbar_island"].contains(&class.as_str()) {
                return 1;
            }
            if IsZoomed(w) != 0 {
                let mut mi: MONITORINFO = std::mem::zeroed();
                mi.cbSize = size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
                    let r = mi.rcMonitor;
                    (*(out as *mut Vec<(i32, i32, i32, i32)>)).push((r.left, r.top, r.right, r.bottom));
                }
            } else {
                let mut r: RECT = std::mem::zeroed();
                if GetWindowRect(w, &mut r) != 0 && r.right - r.left >= 8 && r.bottom - r.top >= 8 {
                    (*(out as *mut Vec<(i32, i32, i32, i32)>)).push((r.left, r.top, r.right, r.bottom));
                }
            }
            1
        }
    }
    let mut v: Vec<(i32, i32, i32, i32)> = vec![];
    unsafe { EnumWindows(Some(one), &mut v as *mut _ as LPARAM) };
    v
}

/// A foreign live wallpaper (Wallpaper Engine, Lively) is rendering in the
/// same WorkerW: a visible child that is not one of ours. The desktop's own
/// icon view never lives in this WorkerW (host() picks the one behind it),
/// so any foreign visible child is a wallpaper, not shell furniture.
fn foreign_wallpaper(host: HWND) -> bool {
    unsafe {
        let mut child = GetWindow(host, GW_CHILD);
        while !child.is_null() {
            if IsWindowVisible(child) != 0 {
                let mut pid = 0;
                GetWindowThreadProcessId(child, &mut pid);
                if pid != std::process::id() {
                    return true;
                }
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
        false
    }
}

/// How much of display `d` the rectangles hide, percent, by sampling a 24x14 grid of cell
/// centres: overlaps count once, which a plain area sum would not. Pure, so it has tests.
fn coverage_pct(rects: &[(i32, i32, i32, i32)], d: (i32, i32, i32, i32)) -> u32 {
    let (cols, rows) = (24i64, 14i64);
    let (w, h) = ((d.2 - d.0) as i64, (d.3 - d.1) as i64);
    if w <= 0 || h <= 0 {
        return 0;
    }
    let mut hit = 0i64;
    for cy in 0..rows {
        for cx in 0..cols {
            let x = d.0 as i64 + (2 * cx + 1) * w / (2 * cols);
            let y = d.1 as i64 + (2 * cy + 1) * h / (2 * rows);
            if rects.iter().any(|r| x >= r.0 as i64 && x < r.2 as i64 && y >= r.1 as i64 && y < r.3 as i64) {
                hit += 1;
            }
        }
    }
    (hit * 100 / (cols * rows)) as u32
}

struct Surface {
    hwnd: HWND,
    display: Display,
    video: String,
    engine: IMFMediaEngine,
}

impl Surface {
    fn new(host: HWND, display: Display, video: String) -> windows_core::Result<Surface> {
        let (l, t, r, b) = display.rect;
        unsafe {
            let mut at = POINT { x: l, y: t };
            ScreenToClient(host, &mut at);
            let class = wide("WinRustWallpaper");
            let hwnd = CreateWindowExW(0, class.as_ptr(), null(), WS_CHILD | WS_VISIBLE, at.x, at.y, r - l, b - t, host, null_mut(), GetModuleHandleW(null()), null());
            if hwnd.is_null() {
                return Err(windows_core::Error::from_thread());
            }
            let made = (|| {
                let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
                let mut attrs = None;
                MFCreateAttributes(&mut attrs, 2)?;
                let attrs: IMFAttributes = attrs.ok_or_else(windows_core::Error::empty)?;
                let notify: IMFMediaEngineNotify = Notify(GetCurrentThreadId()).into();
                attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
                attrs.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, hwnd as usize as u64)?;
                let engine = factory.CreateInstance(0, &attrs)?;
                engine.SetLoop(true)?;
                engine.SetAutoPlay(true)?;
                engine.SetSource(&BSTR::from(video.as_str()))?;
                Ok::<_, windows_core::Error>(engine)
            })();
            match made {
                Ok(engine) => Ok(Surface { hwnd, display, video, engine }),
                Err(e) => {
                    DestroyWindow(hwnd);
                    Err(e)
                }
            }
        }
    }

    /// `sound`: the same video on two displays must be heard once.
    /// `cap_speed`: the speed is capped at 100% (on battery with Live::battery >= 1, or Hemat): 200% is 2x decode.
    fn apply(&self, live: &Live, sound: bool, cap_speed: bool) {
        let e = &self.engine;
        let speed = if cap_speed { live.speed.min(100) } else { live.speed };
        let rate = speed as f64 / 100.0;
        unsafe {
            let _ = e.SetMuted(!sound || live.volume == 0);
            let _ = e.SetVolume(live.volume as f64 / 100.0);
            let _ = e.SetDefaultPlaybackRate(rate);
            let _ = e.SetPlaybackRate(rate);
            let (mut vw, mut vh) = (0u32, 0u32);
            if e.GetNativeVideoSize(Some(&mut vw), Some(&mut vh)).is_err() || vw == 0 || vh == 0 {
                return; // not loaded yet: WM_LOADED brings us back
            }
            let (l, t, r, b) = self.display.rect;
            let (x, y, w, h) = if live.fit { (0, 0, vw as i32, vh as i32) } else { fill_crop(vw as i32, vh as i32, r - l, b - t) };
            let src = MFVideoNormalizedRect { left: x as f32 / vw as f32, top: y as f32 / vh as f32, right: (x + w) as f32 / vw as f32, bottom: (y + h) as f32 / vh as f32 };
            let dst = windows::Win32::Foundation::RECT { left: 0, top: 0, right: r - l, bottom: b - t };
            if let Ok(ex) = e.cast::<IMFMediaEngineEx>() {
                let _ = ex.UpdateVideoStream(Some(&src), Some(&dst), Some(&MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 }));
            }
        }
    }

    /// Asks the engine, not a flag of ours: autoplay starts a video that was paused before it had loaded.
    fn pause(&self, on: bool) {
        unsafe {
            if self.engine.IsPaused().as_bool() != on {
                let _ = if on { self.engine.Pause() } else { self.engine.Play() };
            }
        }
    }

    fn native_height(&self) -> Option<u32> {
        let (mut vw, mut vh) = (0u32, 0u32);
        unsafe { self.engine.GetNativeVideoSize(Some(&mut vw), Some(&mut vh)).ok().map(|_| vh).filter(|&h| h > 0) }
    }

    /// Native frame rate from the stream attributes, if the engine reports it.
    /// None (not loaded, or the attribute is absent) never pauses anything:
    /// a cap that cannot be read must not freeze a wallpaper it cannot judge.
    fn native_fps(&self) -> Option<u32> {
        unsafe {
            let ex = self.engine.cast::<IMFMediaEngineEx>().ok()?;
            for i in 0..ex.GetNumberOfStreams().ok()? {
                let Ok(kind) = ex.GetStreamAttribute(i, &MF_MT_MAJOR_TYPE) else { continue };
                // only the video stream carries a frame rate worth capping; the
                // attribute comes back as a GUID blob, anything else is not it
                let is_video = kind.vt() == windows::Win32::System::Variant::VT_CLSID && !kind.Anonymous.Anonymous.Anonymous.puuid.is_null() && *kind.Anonymous.Anonymous.Anonymous.puuid == MFMediaType_Video;
                if !is_video {
                    continue;
                }
                let packed = u64::try_from(&ex.GetStreamAttribute(i, &MF_MT_FRAME_RATE).ok()?).ok()?;
                let (num, den) = ((packed >> 32) as u32, packed as u32);
                return (den > 0).then(|| (num + den / 2) / den).filter(|&f| f > 0);
            }
            None
        }
    }

    fn show(&self, on: bool) {
        unsafe {
            if (IsWindowVisible(self.hwnd) != 0) != on {
                ShowWindow(self.hwnd, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
    }

    fn is_paused(&self) -> bool {
        unsafe { self.engine.IsPaused().as_bool() }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = self.engine.Shutdown();
            DestroyWindow(self.hwnd); // fails harmlessly when the desktop took it along
        }
    }
}

fn modified() -> Option<SystemTime> {
    std::fs::metadata(live_wallpaper::file()?).and_then(|m| m.modified()).ok()
}

/// Makes the windows match the settings and the displays. true = something was made or removed.
fn sync(surfaces: &mut Vec<Surface>, live: &Live, slot: &mut Option<HWND>) -> bool {
    let want: Vec<(Display, String)> = displays().into_iter().filter_map(|d| live.video_for(&d.key).map(|v| (d.clone(), v.to_string()))).collect();
    let before = surfaces.len();
    surfaces.retain(|s| unsafe { IsWindow(s.hwnd) != 0 } && want.iter().any(|(d, v)| *d == s.display && *v == s.video));
    let mut changed = surfaces.len() != before;
    let missing: Vec<_> = want.into_iter().filter(|(d, _)| !surfaces.iter().any(|s| s.display == *d)).collect();
    if missing.is_empty() {
        return changed;
    }
    let Some(found) = host() else { return changed };
    *slot = Some(found);
    for (d, v) in missing {
        match Surface::new(found, d, v) {
            Ok(s) => {
                surfaces.push(s);
                changed = true;
            }
            Err(e) => eprintln!("player: {e}"),
        }
    }
    changed
}

fn apply_all(surfaces: &[Surface], live: &Live, cap_speed: bool) {
    for (i, s) in surfaces.iter().enumerate() {
        s.apply(live, !surfaces[..i].iter().any(|o| o.video == s.video), cap_speed);
    }
}

fn main() -> windows_core::Result<()> {
    unsafe {
        let name = wide(r"Local\WinRustWallpaper");
        CreateMutexW(null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(()); // the running one follows the settings file
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let class = wide("WinRustWallpaper");
        let wc = WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), hInstance: GetModuleHandleW(null()), lpszClassName: class.as_ptr(), hbrBackground: GetStockObject(BLACK_BRUSH) as _, ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let listener_class = wide("WinRustWallpaperListener");
        let lwc = WNDCLASSW { lpfnWndProc: Some(listener_proc), hInstance: GetModuleHandleW(null()), lpszClassName: listener_class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&lwc);
        let _listener = CreateWindowExW(0, listener_class.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), GetModuleHandleW(null()), null());

        let mut surfaces = vec![];
        let mut host: Option<HWND> = None;
        let (mut live, mut stamp) = (Live::load(), modified());
        let mut timer = SetTimer(null_mut(), 0, 1000, None);
        let mut last_sync: Option<std::time::Instant> = None;
        let mut was_ac: Option<bool> = None;
        let mut m: MSG = std::mem::zeroed();
        // one pass before the first tick
        PostThreadMessageW(GetCurrentThreadId(), WM_TIMER, 0, 0);
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            match m.message {
                WM_TIMER if m.hwnd.is_null() => {
                    let now = modified();
                    let edited = now != stamp;
                    if edited {
                        (live, stamp) = (Live::load(), now);
                    }
                    if !live.active() {
                        break;
                    }
                    let power = winrust_common::power::power_state();
                    let on_dc = power.is_some_and(|p| !p.ac);
                    // Hemat raises the floor, never lowers what the user set explicitly:
                    // saver pauses, speed caps at 100, a video taller than 1080 or faster
                    // than 30 fps pauses on battery. Manual Seimbang/Estetik is the way out.
                    let hemat = winrust_common::power::hemat();
                    let battery = if hemat { live.battery.max(1) } else { live.battery };
                    let max_height = if hemat && live.max_height_dc == 0 { 1080 } else { live.max_height_dc };
                    let max_fps = if hemat && live.max_fps_dc == 0 { 30 } else { live.max_fps_dc };
                    let cap_speed = hemat || (on_dc && battery >= 1);
                    let ac_changed = was_ac.replace(!on_dc) != Some(!on_dc);
                    // displays and dead surfaces change rarely: enumerating them every tick was
                    // most of the tick's work. A plugged-in display gets its wallpaper within 4 s.
                    if edited || last_sync.is_none_or(|t: std::time::Instant| t.elapsed() >= std::time::Duration::from_secs(4)) {
                        last_sync = Some(std::time::Instant::now());
                        if sync(&mut surfaces, &live, &mut host) || edited || ac_changed {
                            apply_all(&surfaces, &live, cap_speed);
                        }
                    } else if ac_changed {
                        apply_all(&surfaces, &live, cap_speed); // the speed cap follows the charger
                    }
                    // cheap checks first; the window enumeration only runs if the answer is not
                    // already "pause". Lock pauses unconditionally: nobody sees the desktop.
                    let locked = winrust_common::power::session_locked();
                    let saver = battery >= 1 && power.is_some_and(|p| p.saver);
                    let dc = battery >= 2 && on_dc;
                    let game = winrust_common::eco::game_on();
                    // #1232: another engine in the same WorkerW wins; we pause and
                    // hide instead of fighting it for the desktop
                    let foreign = host.filter(|h| IsWindow(*h) != 0).is_some_and(foreign_wallpaper);
                    let rects = if locked || saver || dc || foreign || (live.pause && game) { vec![] } else { covering_rects() };
                    for s in &surfaces {
                        let oversize = on_dc && ((max_height > 0 && s.native_height().is_some_and(|h| h > max_height)) || (max_fps > 0 && s.native_fps().is_some_and(|f| f > max_fps)));
                        let hidden = live.pause && (game || coverage_pct(&rects, s.display.rect) >= 90);
                        s.pause(locked || saver || dc || foreign || oversize || hidden);
                        s.show(!foreign);
                    }
                    // 1 look a second while it plays, one per 2 s while everything is paused:
                    // a covered desktop must not keep the package awake for a frozen frame
                    let ms = if !surfaces.is_empty() && surfaces.iter().all(|s| s.is_paused()) { 2000 } else { 1000 };
                    KillTimer(null_mut(), timer);
                    timer = SetTimer(null_mut(), 0, ms, None);
                }
                WM_RESUMED if m.hwnd.is_null() => {
                    // Woke up (#1071): force the full sync on the next tick
                    // instead of waiting out the 4 s cadence. The tick's lock
                    // check still pauses under the lock screen.
                    last_sync = None;
                    was_ac = None;
                    for s in &surfaces {
                        InvalidateRect(s.hwnd, null(), 0);
                    }
                    PostThreadMessageW(GetCurrentThreadId(), WM_TIMER, 0, 0);
                }
                WM_LOADED if m.hwnd.is_null() => {
                    let on_dc = winrust_common::power::power_state().is_some_and(|p| !p.ac);
                    apply_all(&surfaces, &live, winrust_common::power::hemat() || (on_dc && live.battery >= 1));
                }
                _ => {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }
        drop(surfaces);
        MFShutdown()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn ninety_percent_covered_pauses() {
        let screen = (0, 0, 1920, 1080);
        assert_eq!(super::coverage_pct(&[(0, 0, 1920, 1080)], screen), 100);
        assert_eq!(super::coverage_pct(&[(1920, 0, 3840, 1080)], screen), 0);
        // two tiles side by side, together 95% of the height: over the line
        assert!(super::coverage_pct(&[(0, 0, 960, 1026), (960, 0, 1920, 1026)], screen) >= 90);
        // one half-screen window: the wallpaper is half seen, keep playing
        assert!(super::coverage_pct(&[(0, 0, 960, 1080)], screen) < 90);
        // overlapping windows count once
        assert_eq!(super::coverage_pct(&[(0, 0, 960, 1080), (0, 0, 960, 1080)], screen), super::coverage_pct(&[(0, 0, 960, 1080)], screen));
    }
}

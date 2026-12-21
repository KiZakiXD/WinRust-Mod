//! Video wallpapers: what rs-wallpaper.exe plays and how, written by rust-settings (%APPDATA%\WinRust\wallpaper.txt).
use std::path::PathBuf;

#[derive(Clone, PartialEq, Debug)]
pub struct Live {
    pub volume: u32, // 0..=100
    pub speed: u32,  // percent
    pub fit: bool,   // the whole picture with bars, else it fills the screen and is cropped
    pub pause: bool, // stop while a fullscreen window or a game covers the screen
    pub battery: u32, // 0: ignore power; 1: pause on Battery Saver, speed capped at 100% on battery; 2: pause on battery
    pub max_height_dc: u32, // on battery, a video taller than this (native px) pauses instead of decoding; 0: no cap
    pub max_fps_dc: u32, // on battery, a video faster than this (native fps, when the engine reports it) pauses; 0: no cap
    /// The video of every display without its own one ("" = none).
    pub video: String,
    /// (monitor key, video) of the displays with their own.
    pub per: Vec<(String, String)>,
}

impl Default for Live {
    fn default() -> Self {
        Live { volume: 0, speed: 100, fit: false, pause: true, battery: 1, max_height_dc: 0, max_fps_dc: 0, video: String::new(), per: vec![] }
    }
}

impl Live {
    pub fn parse(s: &str) -> Live {
        let mut l = Live::default();
        for (k, v) in s.lines().filter_map(|line| line.split_once('=')) {
            match k {
                "volume" => l.volume = v.parse().map_or(l.volume, |n: u32| n.min(100)),
                "speed" => l.speed = v.parse().map_or(l.speed, |n: u32| n.clamp(25, 200)),
                "fit" => l.fit = v == "1",
                "pause" => l.pause = v == "1",
                "battery" => l.battery = v.parse().map_or(l.battery, |n: u32| n.min(2)),
                "max_height_dc" => l.max_height_dc = v.parse().unwrap_or(l.max_height_dc),
                "max_fps_dc" => l.max_fps_dc = v.parse().map_or(l.max_fps_dc, |n: u32| n.min(240)),
                "video" => l.video = v.into(),
                // a device path holds no tab
                "monitor" => l.per.extend(v.split_once('\t').map(|(m, p)| (m.into(), p.into()))),
                _ => {}
            }
        }
        l
    }

    pub fn text(&self) -> String {
        let per: String = self.per.iter().map(|(m, v)| format!("monitor={m}\t{v}\n")).collect();
        format!("volume={}\nspeed={}\nfit={}\npause={}\nbattery={}\nmax_height_dc={}\nmax_fps_dc={}\nvideo={}\n{per}", self.volume, self.speed, self.fit as u8, self.pause as u8, self.battery, self.max_height_dc, self.max_fps_dc, self.video)
    }

    /// The video for the display `monitor`, if it has one.
    pub fn video_for(&self, monitor: &str) -> Option<&str> {
        let own = self.per.iter().find(|(m, _)| m.eq_ignore_ascii_case(monitor)).map(|(_, v)| v);
        Some(own.unwrap_or(&self.video).as_str()).filter(|v| !v.is_empty())
    }

    /// `monitor`: None = every display (their own choices go).
    pub fn set_video(&mut self, monitor: Option<&str>, video: &str) {
        match monitor {
            None => {
                self.video = video.into();
                self.per.clear();
            }
            Some(m) => {
                self.per.retain(|(k, _)| !k.eq_ignore_ascii_case(m));
                self.per.push((m.into(), video.into()));
            }
        }
    }

    pub fn active(&self) -> bool {
        !self.video.is_empty() || self.per.iter().any(|(_, v)| !v.is_empty())
    }

    pub fn load() -> Live {
        file().and_then(|f| std::fs::read_to_string(f).ok()).map(|s| Live::parse(&s)).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let f = file().ok_or(std::io::ErrorKind::NotFound)?;
        std::fs::create_dir_all(f.parent().unwrap_or(&f))?;
        // the player reads it every second or two: never a half-written one
        let tmp = f.with_extension("tmp");
        std::fs::write(&tmp, self.text())?;
        std::fs::rename(tmp, f)
    }
}

pub fn file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"WinRust\wallpaper.txt"))
}

/// A picture was chosen as the wallpaper: it must not stay hidden behind a video.
pub fn off() {
    let mut l = Live::load();
    if l.active() {
        l.set_video(None, "");
        let _ = l.save();
    }
}

/// The part of an `iw`x`ih` picture that fills `w`x`h` without stretching: centred (x, y, width, height).
pub fn fill_crop(iw: i32, ih: i32, w: i32, h: i32) -> (i32, i32, i32, i32) {
    let (iw64, ih64, w64, h64) = (iw as i64, ih as i64, w.max(1) as i64, h.max(1) as i64);
    let cw = (ih64 * w64 / h64).min(iw64) as i32;
    let ch = (iw64 * h64 / w64).min(ih64) as i32;
    ((iw - cw) / 2, (ih - ch) / 2, cw, ch)
}

/// A monitor: its stable key (`bar_displays::monitor_key`) and where it is.
#[derive(Clone, PartialEq, Debug)]
pub struct Display {
    pub key: String,
    pub rect: (i32, i32, i32, i32), // screen pixels: left, top, right, bottom
}

pub fn displays() -> Vec<Display> {
    use windows_sys::Win32::{Foundation::{LPARAM, RECT}, Graphics::Gdi::*};
    use std::ptr::{null, null_mut};
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
        unsafe {
            let mut mi: MONITORINFOEXW = std::mem::zeroed();
            mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(m, &mut mi.monitorInfo) != 0 {
                let r = mi.monitorInfo.rcMonitor;
                let key = crate::bar_displays::monitor_key(&mi.szDevice).unwrap_or_default();
                (*(out as *mut Vec<Display>)).push(Display { key, rect: (r.left, r.top, r.right, r.bottom) });
            }
            1
        }
    }
    let mut v: Vec<Display> = vec![];
    unsafe { EnumDisplayMonitors(null_mut(), null(), Some(add), &mut v as *mut _ as LPARAM) };
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_the_file() {
        let mut l = Live { volume: 50, fit: true, battery: 2, max_height_dc: 720, max_fps_dc: 24, ..Live::default() };
        l.set_video(None, r"C:\a = b.mp4");
        l.set_video(Some(r"\\?\DISPLAY#A"), r"C:\c.mp4");
        assert_eq!(Live::parse(&l.text()), l);
        assert_eq!(l.video_for(r"\\?\display#a"), Some(r"C:\c.mp4"));
        assert_eq!(l.video_for("other"), Some(r"C:\a = b.mp4"));
        l.set_video(None, "");
        assert!(!l.active() && l.video_for(r"\\?\DISPLAY#A").is_none());
        assert_eq!(Live::parse("volume=900\nspeed=x\n"), Live { volume: 100, ..Live::default() });
        assert_eq!(Live::parse("video=C:\\a.mp4\n").battery, 1, "an old config gets the saver guard");
        assert_eq!(Live::parse("battery=9\nmax_height_dc=x\n"), Live { battery: 2, ..Live::default() });
        assert_eq!(Live::parse("max_fps_dc=999\n").max_fps_dc, 240);
        assert_eq!(Live::parse("video=C:\\a.mp4\n").max_fps_dc, 0, "an old config has no fps cap");
    }

    #[test]
    fn crop_keeps_the_middle() {
        assert_eq!(fill_crop(400, 100, 16, 9), (111, 0, 177, 100)); // wider than the box: the sides go
        assert_eq!(fill_crop(100, 400, 100, 100), (0, 150, 100, 100)); // taller: top and bottom go
    }
}

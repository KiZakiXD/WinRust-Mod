//! Shut down, restart, sleep, sign out. Used by the topbar (sleep) and the desktop's Alt+F4 box (rust-explorer).
use std::{
    io,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    Security::{AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES},
    System::{Power::{GetSystemPowerStatus, SetSuspendState, SYSTEM_POWER_STATUS}, Threading::{GetCurrentProcess, OpenProcessToken}},
};

const NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    ShutDown,
    Restart,
    Sleep,
    SignOut,
}

impl Action {
    /// What `shutdown.exe` is given; None: not its job (sleep).
    pub fn shutdown_args(self) -> Option<&'static [&'static str]> {
        self.shutdown_args_for(self == Action::ShutDown && fast_startup())
    }

    fn shutdown_args_for(self, hybrid: bool) -> Option<&'static [&'static str]> {
        match self {
            Action::ShutDown if hybrid => Some(&["/s", "/hybrid", "/t", "0"]),
            Action::ShutDown => Some(&["/s", "/t", "0"]),
            Action::Restart => Some(&["/r", "/t", "0"]),
            Action::SignOut => Some(&["/l"]),
            Action::Sleep => None,
        }
    }

    /// Does it. Sleep returns only after wake-up: call from a thread that may block.
    pub fn run(self) -> io::Result<()> {
        match self.shutdown_args() {
            Some(args) => Command::new("shutdown.exe").args(args).creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(drop),
            None => {
                sleep_now();
                Ok(())
            }
        }
    }
}

/// Hibernation is switched on (`powercfg /h on`) and the PC can do it. Windows' own menus leave Hibernate out otherwise:
/// `shutdown /h` then fails without a word, and the menu item looked dead (#458).
pub fn can_hibernate() -> bool {
    use windows_sys::Win32::System::Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES};
    let mut c: SYSTEM_POWER_CAPABILITIES = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetPwrCapabilities(&mut c) };
    ok && c.SystemS4 && c.HiberFilePresent
}

/// Fast Startup (hybrid shut down) is on in Windows: `HiberbootEnabled` is 1 and hibernation is available.
/// Windows' own Shut down keeps the kernel session then, and so does ours (#1038).
pub fn fast_startup() -> bool {
    can_hibernate() && crate::reg::get_dword(r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Power", "HiberbootEnabled") == Some(1)
}

/// Sleep (S3 / modern standby), never hibernate. SetSuspendState needs the shutdown privilege switched on in our token.
/// Not `rundll32 powrprof.dll,SetSuspendState`: rundll32 passes garbage arguments and the PC hibernates instead.
/// On a Modern Standby (S0 low power idle) PC SetSuspendState() itself hibernates when hibernation is on (Windows 8+
/// behaviour), so there the display is turned off instead: the system then enters Modern Standby, as Windows' Sleep does.
pub fn sleep_now() {
    use windows_sys::Win32::{
        System::Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES},
        UI::WindowsAndMessaging::{HWND_BROADCAST, PostMessageW, SC_MONITORPOWER, WM_SYSCOMMAND},
    };
    let mut caps: SYSTEM_POWER_CAPABILITIES = unsafe { std::mem::zeroed() };
    if unsafe { GetPwrCapabilities(&mut caps) } && caps.AoAc {
        unsafe { PostMessageW(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER as usize, 2) };
        return;
    }
    unsafe {
        let mut tok = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut tok) != 0 {
            let mut tp: TOKEN_PRIVILEGES = std::mem::zeroed();
            tp.PrivilegeCount = 1;
            tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
            let name: Vec<u16> = "SeShutdownPrivilege".encode_utf16().chain([0]).collect();
            if LookupPrivilegeValueW(null(), name.as_ptr(), &mut tp.Privileges[0].Luid) != 0 {
                AdjustTokenPrivileges(tok, 0, &tp, 0, null_mut(), null_mut());
            }
            CloseHandle(tok);
        }
        SetSuspendState(false, false, false);
    }
}


/// WinRust-Mod power profile: one mode the user picks, one effective profile
/// every program reads. Auto adapts to any Windows laptop or PC: plugged in
/// (or no battery at all) is full looks, on battery is balanced, Battery
/// Saver or a low battery is Hemat. A manual mode locks it whatever the
/// charger does. The preset only gates at read points; user config files
/// are never rewritten by it, so switching back restores everything.
// Declaration order is the packed cache encoding below: do not reorder.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProfileMode { Auto, Hemat, Seimbang, Estetik }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Profile { Hemat, Seimbang, Estetik }

impl ProfileMode {
    pub fn name(self) -> &'static str {
        match self { ProfileMode::Auto => "auto", ProfileMode::Hemat => "hemat", ProfileMode::Seimbang => "seimbang", ProfileMode::Estetik => "estetik" }
    }
    pub fn next(self) -> ProfileMode {
        match self { ProfileMode::Auto => ProfileMode::Hemat, ProfileMode::Hemat => ProfileMode::Seimbang, ProfileMode::Seimbang => ProfileMode::Estetik, ProfileMode::Estetik => ProfileMode::Auto }
    }
}

/// `mode=hemat` lines; anything unknown is ignored, a missing mode is Auto.
pub fn parse_profile(text: &str) -> ProfileMode {
    for l in text.lines() {
        if let Some((k, v)) = l.split_once('=') {
            if k.trim() == "mode" {
                return match v.trim() {
                    "hemat" => ProfileMode::Hemat,
                    "seimbang" => ProfileMode::Seimbang,
                    "estetik" => ProfileMode::Estetik,
                    _ => ProfileMode::Auto,
                };
            }
        }
    }
    ProfileMode::Auto
}

pub fn effective(mode: ProfileMode, p: Option<PowerState>) -> Profile {
    match mode {
        ProfileMode::Hemat => Profile::Hemat,
        ProfileMode::Seimbang => Profile::Seimbang,
        ProfileMode::Estetik => Profile::Estetik,
        ProfileMode::Auto => match p {
            Some(p) if p.saver || (!p.ac && p.percent.is_some_and(|n| n <= 25)) => Profile::Hemat,
            Some(p) if p.ac => Profile::Estetik,
            _ => Profile::Seimbang, // on battery, or the state could not be read
        },
    }
}

// Cached like style's flags: the file and the power state are read again at
// most once a second, so paint paths may ask freely. Packed: mode in the
// low bits, effective above them, u8::MAX = not read yet.
static PROFILE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(u8::MAX);
static PROFILE_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn profile_packed() -> (ProfileMode, Profile) {
    use std::sync::atomic::Ordering::Relaxed;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    if PROFILE.load(Relaxed) == u8::MAX || now.saturating_sub(PROFILE_AT.load(Relaxed)) > 1000 {
        let mode = crate::style::read_file("power-profile.txt").map_or(ProfileMode::Auto, |t| parse_profile(&t));
        let eff = effective(mode, power_state());
        PROFILE.store(mode as u8 | (eff as u8) << 2, Relaxed);
        PROFILE_AT.store(now.max(1), Relaxed);
    }
    let v = PROFILE.load(Relaxed);
    let mode = [ProfileMode::Auto, ProfileMode::Hemat, ProfileMode::Seimbang, ProfileMode::Estetik][(v & 3) as usize];
    let eff = [Profile::Hemat, Profile::Seimbang, Profile::Estetik][((v >> 2) & 3) as usize % 3];
    (mode, eff)
}

/// How often the glass may look behind itself again, seconds (0 = only on a
/// window change). Hemat never looks (the surface is solid anyway), Seimbang
/// stretches any shorter setting to five seconds, Estetik keeps the setting.
/// A setting of 0 stays 0 in every profile.
pub fn look_secs(profile: Profile, setting: u8) -> u32 {
    match profile {
        Profile::Hemat => 0,
        Profile::Seimbang if setting > 0 => (setting as u32).max(5),
        _ => setting as u32,
    }
}

/// Seconds between built-in widget reads (0 = off, Hemat). Seimbang reads a
/// fifth as often; the values are then averages over that span.
pub fn widget_period(profile: Profile) -> u32 {
    match profile { Profile::Hemat => 0, Profile::Seimbang => 5, Profile::Estetik => 1 }
}

/// Milliseconds between pointer checks at the screen edge while the dock can hide.
pub fn edge_ms(profile: Profile) -> u32 {
    match profile { Profile::Hemat => 100, Profile::Seimbang => 50, Profile::Estetik => 20 }
}

/// Milliseconds between fullscreen/dock-cover checks; None = the 1 s tick and
/// window events are enough (Hemat).
pub fn fs_ms(profile: Profile) -> Option<u32> {
    match profile { Profile::Hemat => None, Profile::Seimbang => Some(500), Profile::Estetik => Some(250) }
}

/// Seconds between notification-count reads for the dock bell.
pub fn bell_period(profile: Profile) -> u32 {
    match profile { Profile::Hemat => 30, Profile::Seimbang => 10, Profile::Estetik => 5 }
}

pub fn profile_mode() -> ProfileMode { profile_packed().0 }
pub fn profile() -> Profile { profile_packed().1 }
pub fn hemat() -> bool { profile() == Profile::Hemat }

pub fn set_profile_mode(mode: ProfileMode) -> io::Result<()> {
    crate::style::write_file("power-profile.txt", &format!("mode={}\n", mode.name()))?;
    PROFILE.store(u8::MAX, std::sync::atomic::Ordering::Relaxed); // read again at once
    Ok(())
}

/// WM_POWERBROADCAST wParam values we act on. Raw numbers: the PBT_*
/// constants live behind a windows-sys feature not every program enables.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PowerEvent { Suspend, ResumeAutomatic, ResumeUser, Other }

pub fn power_event(msg: u32, wp: usize) -> Option<PowerEvent> {
    const WM_POWERBROADCAST: u32 = 0x0218;
    if msg != WM_POWERBROADCAST { return None; }
    Some(match wp {
        0x0004 => PowerEvent::Suspend,         // PBT_APMSUSPEND
        0x0012 => PowerEvent::ResumeAutomatic, // PBT_APMRESUMEAUTOMATIC
        0x0007 => PowerEvent::ResumeUser,      // PBT_APMRESUMESUSPEND
        _ => PowerEvent::Other,
    })
}

impl PowerEvent {
    pub fn is_resume(self) -> bool {
        matches!(self, PowerEvent::ResumeAutomatic | PowerEvent::ResumeUser)
    }
}

/// ResumeAutomatic and ResumeUser arrive back to back for one wake-up;
/// recovering twice only flickers. true = recover now.
pub fn resume_due(last_ms: u64, now_ms: u64) -> bool {
    last_ms == 0 || now_ms.saturating_sub(last_ms) >= 2_000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_action_asks_for_the_right_thing() {
        assert_eq!(Action::ShutDown.shutdown_args_for(false), Some(&["/s", "/t", "0"][..]));
        assert_eq!(Action::ShutDown.shutdown_args_for(true), Some(&["/s", "/hybrid", "/t", "0"][..]));
        assert_eq!(Action::Restart.shutdown_args_for(true), Some(&["/r", "/t", "0"][..]));
        assert_eq!(Action::Restart.shutdown_args_for(false), Some(&["/r", "/t", "0"][..]));
        assert_eq!(Action::SignOut.shutdown_args_for(false), Some(&["/l"][..]));
        assert_eq!(Action::Sleep.shutdown_args_for(false), None);
    }

    #[test]
    fn profile_follows_the_charger() {
        let ac = Some(PowerState { ac: true, saver: false, percent: Some(80) });
        let pc = Some(PowerState { ac: true, saver: false, percent: None }); // a desktop: no battery
        let dc = Some(PowerState { ac: false, saver: false, percent: Some(80) });
        let low = Some(PowerState { ac: false, saver: false, percent: Some(25) });
        let saver = Some(PowerState { ac: false, saver: true, percent: Some(80) });
        assert_eq!(effective(ProfileMode::Auto, ac), Profile::Estetik);
        assert_eq!(effective(ProfileMode::Auto, pc), Profile::Estetik);
        assert_eq!(effective(ProfileMode::Auto, dc), Profile::Seimbang);
        assert_eq!(effective(ProfileMode::Auto, low), Profile::Hemat);
        assert_eq!(effective(ProfileMode::Auto, saver), Profile::Hemat);
        assert_eq!(effective(ProfileMode::Auto, None), Profile::Seimbang);
        assert_eq!(effective(ProfileMode::Hemat, ac), Profile::Hemat, "a manual mode locks it");
        assert_eq!(parse_profile("mode=hemat\n"), ProfileMode::Hemat);
        assert_eq!(parse_profile("junk\nmode=banana\n"), ProfileMode::Auto);
        assert_eq!(parse_profile(""), ProfileMode::Auto);
        assert_eq!(look_secs(Profile::Hemat, 2), 0);
        assert_eq!(look_secs(Profile::Seimbang, 2), 5);
        assert_eq!(look_secs(Profile::Seimbang, 0), 0);
        assert_eq!(look_secs(Profile::Estetik, 2), 2);
        assert_eq!(widget_period(Profile::Hemat), 0);
        assert_eq!(widget_period(Profile::Seimbang), 5);
        assert_eq!(edge_ms(Profile::Hemat), 100);
        assert_eq!(fs_ms(Profile::Hemat), None);
        assert_eq!(fs_ms(Profile::Seimbang), Some(500));
    }

    #[test]
    fn resume_events_are_classified_and_debounced() {
        assert_eq!(power_event(0x0218, 0x0004), Some(PowerEvent::Suspend));
        assert_eq!(power_event(0x0218, 0x0012), Some(PowerEvent::ResumeAutomatic));
        assert_eq!(power_event(0x0218, 0x0007), Some(PowerEvent::ResumeUser));
        assert_eq!(power_event(0x0218, 0x000A), Some(PowerEvent::Other));
        assert_eq!(power_event(0x000F, 0x0007), None);
        assert!(resume_due(0, 5));
        assert!(!resume_due(1_000, 1_000));
        assert!(!resume_due(1_000, 2_999));
        assert!(resume_due(1_000, 3_000));
        assert!(!resume_due(3_000, 1_000), "a clock going backwards is not due");
    }
}

/// AC / battery / Battery Saver right now, for the power guards (live wallpaper first).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PowerState {
    pub ac: bool,
    pub saver: bool, // Windows Battery Saver is on (SystemStatusFlag, Windows 10+)
    pub percent: Option<u8>,
}

pub fn power_state() -> Option<PowerState> {
    let mut p: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    (unsafe { GetSystemPowerStatus(&mut p) } != 0).then(|| PowerState {
        ac: p.ACLineStatus == 1,
        saver: p.SystemStatusFlag != 0,
        percent: (p.BatteryLifePercent <= 100).then_some(p.BatteryLifePercent),
    })
}

#[link(name = "user32")]
unsafe extern "system" {
    fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> *mut std::ffi::c_void;
    fn GetUserObjectInformationW(h: *mut std::ffi::c_void, index: i32, info: *mut std::ffi::c_void, len: u32, needed: *mut u32) -> i32;
    fn CloseDesktop(h: *mut std::ffi::c_void) -> i32;
}

/// The input desktop is not "Default": the lock screen (or a UAC prompt) has the screen,
/// so nothing on the desktop is seen. A failed open counts as locked: pausing a wallpaper
/// nobody sees is the safe side.
pub fn session_locked() -> bool {
    const UOI_NAME: i32 = 2;
    const DESKTOP_READOBJECTS: u32 = 0x0001;
    unsafe {
        let d = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if d.is_null() {
            return true;
        }
        let mut name = [0u16; 64];
        let ok = GetUserObjectInformationW(d, UOI_NAME, name.as_mut_ptr().cast(), (name.len() * 2) as u32, std::ptr::null_mut()) != 0;
        CloseDesktop(d);
        if !ok {
            return true;
        }
        let n = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        !String::from_utf16_lossy(&name[..n]).eq_ignore_ascii_case("Default")
    }
}

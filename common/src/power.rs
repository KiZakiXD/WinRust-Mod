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

#[cfg(test)]
mod tests {
    use super::Action;

    #[test]
    fn each_action_asks_for_the_right_thing() {
        assert_eq!(Action::ShutDown.shutdown_args_for(false), Some(&["/s", "/t", "0"][..]));
        assert_eq!(Action::ShutDown.shutdown_args_for(true), Some(&["/s", "/hybrid", "/t", "0"][..]));
        assert_eq!(Action::Restart.shutdown_args_for(true), Some(&["/r", "/t", "0"][..]));
        assert_eq!(Action::Restart.shutdown_args_for(false), Some(&["/r", "/t", "0"][..]));
        assert_eq!(Action::SignOut.shutdown_args_for(false), Some(&["/l"][..]));
        assert_eq!(Action::Sleep.shutdown_args_for(false), None);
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

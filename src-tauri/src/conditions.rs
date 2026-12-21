use std::os::windows::process::CommandExt;
use twinfold_engine::Options;
use windows_sys::Win32::{
    System::{Power::*, SystemInformation::GetTickCount},
    UI::Input::KeyboardAndMouse::*,
};

pub fn blocked(options: &Options) -> Option<String> {
    if options.require_ac {
        let mut power = SYSTEM_POWER_STATUS::default();
        // Both Win32 queries use initialized, writable structs.
        if unsafe { GetSystemPowerStatus(&mut power) } == 0 || power.ACLineStatus != 1 {
            return Some("AC power required.".into());
        }
    }
    if options.idle_minutes > 0 {
        let mut input = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if unsafe { GetLastInputInfo(&mut input) } == 0
            || unsafe { GetTickCount() }.wrapping_sub(input.dwTime) / 60000 < options.idle_minutes
        {
            return Some(format!("Requires {} idle minutes.", options.idle_minutes));
        }
    }
    let network = options.network.trim();
    if !network.is_empty() {
        // Compare outside the shell. Profile names are user data.
        let result=std::process::Command::new("powershell.exe")
            .args(["-NoProfile","-NonInteractive","-Command","[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-NetConnectionProfile -ErrorAction Stop | Select-Object -ExpandProperty Name"])
            .creation_flags(0x08000000).output();
        if !result.is_ok_and(|r| {
            r.status.success()
                && String::from_utf8_lossy(&r.stdout)
                    .trim_start_matches('\u{feff}')
                    .lines()
                    .any(|name| name.trim().eq_ignore_ascii_case(network))
        }) {
            return Some(format!("Requires network {network}."));
        }
    }
    None
}

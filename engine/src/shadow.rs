//! Shadow copies (Volume Shadow Copy Service): a frozen, readable picture of a whole
//! drive, so files another program has open (an Outlook data file, an open spreadsheet)
//! can still be copied.
//!
//! Made through Windows' own WMI class, which needs administrator rights. Each shadow
//! copy lives only as long as the [`Shadows`] that made it: dropping it deletes them.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A shadow copy's ID and device path (`\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy7`),
/// or why Windows wouldn't make one.
type Made = Result<(String, String), String>;

#[derive(Default)]
pub struct Shadows {
    /// Per drive ("C:\").
    made: Vec<(String, Made)>,
}

/// "C:\Users\x" → ("C:\", "Users\x"). Shadow copies are per drive, and only for local
/// drives with a letter.
fn split_drive(path: &Path) -> Result<(String, String), String> {
    let s = path.to_string_lossy();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        let rest = s[2..].trim_start_matches(['\\', '/']).replace('/', "\\");
        return Ok((format!("{}:\\", (b[0] as char).to_ascii_uppercase()), rest));
    }
    Err("only folders on a local drive with a letter, such as C:, can be shadow-copied".into())
}

fn powershell(script: &str) -> Result<String, String> {
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|e| format!("couldn't start PowerShell: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(text)
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let first = err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
        Err(if text.is_empty() { first } else { text })
    }
}

/// What Win32_ShadowCopy.Create's return codes mean.
fn create_error(code: &str) -> String {
    match code {
        "1" => "Windows refused: copying files in use needs administrator rights".into(),
        "3" | "4" => "this drive doesn't support shadow copies".into(),
        "6" => "there isn't enough free space on the drive for a shadow copy".into(),
        "8" => "the drive already has the most shadow copies it can hold".into(),
        "9" => "another shadow copy is being made; try again in a minute".into(),
        _ => format!("Windows couldn't make one (error {code})"),
    }
}

fn create(volume: &str) -> Result<(String, String), String> {
    let script = format!(
        "$ErrorActionPreference='Stop'; \
         $r = Invoke-CimMethod -ClassName Win32_ShadowCopy -MethodName Create -Arguments @{{ Volume = '{volume}'; Context = 'ClientAccessible' }}; \
         if ($r.ReturnValue -ne 0) {{ Write-Output \"ERR $($r.ReturnValue)\"; exit 1 }}; \
         $s = Get-CimInstance -ClassName Win32_ShadowCopy -Filter \"ID='$($r.ShadowID)'\"; \
         Write-Output \"OK|$($s.ID)|$($s.DeviceObject)\""
    );
    match powershell(&script) {
        Ok(out) => {
            let mut parts = out.lines().last().unwrap_or("").split('|');
            match (parts.next(), parts.next(), parts.next()) {
                (Some("OK"), Some(id), Some(device)) if !device.is_empty() => Ok((id.to_string(), device.to_string())),
                _ => Err(format!("Windows gave an unexpected answer: {out}")),
            }
        }
        Err(e) if e.starts_with("ERR ") => Err(create_error(e.trim_start_matches("ERR ").trim())),
        Err(e) if e.to_lowercase().contains("access") => Err(create_error("1")),
        Err(e) => Err(e),
    }
}

fn delete(id: &str) {
    let _ = powershell(&format!(
        "Get-CimInstance -ClassName Win32_ShadowCopy -Filter \"ID='{id}'\" | Remove-CimInstance"
    ));
}

impl Shadows {
    /// Where `path` is inside a shadow copy of its drive, making the shadow copy the
    /// first time a drive is asked for.
    pub fn map(&mut self, path: &Path) -> Result<PathBuf, String> {
        let (volume, rest) = split_drive(path)?;
        if !self.made.iter().any(|(v, _)| *v == volume) {
            let made = create(&volume);
            self.made.push((volume.clone(), made));
        }
        let (_, made) = self.made.iter().find(|(v, _)| *v == volume).expect("just added");
        let (_, device) = made.as_ref().map_err(Clone::clone)?;
        let mut p = PathBuf::from(format!("{device}\\"));
        if !rest.is_empty() {
            p.push(rest);
        }
        Ok(p)
    }
}

impl Drop for Shadows {
    fn drop(&mut self) {
        for (_, made) in &self.made {
            if let Ok((id, _)) = made {
                delete(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_paths_into_drive_and_rest() {
        assert_eq!(split_drive(Path::new(r"c:\Users\x")).unwrap(), (r"C:\".into(), r"Users\x".into()));
        assert_eq!(split_drive(Path::new(r"\\?\D:\")).unwrap(), (r"D:\".into(), String::new()));
        assert!(split_drive(Path::new(r"\\nas\share\x")).is_err());
    }
}

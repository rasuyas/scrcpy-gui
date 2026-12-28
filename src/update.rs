//! Updates this program from its releases on GitHub.

use std::{
    ffi::OsStr,
    fs, io,
    path::Path,
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
};

const RELEASES: &str = "https://github.com/rasuyas/scrcpy-gui/releases";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Set when the new version is in place. It can only start after this one has saved the settings and closed.
static INSTALLED: AtomicBool = AtomicBool::new(false);

fn parse(version: &str) -> Option<[u32; 3]> {
    let numbers: Option<Vec<u32>> = version.split('.').map(|n| n.parse().ok()).collect();
    numbers?.try_into().ok()
}

/// The version in the address of a release page, if it is newer than `current`.
fn newer(url: &str, current: &str) -> Result<Option<String>, String> {
    let version = url.rsplit_once("/releases/tag/v").map(|(_, version)| version);
    let (version, found) = version.and_then(|v| Some((v, parse(v)?))).ok_or(format!("Unexpected answer from GitHub: {url}"))?;
    Ok((Some(found) > parse(current)).then(|| version.to_owned()))
}

/// The curl that is part of Windows, only over a secure connection.
fn curl(args: &[&OsStr]) -> Result<String, String> {
    let output = super::command(&super::windows_dir().join(r"System32\curl.exe"), super::CREATE_NO_WINDOW)
        .args(["-q", "--fail", "--silent", "--show-error", "--proto", "=https", "--connect-timeout", "10"])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("curl.exe did not start: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The latest version, if it is newer than this one. GitHub redirects this address to the page of the latest release.
pub fn check() -> Result<Option<String>, String> {
    let latest = format!("{RELEASES}/latest");
    let url = curl(&["--max-time", "30", "--output", "NUL", "--write-out", "%{redirect_url}", &latest].map(OsStr::new))?;
    newer(&url, VERSION)
}

/// Downloads a version and puts it in the place of this program.
pub fn install(version: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new = exe.with_extension("new.exe");
    let url = format!("{RELEASES}/download/v{version}/scrcpy-gui.exe");
    let result = curl(&["--location".as_ref(), "--max-time".as_ref(), "600".as_ref(), "--output".as_ref(), new.as_ref(), url.as_ref()])
        .and_then(|_| replace(&exe, &new).map_err(|e| format!("Cannot replace {}: {e}", exe.display())));
    if result.is_ok() {
        INSTALLED.store(true, Ordering::Relaxed);
    } else {
        let _ = fs::remove_file(&new);
    }
    result
}

/// Windows does not let a running program be overwritten, but it can be renamed.
fn replace(exe: &Path, new: &Path) -> io::Result<()> {
    if !fs::read(new)?.starts_with(b"MZ") {
        return Err(io::Error::other("the download is not a program"));
    }
    let old = exe.with_extension("old.exe");
    fs::rename(exe, &old)?;
    fs::rename(new, exe).inspect_err(|_| _ = fs::rename(&old, exe))
}

/// Deletes the version that was replaced.
pub fn clean_up() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = fs::remove_file(exe.with_extension("old.exe"));
    }
}

/// Starts the new version, if one was installed.
pub fn restart() {
    if INSTALLED.load(Ordering::Relaxed)
        && let Ok(exe) = std::env::current_exe()
    {
        let _ = super::command(&exe, 0).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_versions_are_offered() {
        let newer = |version: &str| newer(&format!("{RELEASES}/tag/v{version}"), "0.9.1");
        for version in ["0.9.2", "0.10.0", "1.0.0"] {
            assert_eq!(newer(version), Ok(Some(version.into())));
        }
        for version in ["0.9.1", "0.9.0", "0.8.12"] {
            assert_eq!(newer(version), Ok(None));
        }
        for unexpected in ["", "1.0", "1.0.0-beta", "1.0.0/../x"] {
            assert!(newer(unexpected).is_err(), "{unexpected}");
        }
        assert!(super::newer("", "0.9.1").is_err());
        assert!(parse(VERSION).is_some());
    }

    #[test]
    fn a_failed_update_keeps_the_program() {
        let dir = std::env::temp_dir().join(format!("scrcpy-gui-test-{}-update", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (exe, new) = (dir.join("app.exe"), dir.join("app.new.exe"));
        fs::write(&exe, "MZ 1").unwrap();
        assert!(replace(&exe, &new).is_err(), "nothing downloaded");
        fs::write(&new, "<html>").unwrap();
        assert!(replace(&exe, &new).is_err(), "not a program");
        assert_eq!(fs::read(&exe).unwrap(), b"MZ 1");
        // Twice, because the first update leaves the old program behind.
        for version in ["MZ 2", "MZ 3"] {
            fs::write(&new, version).unwrap();
            replace(&exe, &new).unwrap();
            assert_eq!(fs::read(&exe).unwrap(), version.as_bytes());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}

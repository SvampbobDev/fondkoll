//! The copy installed by the Windows installer (`installer/fondkoll.iss`).
//!
//! The installer writes the version into the app's entry in Installed apps.
//! The in-app updater then replaces `fondkoll.exe` without the installer, so
//! at start the installed program corrects that version if it is stale. A
//! portable copy (the plain `.exe`) has no entry and is left alone.

use std::path::Path;

/// The uninstall entry under HKEY_CURRENT_USER: Inno Setup's `AppId` + `_is1`.
#[cfg(windows)]
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SvampbobDev.Fondkoll_is1";

/// Whether the program in `exe_dir` is the one installed in
/// `install_location` (as the installer wrote it, with a trailing `\`).
fn is_installed_copy(exe_dir: &Path, install_location: &str) -> bool {
    let normalize = |s: &str| s.trim().trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
    !install_location.trim().is_empty() && normalize(&exe_dir.to_string_lossy()) == normalize(install_location)
}

/// Set the version in Installed apps to this program's, if this is the
/// installed copy and the version there is another one.
pub fn sync_installed_version() {
    #[cfg(windows)]
    if let Err(e) = sync(env!("CARGO_PKG_VERSION")) {
        tracing::debug!("installed version not updated: {e}");
    }
}

#[cfg(windows)]
fn sync(version: &str) -> std::io::Result<()> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(UNINSTALL_KEY, KEY_READ | KEY_SET_VALUE)?;
    let location: String = key.get_value("InstallLocation")?;
    let exe = std::env::current_exe()?;
    let Some(dir) = exe.parent() else { return Ok(()) };
    if !is_installed_copy(dir, &location) {
        return Ok(());
    }
    let shown: String = key.get_value("DisplayVersion").unwrap_or_default();
    if shown != version {
        key.set_value("DisplayVersion", &version)?;
        tracing::info!(from = %shown, to = version, "updated the version shown in Installed apps");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installed_copy_is_recognised_by_its_folder() {
        let dir = Path::new(r"C:\Users\someone\AppData\Local\Programs\Fondkoll");
        assert!(is_installed_copy(
            dir,
            r"C:\Users\someone\AppData\Local\Programs\Fondkoll\"
        ));
        assert!(is_installed_copy(
            dir,
            r"c:\users\someone\appdata\local\programs\fondkoll"
        ));
        assert!(!is_installed_copy(
            Path::new(r"C:\Users\someone\Downloads"),
            r"C:\Users\someone\AppData\Local\Programs\Fondkoll\"
        ));
        assert!(!is_installed_copy(dir, ""));
    }
}

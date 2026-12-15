//! Update check for the Windows build of this fork.
//!
//! The installer puts `rnote-update.ps1` next to the executable. The script asks GitHub for the newest
//! release, and when it is newer than the installed build it offers to download and install it.

/// Whether an updater script is installed next to the executable.
pub(crate) fn available() -> bool {
    imp::script_path().is_some()
}

/// Start the updater script in the background.
///
/// With `auto` set, the script stays silent unless a newer version exists.
pub(crate) fn spawn(auto: bool) {
    imp::spawn(auto);
}

#[cfg(target_os = "windows")]
mod imp {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use tracing::error;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    pub(super) fn script_path() -> Option<PathBuf> {
        let path = std::env::current_exe()
            .ok()?
            .parent()?
            .join("rnote-update.ps1");
        path.is_file().then_some(path)
    }

    pub(super) fn spawn(auto: bool) {
        let Some(script) = script_path() else {
            return;
        };
        let mut cmd = std::process::Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(script);
        if auto {
            cmd.arg("-Auto");
        }
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Err(e) = cmd.spawn() {
            error!("Starting the updater failed, Err: {e:?}");
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use std::path::PathBuf;

    pub(super) fn script_path() -> Option<PathBuf> {
        None
    }

    pub(super) fn spawn(_auto: bool) {}
}

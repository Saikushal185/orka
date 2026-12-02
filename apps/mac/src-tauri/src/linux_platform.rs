//! Integration with a logged-in Linux desktop session.
use std::path::Path;

const INSTALLED_BINARY: &str = env!("ORKA_LINUX_PLUGIN_BRIDGE");

pub(crate) fn installed(executable: &Path) -> bool {
    std::fs::canonicalize(executable).is_ok_and(|path| path == Path::new(INSTALLED_BINARY))
}

pub(crate) mod background {
    use super::{installed, Path};
    use crate::db::Result;
    use std::process::Command;

    const SERVICE: &str = "/usr/lib/systemd/user/orka-sync@.service";
    const SESSION: &str = "graphical-session.target";

    fn systemctl(args: &[&str]) -> bool {
        Command::new("/usr/bin/systemctl")
            .arg("--user")
            .args(args)
            .output()
            .is_ok_and(|output| output.status.success())
    }

    fn unit() -> String {
        format!("orka-sync@{}.service", crate::profiles::current())
    }

    fn package_installed() -> bool {
        Path::new(SERVICE).is_file() && std::env::current_exe().is_ok_and(|path| installed(&path))
    }

    pub(crate) fn configure(enabled: bool) -> Result<()> {
        if !package_installed() {
            return if enabled {
                Err("Install the Orka package to enable background sync.".into())
            } else {
                Ok(())
            };
        }
        let unit = unit();
        if !enabled {
            return systemctl(&["disable", "--now", &unit])
                .then_some(())
                .ok_or_else(|| {
                    "Couldn’t disable Orka background sync for this login session.".into()
                });
        }
        if !systemctl(&["is-active", "--quiet", SESSION]) {
            return Err("Sign in to a graphical Linux desktop to enable background sync.".into());
        }
        let was_enabled = systemctl(&["is-enabled", "--quiet", &unit]);
        if systemctl(&["enable", "--now", &unit]) {
            return Ok(());
        }
        if !was_enabled {
            let _ = systemctl(&["disable", "--now", &unit]);
        }
        Err("Couldn’t start Orka background sync in this login session.".into())
    }

    pub(crate) fn start_registered() -> bool {
        let unit = unit();
        package_installed()
            && systemctl(&["is-enabled", "--quiet", &unit])
            && systemctl(&["is-active", "--quiet", SESSION])
            && systemctl(&["start", &unit])
    }
}

pub(crate) mod terminal {
    use super::Path;
    use crate::{db::Result, session_launcher};
    use std::{os::unix::fs::PermissionsExt, process::Command, time::Duration};

    const TERMINAL: &str = "/usr/bin/gnome-terminal";

    pub(crate) fn available() -> bool {
        std::fs::metadata(TERMINAL)
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    }

    pub(crate) fn open(script: &Path, root: &Path) -> Result<()> {
        if !available() {
            return Err("Install GNOME Terminal to open sessions here.".into());
        }
        let mut terminal = Command::new(TERMINAL);
        terminal
            .arg("--working-directory")
            .arg(root)
            .args(["--", "/bin/sh"])
            .arg(script);
        if !session_launcher::output(&mut terminal, Duration::from_secs(10))?
            .status
            .success()
        {
            return Err(
                "Couldn’t open GNOME Terminal. Check that the desktop session is available.".into(),
            );
        }
        Ok(())
    }
}

pub(crate) fn exchange_directories(from: &Path, to: &Path) -> crate::db::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(from.as_os_str().as_bytes()).map_err(|error| error.to_string())?;
    let to = CString::new(to.as_os_str().as_bytes()).map_err(|error| error.to_string())?;
    // Both paths are live C strings. RENAME_EXCHANGE updates the two directory entries together.
    let renamed = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    if renamed != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::exchange_directories;
    use std::fs;

    #[test]
    fn exchanges_nonempty_skill_directories_and_preserves_them_on_failure() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("Old skill");
        let stage = root.path().join("Nouveau");
        fs::create_dir(&old).unwrap();
        fs::create_dir(&stage).unwrap();
        fs::write(old.join("SKILL.md"), "original").unwrap();
        fs::write(stage.join("SKILL.md"), "updated").unwrap();

        exchange_directories(&stage, &old).unwrap();
        assert_eq!(fs::read_to_string(old.join("SKILL.md")).unwrap(), "updated");
        assert_eq!(
            fs::read_to_string(stage.join("SKILL.md")).unwrap(),
            "original"
        );

        assert!(exchange_directories(&root.path().join("missing"), &old).is_err());
        assert_eq!(fs::read_to_string(old.join("SKILL.md")).unwrap(), "updated");
    }
}

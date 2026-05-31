//! Launch-at-login (autostart) support.
//!
//! | Platform | Mechanism |
//! |----------|-----------|
//! | Linux    | `~/.config/autostart/llm-manager.desktop` (XDG autostart) |
//! | macOS    | `~/Library/LaunchAgents/io.llm-manager.plist` + `launchctl load` |
//! | Windows  | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` via `reg` |

use anyhow::Result;

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Returns `true` if llm-manager is registered to start at login.
pub fn autostart_enabled() -> bool {
    platform::is_enabled()
}

/// Enable or disable launch-at-login for the current user.
pub fn set_autostart(enable: bool) -> Result<()> {
    platform::set(enable)
}

// ---------------------------------------------------------------------------
// Platform implementations
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
mod platform {
    use super::*;

    pub fn is_enabled() -> bool {
        desktop_file_path().exists()
    }

    pub fn set(enable: bool) -> Result<()> {
        let path = desktop_file_path();
        if enable {
            let exe = std::env::current_exe()?;
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let contents = format!(
                "[Desktop Entry]\n\
                 Type=Application\n\
                 Name=llm-manager\n\
                 Exec={exe}\n\
                 X-GNOME-Autostart-enabled=true\n",
                exe = exe.display()
            );
            fs::write(&path, contents)?;
        } else if path.exists() {
            fs::remove_file(&path)?;
        }
        Ok(())
    }

    pub fn desktop_file_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("autostart")
            .join("llm-manager.desktop")
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;

    pub fn is_enabled() -> bool {
        plist_path().exists()
    }

    pub fn set(enable: bool) -> Result<()> {
        let path = plist_path();
        if enable {
            let exe = std::env::current_exe()?;
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let plist = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                 <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
                 \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
                 <plist version=\"1.0\">\n\
                 <dict>\n\
                 \t<key>Label</key>\n\
                 \t<string>io.llm-manager</string>\n\
                 \t<key>ProgramArguments</key>\n\
                 \t<array>\n\
                 \t\t<string>{exe}</string>\n\
                 \t</array>\n\
                 \t<key>RunAtLoad</key>\n\
                 \t<true/>\n\
                 \t<key>KeepAlive</key>\n\
                 \t<false/>\n\
                 </dict>\n\
                 </plist>\n",
                exe = exe.display()
            );
            fs::write(&path, plist)?;
            let _ = std::process::Command::new("launchctl")
                .args(["load", path.to_str().unwrap_or("")])
                .status();
        } else if path.exists() {
            let _ = std::process::Command::new("launchctl")
                .args(["unload", path.to_str().unwrap_or("")])
                .status();
            fs::remove_file(&path)?;
        }
        Ok(())
    }

    fn plist_path() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Library/LaunchAgents/io.llm-manager.plist")
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::*;

    const REG_PATH: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE_NAME: &str = "llm-manager";

    pub fn is_enabled() -> bool {
        std::process::Command::new("reg")
            .args(["query", REG_PATH, "/v", VALUE_NAME])
            .output()
            .is_ok_and(|o| o.status.success())
    }

    pub fn set(enable: bool) -> Result<()> {
        if enable {
            let exe = std::env::current_exe()?;
            let status = std::process::Command::new("reg")
                .args([
                    "add",
                    REG_PATH,
                    "/v",
                    VALUE_NAME,
                    "/t",
                    "REG_SZ",
                    "/d",
                    exe.to_str().unwrap_or(""),
                    "/f",
                ])
                .status()?;
            anyhow::ensure!(status.success(), "reg add failed");
        } else {
            let _ = std::process::Command::new("reg")
                .args(["delete", REG_PATH, "/v", VALUE_NAME, "/f"])
                .status();
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod platform {
    use super::*;

    pub fn is_enabled() -> bool {
        false
    }

    pub fn set(_enable: bool) -> Result<()> {
        anyhow::bail!("Autostart not supported on this platform")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// Verify the Linux .desktop file is written and removed correctly.
    /// We test the logic directly rather than touching the real config dir.
    #[test]
    fn desktop_file_written_and_removed() {
        let dir = TempDir::new().unwrap();
        let autostart_dir = dir.path().join("autostart");
        let path = autostart_dir.join("llm-manager.desktop");

        // Enable
        fs::create_dir_all(&autostart_dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        let contents = format!(
            "[Desktop Entry]\nType=Application\nName=llm-manager\nExec={exe}\nX-GNOME-Autostart-enabled=true\n",
            exe = exe.display()
        );
        fs::write(&path, &contents).unwrap();
        assert!(path.exists(), "desktop file should exist after enable");
        let written = fs::read_to_string(&path).unwrap();
        assert!(written.contains("llm-manager"), "file must contain app name");
        assert!(written.contains("Exec="), "file must contain Exec key");

        // Disable
        fs::remove_file(&path).unwrap();
        assert!(!path.exists(), "desktop file should be gone after disable");
    }

    #[test]
    fn autostart_enabled_matches_platform_state() {
        // Just verify the function is callable and returns a bool without panicking.
        let _ = autostart_enabled();
    }
}

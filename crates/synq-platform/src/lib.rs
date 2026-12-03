//! Platform-specific functionality behind small traits.
//!
//! **Verification status:** the Windows registry code is compiled only on
//! Windows and has not been run by the author of this crate's tests; the
//! non-Windows paths and `MemoryAutostart` are unit tested.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("autostart is not supported on this operating system")]
    Unsupported,
    #[error("autostart registration failed: {0}")]
    Io(#[from] std::io::Error),
}

pub trait Autostart: Send + Sync {
    fn is_enabled(&self) -> Result<bool, PlatformError>;
    fn set_enabled(&self, enabled: bool) -> Result<(), PlatformError>;
}

/// Per-user data directory: `%APPDATA%\synq`, `$XDG_CONFIG_HOME/synq` or `~/.config/synq`.
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("synq")
}

pub fn log_dir() -> PathBuf {
    config_dir().join("logs")
}

/// Argument passed on automatic startup so the app stays in the tray.
pub const BACKGROUND_ARG: &str = "--background";

/// Registers `"<exe>" --background` under HKCU `...\CurrentVersion\Run`
/// (no administrator rights needed). Also honours the Task Manager
/// "Startup apps" toggle (`StartupApproved\Run`): enabling clears a user-set
/// disabled flag, and `is_enabled` reports false while the flag is set.
pub struct SystemAutostart {
    command: String,
}

impl SystemAutostart {
    pub fn for_current_exe() -> std::io::Result<Self> {
        let exe = std::env::current_exe()?;
        Ok(Self { command: format!("\"{}\" {}", exe.display(), BACKGROUND_ARG) })
    }
    pub fn command(&self) -> &str {
        &self.command
    }
}

#[cfg(windows)]
mod imp {
    use winreg::enums::*;
    use winreg::RegKey;

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    const NAME: &str = "synq";

    fn not_found(e: &std::io::Error) -> bool {
        e.kind() == std::io::ErrorKind::NotFound
    }

    pub fn is_enabled(expected: &str) -> std::io::Result<bool> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let run = match hkcu.open_subkey_with_flags(RUN, KEY_READ) {
            Ok(k) => k,
            Err(e) if not_found(&e) => return Ok(false),
            Err(e) => return Err(e),
        };
        match run.get_value::<String, _>(NAME) {
            Ok(v) if v == expected => {}
            Ok(_) => return Ok(false), // stale path: report disabled so it gets re-registered
            Err(e) if not_found(&e) => return Ok(false),
            Err(e) => return Err(e),
        }
        // Task Manager marks disabled entries with an odd first byte (0x03).
        if let Ok(k) = hkcu.open_subkey_with_flags(APPROVED, KEY_READ) {
            if let Ok(v) = k.get_raw_value(NAME) {
                if v.bytes.first().map_or(false, |b| b % 2 == 1) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    pub fn set_enabled(command: &str, enabled: bool) -> std::io::Result<()> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (run, _) = hkcu.create_subkey_with_flags(RUN, KEY_WRITE)?;
        if enabled {
            run.set_value(NAME, &command)?;
            if let Ok(k) = hkcu.open_subkey_with_flags(APPROVED, KEY_WRITE) {
                match k.delete_value(NAME) {
                    Ok(()) => {}
                    Err(e) if not_found(&e) => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        } else {
            match run.delete_value(NAME) {
                Ok(()) => Ok(()),
                Err(e) if not_found(&e) => Ok(()),
                Err(e) => Err(e),
            }
        }
    }
}

impl Autostart for SystemAutostart {
    #[cfg(windows)]
    fn is_enabled(&self) -> Result<bool, PlatformError> {
        Ok(imp::is_enabled(&self.command)?)
    }
    #[cfg(windows)]
    fn set_enabled(&self, enabled: bool) -> Result<(), PlatformError> {
        Ok(imp::set_enabled(&self.command, enabled)?)
    }
    #[cfg(not(windows))]
    fn is_enabled(&self) -> Result<bool, PlatformError> {
        Err(PlatformError::Unsupported)
    }
    #[cfg(not(windows))]
    fn set_enabled(&self, _enabled: bool) -> Result<(), PlatformError> {
        Err(PlatformError::Unsupported)
    }
}

/// In-memory stand-in for tests.
#[derive(Default)]
pub struct MemoryAutostart(AtomicBool);

impl Autostart for MemoryAutostart {
    fn is_enabled(&self) -> Result<bool, PlatformError> {
        Ok(self.0.load(Ordering::Relaxed))
    }
    fn set_enabled(&self, enabled: bool) -> Result<(), PlatformError> {
        self.0.store(enabled, Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_autostart_roundtrip() {
        let a = MemoryAutostart::default();
        assert!(!a.is_enabled().unwrap());
        a.set_enabled(true).unwrap();
        assert!(a.is_enabled().unwrap());
    }

    #[test]
    fn command_is_quoted_and_backgrounded() {
        let a = SystemAutostart::for_current_exe().unwrap();
        assert!(a.command().starts_with('"'));
        assert!(a.command().ends_with("--background"));
    }

    #[cfg(not(windows))]
    #[test]
    fn unsupported_off_windows() {
        let a = SystemAutostart::for_current_exe().unwrap();
        assert!(matches!(a.set_enabled(true), Err(PlatformError::Unsupported)));
    }

    #[test]
    fn dirs_end_in_synq() {
        assert!(config_dir().ends_with("synq"));
        assert!(log_dir().ends_with("logs"));
    }
}

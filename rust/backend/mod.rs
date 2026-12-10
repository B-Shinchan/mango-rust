//! Display backend selection and native DRM/KMS/libinput session runner.

mod edid;
pub mod native;

use std::{
    env,
    error::Error,
    ffi::{OsStr, OsString},
    fs::OpenOptions,
    io::{self, Write},
    path::Path,
    process::Command,
};

use crate::config::MangoConfig;

pub(crate) struct OutputSerial(pub(crate) String);

/// Active compositor display and input backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    /// Native Linux DRM/KMS, libseat, udev, and libinput session.
    Native,
    /// Nested compositor window hosted inside an existing Wayland or X11 display.
    Nested,
}

/// Resolves which backend should run from explicit CLI flags, `MANGO_BACKEND`, and display env vars.
pub fn select_backend(
    explicit: Option<BackendKind>,
    env_override: Option<&str>,
    has_wayland_display: bool,
    has_x11_display: bool,
) -> Result<BackendKind, String> {
    if let Some(kind) = explicit {
        return Ok(kind);
    }
    if let Some(value) = env_override.filter(|value| !value.is_empty()) {
        return match value.to_ascii_lowercase().as_str() {
            "native" | "drm" => Ok(BackendKind::Native),
            "nested" | "winit" => Ok(BackendKind::Nested),
            other => Err(format!(
                "unsupported MANGO_BACKEND value '{other}' (expected 'native' or 'nested')"
            )),
        };
    }
    if has_wayland_display || has_x11_display {
        Ok(BackendKind::Nested)
    } else {
        Ok(BackendKind::Native)
    }
}

/// Starts the selected compositor backend and optionally launches `command`.
pub fn run(
    explicit: Option<BackendKind>,
    command: &[OsString],
    config: MangoConfig,
) -> Result<(), Box<dyn Error>> {
    run_with_readiness(explicit, command, None, config)
}

/// Starts the selected compositor backend, signals `readiness_fd` (`-r <fd>`) when ready, and launches `command`.
pub fn run_with_readiness(
    explicit: Option<BackendKind>,
    command: &[OsString],
    readiness_fd: Option<i32>,
    config: MangoConfig,
) -> Result<(), Box<dyn Error>> {
    let env_override = env::var("MANGO_BACKEND").ok();
    let has_wayland = env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let has_x11 = env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    let kind = select_backend(explicit, env_override.as_deref(), has_wayland, has_x11)?;
    match kind {
        BackendKind::Native => native::run_with_readiness(command, readiness_fd, config),
        BackendKind::Nested => crate::nested::run_with_readiness(command, readiness_fd, config),
    }
}

/// Writes `"\n"` to `-r <fd>` via `/proc/self/fd/<fd>` once the compositor socket is ready.
pub(crate) fn notify_readiness_fd(readiness_fd: Option<i32>) {
    let Some(fd) = readiness_fd.filter(|&fd| fd >= 3) else {
        return;
    };
    if let Ok(mut file) = OpenOptions::new()
        .write(true)
        .open(format!("/proc/self/fd/{fd}"))
    {
        let _ = file.write_all(b"\n");
        let _ = file.flush();
    }
}

/// Launches the optional `-- PROGRAM [ARG ...]` startup client against the active compositor.
pub(crate) fn spawn_client(
    command: &[OsString],
    wayland_display: &OsStr,
    ipc_path: &Path,
    x11_display: Option<&OsStr>,
) -> io::Result<()> {
    let Some((program, args)) = command.split_first() else {
        return Ok(());
    };
    let mut launch = Command::new(program);
    launch
        .args(args)
        .env("WAYLAND_DISPLAY", wayland_display)
        .env("MANGO_INSTANCE_SIGNATURE", ipc_path)
        .env_remove("WAYLAND_SOCKET");
    if let Some(display) = x11_display {
        launch.env("DISPLAY", display);
    } else {
        launch.env_remove("DISPLAY");
    }
    let mut child = launch
        .spawn()
        .map_err(|error| io::Error::new(error.kind(), format!("starting {program:?}: {error}")))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{BackendKind, select_backend};

    #[test]
    fn explicit_flag_overrides_env_and_displays() {
        assert_eq!(
            select_backend(Some(BackendKind::Native), Some("nested"), true, true),
            Ok(BackendKind::Native)
        );
        assert_eq!(
            select_backend(Some(BackendKind::Nested), Some("native"), false, false),
            Ok(BackendKind::Nested)
        );
    }

    #[test]
    fn env_override_handles_aliases_and_rejects_unknown() {
        assert_eq!(
            select_backend(None, Some("drm"), true, false),
            Ok(BackendKind::Native)
        );
        assert_eq!(
            select_backend(None, Some("winit"), false, false),
            Ok(BackendKind::Nested)
        );
        assert!(select_backend(None, Some("invalid"), false, false).is_err());
    }

    #[test]
    fn auto_detect_uses_nested_only_when_display_exists() {
        assert_eq!(
            select_backend(None, None, false, false),
            Ok(BackendKind::Native)
        );
        assert_eq!(
            select_backend(None, Some(""), true, false),
            Ok(BackendKind::Nested)
        );
        assert_eq!(
            select_backend(None, None, false, true),
            Ok(BackendKind::Nested)
        );
    }
}

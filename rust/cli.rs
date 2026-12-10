//! Command-line entry point shared by the `mango` and `mango-rust` binaries.

use std::{error::Error, ffi::OsString, io, path::PathBuf, process::ExitCode};

use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use crate::{
    backend::{self, BackendKind},
    config::MangoConfig,
};

#[derive(Debug, PartialEq, Eq)]
enum Options {
    Help,
    Version,
    CheckConfig {
        config_path: Option<PathBuf>,
        debug: bool,
    },
    Run {
        backend: Option<BackendKind>,
        config_path: Option<PathBuf>,
        debug: bool,
        command: Vec<OsString>,
        startup_cmd: Option<String>,
        readiness_fd: Option<i32>,
    },
}

fn usage_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "usage: mango-rust [--help | --version | [-d|--debug] [-c|--config FILE] [-s|--startup COMMAND] [-r|--readiness-fd FD] [-p|--check-config] [--native | --nested] [-- PROGRAM [ARG ...]]]",
    )
}

fn parse_options_from(args: impl IntoIterator<Item = OsString>) -> io::Result<Options> {
    let mut iter = args.into_iter().skip(1);
    let mut backend = None;
    let mut config_path = None;
    let mut check_config = false;
    let mut debug = false;
    let mut saw_flag = false;
    let mut command = Vec::new();
    let mut startup_cmd = None;
    let mut readiness_fd = None;

    while let Some(arg) = iter.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                if saw_flag || iter.next().is_some() {
                    return Err(usage_error());
                }
                return Ok(Options::Help);
            }
            Some("--version" | "-V" | "-v") => {
                if saw_flag || iter.next().is_some() {
                    return Err(usage_error());
                }
                return Ok(Options::Version);
            }
            Some("-d" | "--debug") => {
                debug = true;
                saw_flag = true;
            }
            Some("-c" | "--config") => {
                let Some(path) = iter.next() else {
                    return Err(usage_error());
                };
                if path.is_empty() {
                    return Err(usage_error());
                }
                config_path = Some(PathBuf::from(path));
                saw_flag = true;
            }
            Some(long) if long.starts_with("--config=") => {
                let path = &long["--config=".len()..];
                if path.is_empty() {
                    return Err(usage_error());
                }
                config_path = Some(PathBuf::from(path));
                saw_flag = true;
            }
            Some("-s" | "--startup") => {
                let Some(cmd) = iter.next().and_then(|s| s.into_string().ok()) else {
                    return Err(usage_error());
                };
                if cmd.is_empty() {
                    return Err(usage_error());
                }
                startup_cmd = Some(cmd);
                saw_flag = true;
            }
            Some(long) if long.starts_with("--startup=") => {
                let cmd = &long["--startup=".len()..];
                if cmd.is_empty() {
                    return Err(usage_error());
                }
                startup_cmd = Some(cmd.to_owned());
                saw_flag = true;
            }
            Some("-r" | "--readiness-fd") => {
                let Some(raw) = iter.next() else {
                    return Err(usage_error());
                };
                let fd = raw
                    .to_str()
                    .and_then(|s| s.parse::<i32>().ok())
                    .filter(|&fd| fd >= 3)
                    .ok_or_else(usage_error)?;
                readiness_fd = Some(fd);
                saw_flag = true;
            }
            Some(long) if long.starts_with("--readiness-fd=") => {
                let raw = &long["--readiness-fd=".len()..];
                let fd = raw
                    .parse::<i32>()
                    .ok()
                    .filter(|&fd| fd >= 3)
                    .ok_or_else(usage_error)?;
                readiness_fd = Some(fd);
                saw_flag = true;
            }
            Some("-p" | "--check-config") => {
                check_config = true;
                saw_flag = true;
            }
            Some("--native") => {
                if backend == Some(BackendKind::Nested) {
                    return Err(usage_error());
                }
                backend = Some(BackendKind::Native);
                saw_flag = true;
            }
            Some("--nested") => {
                if backend == Some(BackendKind::Native) {
                    return Err(usage_error());
                }
                backend = Some(BackendKind::Nested);
                saw_flag = true;
            }
            Some("--") => {
                command.extend(iter);
                if command.is_empty() {
                    return Err(usage_error());
                }
                break;
            }
            _ => return Err(usage_error()),
        }
    }

    if check_config {
        if backend.is_some()
            || !command.is_empty()
            || startup_cmd.is_some()
            || readiness_fd.is_some()
        {
            return Err(usage_error());
        }
        return Ok(Options::CheckConfig { config_path, debug });
    }

    let final_command = if let Some(cmd) = startup_cmd.as_ref()
        && command.is_empty()
    {
        vec![OsString::from("sh"), OsString::from("-c"), OsString::from(cmd)]
    } else {
        command
    };

    Ok(Options::Run {
        backend,
        config_path,
        debug,
        command: final_command,
        startup_cmd,
        readiness_fd,
    })
}

fn init_logging(debug: bool) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        if debug {
            EnvFilter::new("info,mango_core=debug,mango_rust=debug,smithay=info")
        } else {
            EnvFilter::new("warn")
        }
    });
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(io::stderr)
        .try_init();
}

fn run() -> Result<(), Box<dyn Error>> {
    match parse_options_from(std::env::args_os())? {
        Options::Help => {
            println!(
                "Usage: mango-rust [--help | --version | [-d|--debug] [-c|--config FILE] [-s|--startup COMMAND] [-r|--readiness-fd FD] [-p|--check-config] [--native | --nested] [-- PROGRAM [ARG ...]]]"
            );
            println!(
                "Run the Mango Wayland compositor (native DRM/KMS/libinput or nested Winit) and optionally start a client."
            );
            Ok(())
        }
        Options::Version => {
            println!("mango-rust {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Options::CheckConfig { config_path, debug } => {
            init_logging(debug);
            let cfg = MangoConfig::load_for_check(config_path.as_deref())?;
            if let Some(summary) = cfg.format_unapplied_summary() {
                eprintln!("{summary}");
            }
            if cfg.errors.has_errors() {
                eprint!("{}", cfg.errors.format_detailed_report());
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    cfg.errors.format_nag_summary(),
                )
                .into());
            }
            if !cfg.errors.is_empty() {
                eprint!("{}", cfg.errors.format_detailed_report());
            }
            Ok(())
        }
        Options::Run {
            backend,
            config_path,
            debug,
            command,
            startup_cmd: _,
            readiness_fd,
        } => {
            init_logging(debug);
            let _ = crate::common::util::raise_nofile_limit();
            let explicit = config_path.is_some();
            let cfg = MangoConfig::load(config_path.as_deref())?;
            if let Some(path) = &cfg.source_path {
                info!("loaded config '{}' ({})", path.display(), cfg.layout);
            } else {
                info!(
                    "no config file found; using upstream defaults ({})",
                    cfg.layout
                );
            }
            if !cfg.errors.is_empty() {
                warn!("{}", cfg.errors.format_nag_summary());
                eprint!("{}", cfg.errors.format_detailed_report());
            }
            if let Some(summary) = cfg.format_unapplied_summary() {
                if explicit {
                    warn!("{summary}");
                } else {
                    info!("{summary}");
                }
            }
            backend::run_with_readiness(backend, &command, readiness_fd, cfg)
        }
    }
}

/// Runs the compositor executable and returns its shell exit status.
pub fn main_entry() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mango-rust: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os_args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_default_and_startup_command() {
        assert_eq!(
            parse_options_from(os_args(&["mango-rust"])).unwrap(),
            Options::Run {
                backend: None,
                config_path: None,
                debug: false,
                command: Vec::new(),
                startup_cmd: None,
                readiness_fd: None,
            }
        );
        assert_eq!(
            parse_options_from(os_args(&["mango-rust", "--", "foot", "--title", "hi"])).unwrap(),
            Options::Run {
                backend: None,
                config_path: None,
                debug: false,
                command: os_args(&["foot", "--title", "hi"]),
                startup_cmd: None,
                readiness_fd: None,
            }
        );
        assert_eq!(
            parse_options_from(os_args(&["mango", "-s", "waybar &", "-r", "4"])).unwrap(),
            Options::Run {
                backend: None,
                config_path: None,
                debug: false,
                command: os_args(&["sh", "-c", "waybar &"]),
                startup_cmd: Some("waybar &".into()),
                readiness_fd: Some(4),
            }
        );
    }

    #[test]
    fn parses_backend_debug_and_config_flags() {
        assert_eq!(
            parse_options_from(os_args(&["mango", "-d", "--native", "--", "alacritty"])).unwrap(),
            Options::Run {
                backend: Some(BackendKind::Native),
                config_path: None,
                debug: true,
                command: os_args(&["alacritty"]),
                startup_cmd: None,
                readiness_fd: None,
            }
        );
        assert_eq!(
            parse_options_from(os_args(&["mango", "-c", "/tmp/mango.conf", "--nested"])).unwrap(),
            Options::Run {
                backend: Some(BackendKind::Nested),
                config_path: Some(PathBuf::from("/tmp/mango.conf")),
                debug: false,
                command: Vec::new(),
                startup_cmd: None,
                readiness_fd: None,
            }
        );
        assert_eq!(
            parse_options_from(os_args(&["mango", "--config=/tmp/mango.toml", "-p"])).unwrap(),
            Options::CheckConfig {
                config_path: Some(PathBuf::from("/tmp/mango.toml")),
                debug: false,
            }
        );
    }

    #[test]
    fn rejects_conflicting_or_empty_separator_flags() {
        assert!(parse_options_from(os_args(&["mango", "--native", "--nested"])).is_err());
        assert!(parse_options_from(os_args(&["mango", "--"])).is_err());
        assert!(parse_options_from(os_args(&["mango", "--unknown"])).is_err());
        assert!(parse_options_from(os_args(&["mango", "-h", "--native"])).is_err());
        assert!(parse_options_from(os_args(&["mango", "-c"])).is_err());
        assert!(parse_options_from(os_args(&["mango", "-s"])).is_err());
        assert!(parse_options_from(os_args(&["mango", "-r", "2"])).is_err());
        assert!(parse_options_from(os_args(&["mango", "-p", "--nested"])).is_err());
    }
}

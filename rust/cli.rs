//! Command-line entry point shared by the `mango` and `mango-rust` binaries.

use std::{error::Error, ffi::OsString, io, process::ExitCode};

use tracing_subscriber::EnvFilter;

use crate::backend::{self, BackendKind};

#[derive(Debug, PartialEq, Eq)]
enum Options {
    Help,
    Version,
    Run {
        backend: Option<BackendKind>,
        debug: bool,
        command: Vec<OsString>,
    },
}

fn usage_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "usage: mango-rust [--help | --version | [-d|--debug] [--native | --nested] [-- PROGRAM [ARG ...]]]",
    )
}

fn parse_options_from(args: impl IntoIterator<Item = OsString>) -> io::Result<Options> {
    let mut iter = args.into_iter().skip(1);
    let mut backend = None;
    let mut debug = false;
    let mut saw_flag = false;
    let mut command = Vec::new();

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

    Ok(Options::Run {
        backend,
        debug,
        command,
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
                "Usage: mango-rust [--help | --version | [-d|--debug] [--native | --nested] [-- PROGRAM [ARG ...]]]"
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
        Options::Run {
            backend,
            debug,
            command,
        } => {
            init_logging(debug);
            backend::run(backend, &command)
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
                debug: false,
                command: Vec::new(),
            }
        );
        assert_eq!(
            parse_options_from(os_args(&["mango-rust", "--", "foot", "--title", "hi"])).unwrap(),
            Options::Run {
                backend: None,
                debug: false,
                command: os_args(&["foot", "--title", "hi"]),
            }
        );
    }

    #[test]
    fn parses_backend_and_debug_flags() {
        assert_eq!(
            parse_options_from(os_args(&["mango", "-d", "--native", "--", "alacritty"])).unwrap(),
            Options::Run {
                backend: Some(BackendKind::Native),
                debug: true,
                command: os_args(&["alacritty"]),
            }
        );
        assert_eq!(
            parse_options_from(os_args(&["mango", "--nested"])).unwrap(),
            Options::Run {
                backend: Some(BackendKind::Nested),
                debug: false,
                command: Vec::new(),
            }
        );
    }

    #[test]
    fn rejects_conflicting_or_empty_separator_flags() {
        assert!(parse_options_from(os_args(&["mango", "--native", "--nested"])).is_err());
        assert!(parse_options_from(os_args(&["mango", "--"])).is_err());
        assert!(parse_options_from(os_args(&["mango", "--unknown"])).is_err());
        assert!(parse_options_from(os_args(&["mango", "-h", "--native"])).is_err());
    }
}

//! Command-line entry point shared by the `mango` and `mango-rust` binaries.

use std::{error::Error, ffi::OsString, io, process::ExitCode};

use crate::nested;

enum Options {
    Help,
    Version,
    Run(Vec<OsString>),
}

fn parse_options() -> io::Result<Options> {
    let mut args = std::env::args_os().skip(1);
    let Some(first) = args.next() else {
        return Ok(Options::Run(Vec::new()));
    };
    match first.to_str() {
        Some("--help" | "-h") if args.len() == 0 => Ok(Options::Help),
        Some("--version" | "-V") if args.len() == 0 => Ok(Options::Version),
        Some("--") if args.len() > 0 => Ok(Options::Run(args.collect())),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: mango-rust [--help | --version | -- PROGRAM [ARG ...]]",
        )),
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    match parse_options()? {
        Options::Help => {
            println!("Usage: mango-rust [--help | --version | -- PROGRAM [ARG ...]]");
            println!("Run a nested Wayland compositor and optionally start a client.");
            Ok(())
        }
        Options::Version => {
            println!("mango-rust {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Options::Run(command) => nested::run(&command),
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

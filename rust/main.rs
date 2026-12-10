mod desktop;
mod input;
mod ipc;
mod layout;
mod nested;
mod protocols;
mod tags;

use std::{error::Error, ffi::OsString, io, process::ExitCode};

enum Options {
    Help,
    Version,
    Run(Vec<OsString>),
}

fn options() -> io::Result<Options> {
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
    match options()? {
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

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mango-rust: {error}");
            ExitCode::FAILURE
        }
    }
}

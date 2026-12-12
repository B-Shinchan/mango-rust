//! Upstream-compatible compositor executable (`mango`).

#![forbid(unsafe_code)]

fn main() -> std::process::ExitCode {
    mango_core::cli::main_entry()
}

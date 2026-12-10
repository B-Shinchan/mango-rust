//! Upstream-compatible compositor executable (`mango`).

fn main() -> std::process::ExitCode {
    mango_core::cli::main_entry()
}

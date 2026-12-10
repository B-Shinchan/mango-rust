//! Thread-safe configuration diagnostic log for `-p` validation and `mangonag` alerts.

use std::{
    fmt::Write as _,
    sync::{LazyLock, Mutex},
};

/// Diagnostic severity level recorded while parsing or validating config files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticLevel {
    Warning,
    Error,
}

/// Single diagnostic recorded during config parsing, expansion, or conflict checking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigDiagnostic {
    pub level: DiagnosticLevel,
    pub file: Option<String>,
    pub line: usize,
    pub raw_line: Option<String>,
    pub message: String,
}

/// Accumulated diagnostics produced during a single config load or reload pass.
#[derive(Clone, Debug, Default)]
pub struct ConfigErrorStore {
    entries: Vec<ConfigDiagnostic>,
}

impl ConfigErrorStore {
    /// Creates an empty diagnostic store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a diagnostic entry.
    pub fn push(&mut self, diagnostic: ConfigDiagnostic) {
        self.entries.push(diagnostic);
    }

    /// Records a parsing or validation error with optional source location.
    pub fn record_error(
        &mut self,
        file: Option<&str>,
        line: usize,
        raw_line: Option<&str>,
        message: impl Into<String>,
    ) {
        self.push(ConfigDiagnostic {
            level: DiagnosticLevel::Error,
            file: file.map(ToOwned::to_owned),
            line,
            raw_line: raw_line.map(ToOwned::to_owned),
            message: message.into(),
        });
    }

    /// Records a non-fatal configuration warning.
    pub fn record_warning(
        &mut self,
        file: Option<&str>,
        line: usize,
        raw_line: Option<&str>,
        message: impl Into<String>,
    ) {
        self.push(ConfigDiagnostic {
            level: DiagnosticLevel::Warning,
            file: file.map(ToOwned::to_owned),
            line,
            raw_line: raw_line.map(ToOwned::to_owned),
            message: message.into(),
        });
    }

    /// Clears all recorded entries.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Returns `true` if at least one error (or warning, when `include_warnings`) is present.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.level == DiagnosticLevel::Error)
    }

    /// Returns total diagnostic count.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when zero diagnostics are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns read-only slice of all diagnostics.
    #[must_use]
    pub fn entries(&self) -> &[ConfigDiagnostic] {
        &self.entries
    }

    /// Renders a plain detailed report suitable for `mangonag --detailed-message` and stderr.
    #[must_use]
    pub fn format_detailed_report(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            let tag = match entry.level {
                DiagnosticLevel::Error => "[ERROR]",
                DiagnosticLevel::Warning => "[WARN]",
            };
            let _ = writeln!(out, "{tag} {}", entry.message);
            if let Some(file) = &entry.file {
                if entry.line > 0 {
                    let _ = writeln!(out, "  at {file}:{}", entry.line);
                } else {
                    let _ = writeln!(out, "  at {file}");
                }
            }
            if let Some(raw) = &entry.raw_line {
                let _ = writeln!(out, "  -> {raw}");
            }
        }
        out
    }

    /// Renders the concise top-bar summary passed to `mangonag -m`.
    #[must_use]
    pub fn format_nag_summary(&self) -> String {
        let error_count = self
            .entries
            .iter()
            .filter(|e| e.level == DiagnosticLevel::Error)
            .count();
        let warn_count = self.entries.len().saturating_sub(error_count);
        match (error_count, warn_count) {
            (e, 0) => format!("Config has {e} error(s). Please check your configuration."),
            (0, w) => format!("Config has {w} warning(s). Please check your configuration."),
            (e, w) => {
                format!(
                    "Config has {e} error(s) and {w} warning(s). Please check your configuration."
                )
            }
        }
    }
}

/// Process-global diagnostic store synchronized with the active compositor instance.
pub static GLOBAL_ERROR_STORE: LazyLock<Mutex<ConfigErrorStore>> =
    LazyLock::new(|| Mutex::new(ConfigErrorStore::new()));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_errors_and_warnings_separately() {
        let mut store = ConfigErrorStore::new();
        assert!(!store.has_errors());
        store.record_warning(Some("a.conf"), 3, Some("k=v"), "duplicate binding");
        assert!(!store.has_errors());
        store.record_error(Some("a.conf"), 7, Some("bad=1"), "unknown keyword: bad");
        assert!(store.has_errors());
        assert!(
            store
                .format_nag_summary()
                .contains("1 error(s) and 1 warning(s)")
        );
        assert!(store.format_detailed_report().contains("at a.conf:7"));
    }
}

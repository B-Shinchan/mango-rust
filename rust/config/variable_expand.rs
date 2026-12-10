//! Recursive `$VAR` / `${VAR}` variable store and expander matching `src/config/variable_expand.c`.

use std::collections::{HashMap, HashSet};

use super::error_store::ConfigErrorStore;

const MAX_EXPANSION_DEPTH: usize = 32;

/// Config variable table populated by `var=name,value` / TOML `[var]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigVarTable {
    vars: HashMap<String, String>,
}

impl ConfigVarTable {
    /// Creates an empty variable table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates C identifier syntax `[A-Za-z_][A-Za-z0-9_]*`.
    #[must_use]
    pub fn is_valid_name(name: &str) -> bool {
        let mut chars = name.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        (first.is_ascii_alphabetic() || first == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    }

    /// Inserts or replaces a variable definition.
    pub fn set(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.vars.insert(name.into(), value.into());
    }

    /// Removes all variables.
    pub fn clear(&mut self) {
        self.vars.clear();
    }

    /// Looks up a config variable before checking process environment.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<String> {
        self.vars
            .get(name)
            .cloned()
            .or_else(|| std::env::var(name).ok())
    }

    /// Expands `$VAR`, `${VAR}`, and escaped `\$` with cycle and depth guards.
    pub fn expand(
        &self,
        input: &str,
        file: Option<&str>,
        line: usize,
        errors: &mut ConfigErrorStore,
    ) -> String {
        let mut visiting = HashSet::new();
        self.expand_recursive(input, 0, &mut visiting, file, line, errors)
    }

    fn expand_recursive(
        &self,
        input: &str,
        depth: usize,
        visiting: &mut HashSet<String>,
        file: Option<&str>,
        line: usize,
        errors: &mut ConfigErrorStore,
    ) -> String {
        if depth >= MAX_EXPANSION_DEPTH {
            errors.record_error(
                file,
                line,
                Some(input),
                "Config variable expansion exceeded maximum depth",
            );
            return input.to_owned();
        }

        let bytes = input.as_bytes();
        let mut out = String::with_capacity(input.len());
        let mut i = 0;

        while i < bytes.len() {
            if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1] == b'$' {
                out.push('$');
                i += 2;
                continue;
            }
            if bytes[i] != b'$' {
                let ch = input[i..].chars().next().expect("valid utf-8 boundary");
                out.push(ch);
                i += ch.len_utf8();
                continue;
            }

            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                if let Some(close_rel) = input[i + 2..].find('}') {
                    let var_name = &input[i + 2..i + 2 + close_rel];
                    if Self::is_valid_name(var_name) {
                        self.append_resolved_var(
                            var_name,
                            &format!("${{{var_name}}}"),
                            depth,
                            visiting,
                            file,
                            line,
                            input,
                            errors,
                            &mut out,
                        );
                        i += 2 + close_rel + 1;
                        continue;
                    }
                }
                out.push('$');
                i += 1;
                continue;
            }

            let rest = &input[i + 1..];
            let name_len = rest
                .char_indices()
                .take_while(|&(idx, c)| {
                    if idx == 0 {
                        c.is_ascii_alphabetic() || c == '_'
                    } else {
                        c.is_ascii_alphanumeric() || c == '_'
                    }
                })
                .last()
                .map_or(0, |(idx, c)| idx + c.len_utf8());

            if name_len > 0 {
                let var_name = &rest[..name_len];
                self.append_resolved_var(
                    var_name,
                    &format!("${var_name}"),
                    depth,
                    visiting,
                    file,
                    line,
                    input,
                    errors,
                    &mut out,
                );
                i += 1 + name_len;
            } else {
                out.push('$');
                i += 1;
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn append_resolved_var(
        &self,
        var_name: &str,
        literal: &str,
        depth: usize,
        visiting: &mut HashSet<String>,
        file: Option<&str>,
        line: usize,
        raw_line: &str,
        errors: &mut ConfigErrorStore,
        out: &mut String,
    ) {
        if !visiting.insert(var_name.to_owned()) {
            errors.record_error(
                file,
                line,
                Some(raw_line),
                format!("Circular config variable reference: ${var_name}"),
            );
            out.push_str(literal);
            return;
        }
        if let Some(val) = self.get(var_name) {
            let expanded = self.expand_recursive(&val, depth + 1, visiting, file, line, errors);
            out.push_str(&expanded);
        } else {
            out.push_str(literal);
        }
        visiting.remove(var_name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_nested_and_escaped_variables_and_detects_cycles() {
        let mut vars = ConfigVarTable::new();
        vars.set("mod", "SUPER");
        vars.set("combo", "${mod}+SHIFT");
        let mut errors = ConfigErrorStore::new();

        assert_eq!(
            vars.expand("$combo,Return,\\$mod", None, 1, &mut errors),
            "SUPER+SHIFT,Return,$mod"
        );
        assert!(!errors.has_errors());

        vars.set("a", "$b");
        vars.set("b", "$a");
        let cyclic = vars.expand("$a", Some("test.conf"), 4, &mut errors);
        assert_eq!(cyclic, "$a");
        assert!(errors.has_errors());
    }
}

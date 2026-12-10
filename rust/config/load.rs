//! Path resolution and parser implementations for `.conf` and `.toml` configuration files.

use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
};

use thiserror::Error;

use crate::{
    common::util::{expand_tilde, resolve_config_path},
    config::{
        ConfigSourceKind, MangoConfig, UnappliedOption,
        error_store::ConfigErrorStore,
        schema::{
            GlobalValueKind, TagRuleField, comma_list_allows_toml_array, is_bind_conf_key,
            lookup_global_option, parse_and_apply_global, parse_tag_rule_pairs, rule_defer_reason,
        },
        variable_expand::ConfigVarTable,
    },
};

const MAX_INCLUDE_DEPTH: usize = 16;
const SYSCONF_MANGO_DIR: &str = "/etc/mango";

/// Fatal configuration loading failure (unreadable explicit `-c` file or missing `-p` file).
#[derive(Debug, Error)]
pub enum ConfigLoadError {
    #[error("failed to read config file '{path}': {source}")]
    ReadFailed {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(
        "no configuration file found in XDG_CONFIG_HOME/HOME or {SYSCONF_MANGO_DIR}/config.{{conf,toml}}"
    )]
    NotFound,
}

/// Resolves the first existing default config path (`~/.config/mango/config.{conf,toml}`, then `/etc/mango/config.{conf,toml}`).
#[must_use]
pub fn resolve_default_config_path() -> Option<PathBuf> {
    let xdg_config_home = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let home = env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    resolve_default_config_path_with_roots(
        xdg_config_home.as_deref(),
        home.as_deref(),
        Path::new("/etc"),
    )
}

/// Testable helper resolving user config (`.conf` -> `.toml`) before system `<sysconf>/mango/config.{conf,toml}`.
#[must_use]
pub fn resolve_default_config_path_with_roots(
    xdg_config_home: Option<&Path>,
    home: Option<&Path>,
    sysconf_dir: &Path,
) -> Option<PathBuf> {
    let mut candidates = Vec::with_capacity(4);
    if let Some(user_base) = xdg_config_home
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join(".config")))
    {
        let user_dir = user_base.join("mango");
        candidates.push(user_dir.join("config.conf"));
        candidates.push(user_dir.join("config.toml"));
    }
    let sys_dir = sysconf_dir.join("mango");
    candidates.push(sys_dir.join("config.conf"));
    candidates.push(sys_dir.join("config.toml"));

    candidates.into_iter().find(|path| path.is_file())
}

/// Detects config format from file extension, falling back to leading `#`-comment-skipped `[` sniffing.
#[must_use]
pub fn detect_format(path: &Path, content: &str) -> ConfigSourceKind {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("toml") => ConfigSourceKind::Toml,
        Some(ext) if ext.eq_ignore_ascii_case("conf") => ConfigSourceKind::Conf,
        _ => {
            let mut rest = content.as_bytes();
            while let Some(&b) = rest.first() {
                if b == b'#' {
                    if let Some(nl) = rest.iter().position(|&c| c == b'\n') {
                        rest = &rest[nl + 1..];
                    } else {
                        return ConfigSourceKind::Conf;
                    }
                } else if b.is_ascii_whitespace() {
                    rest = &rest[1..];
                } else {
                    return if b == b'[' {
                        ConfigSourceKind::Toml
                    } else {
                        ConfigSourceKind::Conf
                    };
                }
            }
            ConfigSourceKind::Conf
        }
    }
}

pub(crate) fn load_config(
    explicit_path: Option<&Path>,
    require_file: bool,
) -> Result<MangoConfig, ConfigLoadError> {
    let resolved_path = match explicit_path {
        Some(path) => {
            let expanded = match path.to_str() {
                Some(raw) => expand_tilde(raw),
                None => path.to_path_buf(),
            };
            Some(expanded)
        }
        None => resolve_default_config_path(),
    };

    let Some(entry_path) = resolved_path else {
        if require_file {
            return Err(ConfigLoadError::NotFound);
        }
        return Ok(MangoConfig::default());
    };

    let mut state = LoadState::default();
    state.load_file(&entry_path, 0, explicit_path.is_some())?;

    let mut cfg = MangoConfig {
        source_path: Some(entry_path),
        loaded_files: state.loaded_files,
        layout: state.layout,
        tag_rules: state.tag_rules,
        vars: state.vars,
        errors: state.errors,
        unapplied_options: state.unapplied.into_values().collect(),
    };
    cfg.unapplied_options.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(cfg)
}

#[derive(Default)]
struct LoadState {
    loaded_files: Vec<PathBuf>,
    include_stack: HashSet<PathBuf>,
    layout: crate::config::LayoutConfig,
    tag_rules: Vec<crate::config::TagRuleConfig>,
    vars: ConfigVarTable,
    errors: ConfigErrorStore,
    unapplied: BTreeMap<String, UnappliedOption>,
}

impl LoadState {
    fn record_unapplied(
        &mut self,
        key: impl Into<String>,
        file: &Path,
        line: usize,
        reason: &'static str,
    ) {
        let key = key.into();
        self.unapplied
            .entry(key.clone())
            .and_modify(|entry| entry.count += 1)
            .or_insert_with(|| UnappliedOption {
                key,
                first_file: file.to_path_buf(),
                first_line: line,
                reason,
                count: 1,
            });
    }

    fn load_file(
        &mut self,
        path: &Path,
        depth: usize,
        fatal_if_missing: bool,
    ) -> Result<(), ConfigLoadError> {
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if !self.include_stack.insert(canonical.clone()) {
            return Err(ConfigLoadError::ReadFailed {
                path: path.to_path_buf(),
                source: std::io::Error::other("circular source include detected"),
            });
        }

        let content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(source) => {
                self.include_stack.remove(&canonical);
                if fatal_if_missing {
                    return Err(ConfigLoadError::ReadFailed {
                        path: path.to_path_buf(),
                        source,
                    });
                }
                return Ok(());
            }
        };

        self.loaded_files.push(path.to_path_buf());
        let format = detect_format(path, &content);
        match format {
            ConfigSourceKind::Conf => self.parse_conf_str(path, &content, depth),
            ConfigSourceKind::Toml => self.parse_toml_str(path, &content, depth),
        }

        self.include_stack.remove(&canonical);
        Ok(())
    }

    fn include_child(
        &mut self,
        parent_file: &Path,
        line: usize,
        raw_line: &str,
        raw_target: &str,
        optional: bool,
        depth: usize,
    ) {
        let file_str = parent_file.to_string_lossy();
        let key_name = if optional {
            "source_optional"
        } else {
            "source"
        };
        if depth >= MAX_INCLUDE_DEPTH {
            self.errors.record_error(
                Some(&file_str),
                line,
                Some(raw_line),
                format!("maximum include depth ({MAX_INCLUDE_DEPTH}) exceeded for '{key_name}'"),
            );
            return;
        }
        let expanded = self
            .vars
            .expand(raw_target.trim(), Some(&file_str), line, &mut self.errors);
        if expanded.is_empty() {
            self.errors.record_error(
                Some(&file_str),
                line,
                Some(raw_line),
                format!("empty path for key '{key_name}'"),
            );
            return;
        }
        let target = resolve_config_path(parent_file.parent(), &expanded);
        let canonical = fs::canonicalize(&target).unwrap_or_else(|_| target.clone());
        if self.include_stack.contains(&canonical) {
            self.errors.record_error(
                Some(&file_str),
                line,
                Some(raw_line),
                format!(
                    "circular config include '{}' under key '{key_name}'",
                    target.display()
                ),
            );
            return;
        }
        match fs::read_to_string(&target) {
            Ok(child_content) => {
                self.include_stack.insert(canonical.clone());
                self.loaded_files.push(target.clone());
                match detect_format(&target, &child_content) {
                    ConfigSourceKind::Conf => {
                        self.parse_conf_str(&target, &child_content, depth + 1)
                    }
                    ConfigSourceKind::Toml => {
                        self.parse_toml_str(&target, &child_content, depth + 1)
                    }
                }
                self.include_stack.remove(&canonical);
            }
            Err(err) if optional && err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                self.errors.record_error(
                    Some(&file_str),
                    line,
                    Some(raw_line),
                    format!(
                        "failed to load included file '{}' for key '{key_name}': {err}",
                        target.display()
                    ),
                );
            }
        }
    }

    fn parse_conf_str(&mut self, file: &Path, content: &str, depth: usize) {
        let file_str = file.to_string_lossy().into_owned();
        for (idx, raw_line) in content.lines().enumerate() {
            let line = idx + 1;
            let uncommented = remove_conf_comment(raw_line);
            let trimmed = uncommented.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((raw_key, raw_val)) = trimmed.split_once('=') else {
                self.errors.record_error(
                    Some(&file_str),
                    line,
                    Some(raw_line),
                    "syntax error: expected 'key=value' assignment",
                );
                continue;
            };
            let key = raw_key.trim();
            if key.is_empty() {
                self.errors.record_error(
                    Some(&file_str),
                    line,
                    Some(raw_line),
                    "syntax error: empty configuration key before '='",
                );
                continue;
            }
            let val = strip_outer_quotes(raw_val.trim());

            if key == "var" {
                self.apply_var_assignment(&file_str, line, raw_line, val);
                continue;
            }

            let expanded = self
                .vars
                .expand(val, Some(&file_str), line, &mut self.errors);
            self.apply_conf_option(file, &file_str, line, raw_line, key, &expanded, depth);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_conf_option(
        &mut self,
        file: &Path,
        file_str: &str,
        line: usize,
        raw_line: &str,
        key: &str,
        value: &str,
        depth: usize,
    ) {
        match key {
            "source" => {
                self.include_child(file, line, raw_line, value, false, depth);
            }
            "source_optional" => {
                self.include_child(file, line, raw_line, value, true, depth);
            }
            "tag_rule" => {
                let mut pairs = Vec::new();
                for token in value.split(',') {
                    let token = token.trim();
                    if token.is_empty() {
                        continue;
                    }
                    let Some((rk, rv)) = token.split_once(':') else {
                        self.errors.record_error(
                            Some(file_str),
                            line,
                            Some(raw_line),
                            format!("malformed tag_rule field '{token}' (expected key:value)"),
                        );
                        return;
                    };
                    pairs.push((rk.trim(), rv.trim()));
                }
                if pairs.is_empty() {
                    self.errors.record_error(
                        Some(file_str),
                        line,
                        Some(raw_line),
                        "empty rule definition for key 'tag_rule'",
                    );
                    return;
                }
                let fields: Vec<TagRuleField<'_>> = pairs
                    .iter()
                    .map(|&(key, value)| TagRuleField {
                        key,
                        value,
                        line,
                        raw_line,
                    })
                    .collect();
                if let Some((rule, deferred_notes)) =
                    parse_tag_rule_pairs(&fields, file_str, &mut self.errors)
                {
                    self.tag_rules.push(rule);
                    for note in deferred_notes {
                        self.record_unapplied(note.key, file, note.line, note.reason);
                    }
                }
            }
            rule_type if rule_defer_reason(rule_type).is_some() => {
                if value.trim().is_empty() {
                    self.errors.record_error(
                        Some(file_str),
                        line,
                        Some(raw_line),
                        format!("empty rule value for key '{rule_type}'"),
                    );
                } else if let Some(reason) = rule_defer_reason(rule_type) {
                    self.record_unapplied(rule_type, file, line, reason);
                }
            }
            bind_key if is_bind_conf_key(bind_key) => {
                if value.split(',').count() < 2 {
                    self.errors.record_error(
                        Some(file_str),
                        line,
                        Some(raw_line),
                        format!("malformed binding specification for key '{bind_key}'"),
                    );
                } else {
                    self.record_unapplied(
                        bind_key,
                        file,
                        line,
                        "configurable key/mouse/axis/gesture/switch bindings are pending",
                    );
                }
            }
            _ => {
                if let Some(spec) = lookup_global_option(key) {
                    if let Some(reason) = parse_and_apply_global(
                        &mut self.layout,
                        spec,
                        value,
                        file_str,
                        line,
                        raw_line,
                        &mut self.errors,
                    ) {
                        self.record_unapplied(spec.name, file, line, reason);
                    }
                } else {
                    self.errors.record_error(
                        Some(file_str),
                        line,
                        Some(raw_line),
                        format!("unknown configuration keyword '{key}'"),
                    );
                }
            }
        }
    }

    fn apply_var_assignment(&mut self, file: &str, line: usize, raw_line: &str, val: &str) {
        let Some((name, raw_var_val)) = val.split_once(',') else {
            self.errors.record_error(
                Some(file),
                line,
                Some(raw_line),
                "malformed 'var' entry (expected var=name,value)",
            );
            return;
        };
        let name = name.trim();
        if !ConfigVarTable::is_valid_name(name) {
            self.errors.record_error(
                Some(file),
                line,
                Some(raw_line),
                format!("invalid variable name '{name}' for key 'var'"),
            );
            return;
        }
        let expanded = self
            .vars
            .expand(raw_var_val.trim(), Some(file), line, &mut self.errors);
        self.vars.set(name, expanded);
    }

    fn parse_toml_str(&mut self, file: &Path, content: &str, depth: usize) {
        let file_str = file.to_string_lossy().into_owned();
        let line_index = LineIndex::new(content);
        let root: toml::Table = match toml::from_str(content) {
            Ok(table) => table,
            Err(err) => {
                let (line, raw_line) = err
                    .span()
                    .map(|span| line_index.line_and_text(span.start, content))
                    .unwrap_or((1, ""));
                self.errors.record_error(
                    Some(&file_str),
                    line,
                    (!raw_line.is_empty()).then_some(raw_line),
                    format!("TOML syntax error: {err}"),
                );
                return;
            }
        };

        let locator = TomlLocator::new(content);
        let mut ordered_sections: Vec<(usize, String, toml::Value)> = root
            .into_iter()
            .map(|(sec_name, sec_val)| {
                let line = locator.section_start_line(&sec_name);
                (line, sec_name, sec_val)
            })
            .collect();
        ordered_sections.sort_by_key(|(line, _, _)| *line);

        for (_, sec_name, sec_val) in ordered_sections {
            match sec_name.as_str() {
                "global" => {
                    let (sec_line, sec_raw) = locator.find_section_header(&sec_name, 0);
                    let toml::Value::Table(entries) = sec_val else {
                        self.errors.record_error(
                            Some(&file_str),
                            sec_line,
                            Some(sec_raw),
                            "TOML section '[global]' must be a table",
                        );
                        continue;
                    };
                    self.apply_toml_global(file, &file_str, &locator, entries, depth);
                }
                "var" => {
                    let (sec_line, sec_raw) = locator.find_section_header(&sec_name, 0);
                    let toml::Value::Table(entries) = sec_val else {
                        self.errors.record_error(
                            Some(&file_str),
                            sec_line,
                            Some(sec_raw),
                            "TOML section '[var]' must be a table",
                        );
                        continue;
                    };
                    self.apply_toml_vars(&file_str, &locator, entries);
                }
                "env" => {
                    let (sec_line, sec_raw) = locator.find_section_header(&sec_name, 0);
                    let toml::Value::Table(entries) = sec_val else {
                        self.errors.record_error(
                            Some(&file_str),
                            sec_line,
                            Some(sec_raw),
                            "TOML section '[env]' must be a table",
                        );
                        continue;
                    };
                    for (env_k, env_v) in entries {
                        let (line, raw_line) = locator.find_section_or_key("env", 0, &env_k);
                        match toml_scalar_string(env_v, false) {
                            Some(_) => self.record_unapplied(
                                "env",
                                file,
                                line,
                                "config exec/exec_once/env/reload runtime wiring is pending",
                            ),
                            None => self.errors.record_error(
                                Some(&file_str),
                                line,
                                Some(raw_line),
                                format!("non-scalar value for [env] key '{env_k}'"),
                            ),
                        }
                    }
                }
                "bind" | "keybind" | "mousebind" | "axisbind" | "gesturebind" | "switchbind" => {
                    self.walk_toml_bind_tree(
                        file,
                        &file_str,
                        &locator,
                        &sec_name,
                        std::slice::from_ref(&sec_name),
                        sec_val,
                    );
                }
                "rule" => {
                    let (sec_line, sec_raw) = locator.find_section_header(&sec_name, 0);
                    let toml::Value::Table(rules) = sec_val else {
                        self.errors.record_error(
                            Some(&file_str),
                            sec_line,
                            Some(sec_raw),
                            "TOML section '[rule]' must be a table",
                        );
                        continue;
                    };
                    for (rule_type, rule_val) in rules {
                        let sec_hint = format!("rule.{rule_type}");
                        let (rline, rraw) = locator.find_section_or_key(&sec_hint, 0, &rule_type);
                        self.apply_toml_rule_entries(
                            file, &file_str, &locator, &sec_hint, &rule_type, rline, rraw, rule_val,
                        );
                    }
                }
                rule_type if rule_type == "tag_rule" || rule_defer_reason(rule_type).is_some() => {
                    let (sec_line, sec_raw) = locator.find_section_header(&sec_name, 0);
                    self.apply_toml_rule_entries(
                        file, &file_str, &locator, &sec_name, &sec_name, sec_line, sec_raw, sec_val,
                    );
                }
                other if matches!(sec_val, toml::Value::Table(_)) => {
                    let (sec_line, sec_raw) = locator.find_section_header(other, 0);
                    self.errors.record_error(
                        Some(&file_str),
                        sec_line,
                        Some(sec_raw),
                        format!("unknown TOML section '[{other}]'"),
                    );
                }
                _ => {
                    let (line, raw_line) = locator.find_root_key(&sec_name);
                    self.apply_toml_entry(
                        file,
                        &file_str,
                        line,
                        raw_line,
                        &sec_name,
                        sec_val,
                        depth,
                        "TOML root",
                    );
                }
            }
        }
    }

    fn apply_toml_vars(&mut self, file_str: &str, locator: &TomlLocator<'_>, entries: toml::Table) {
        let mut ordered: Vec<(usize, &str, String, toml::Value)> = entries
            .into_iter()
            .map(|(name, v)| {
                let (line, raw_line) = locator.find_section_or_key("var", 0, &name);
                (line, raw_line, name, v)
            })
            .collect();
        ordered.sort_by_key(|(line, _, _, _)| *line);

        for (line, raw_line, name, v) in ordered {
            if !ConfigVarTable::is_valid_name(&name) {
                self.errors.record_error(
                    Some(file_str),
                    line,
                    Some(raw_line),
                    format!("invalid variable name '{name}' in [var]"),
                );
                continue;
            }
            let Some(scalar) = toml_scalar_string(v, false) else {
                self.errors.record_error(
                    Some(file_str),
                    line,
                    Some(raw_line),
                    format!("expected scalar value for variable '{name}' in [var]"),
                );
                continue;
            };
            let expanded = self
                .vars
                .expand(&scalar, Some(file_str), line, &mut self.errors);
            self.vars.set(&name, expanded);
        }
    }

    fn apply_toml_global(
        &mut self,
        file: &Path,
        file_str: &str,
        locator: &TomlLocator<'_>,
        entries: toml::Table,
        depth: usize,
    ) {
        let mut ordered: Vec<(usize, &str, String, toml::Value)> = entries
            .into_iter()
            .map(|(key, v)| {
                let (line, raw_line) = locator.find_section_or_key("global", 0, &key);
                (line, raw_line, key, v)
            })
            .collect();
        ordered.sort_by_key(|(line, _, _, _)| *line);

        for (line, raw_line, key, v) in ordered {
            self.apply_toml_entry(file, file_str, line, raw_line, &key, v, depth, "[global]");
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_toml_entry(
        &mut self,
        file: &Path,
        file_str: &str,
        line: usize,
        raw_line: &str,
        key: &str,
        v: toml::Value,
        depth: usize,
        ctx_label: &str,
    ) {
        match v {
            toml::Value::Table(_) => {
                self.errors.record_error(
                    Some(file_str),
                    line,
                    Some(raw_line),
                    format!("unexpected nested table for key '{key}' in {ctx_label}"),
                );
            }
            toml::Value::Array(items) => {
                if !comma_list_allows_toml_array(key) {
                    self.errors.record_error(
                        Some(file_str),
                        line,
                        Some(raw_line),
                        format!("unexpected array value for scalar key '{key}' in {ctx_label}"),
                    );
                    return;
                }
                let mut scalars = Vec::with_capacity(items.len());
                for item in items {
                    match toml_scalar_string(item, true) {
                        Some(s) => {
                            let exp = self.vars.expand(&s, Some(file_str), line, &mut self.errors);
                            scalars.push(exp);
                        }
                        None => {
                            self.errors.record_error(
                                Some(file_str),
                                line,
                                Some(raw_line),
                                format!("array element must be scalar for key '{key}'"),
                            );
                            return;
                        }
                    }
                }
                if matches!(key, "source" | "source_optional" | "exec" | "exec_once") {
                    for elem in scalars {
                        self.apply_conf_option(file, file_str, line, raw_line, key, &elem, depth);
                    }
                } else {
                    let joined = scalars.join(",");
                    self.apply_conf_option(file, file_str, line, raw_line, key, &joined, depth);
                }
            }
            other => {
                let is_color = lookup_global_option(key)
                    .is_some_and(|spec| spec.value_kind == GlobalValueKind::Color);
                let scalar = match (&other, is_color) {
                    (toml::Value::Integer(n), true) => {
                        u32::try_from(*n).ok().map(|u| format!("0x{u:08x}"))
                    }
                    _ => None,
                }
                .or_else(|| toml_scalar_string(other, true));
                let Some(scalar) = scalar else {
                    unreachable!("tables and arrays handled above");
                };
                if key == "var" {
                    self.apply_var_assignment(file_str, line, raw_line, &scalar);
                } else {
                    let expanded =
                        self.vars
                            .expand(&scalar, Some(file_str), line, &mut self.errors);
                    self.apply_conf_option(file, file_str, line, raw_line, key, &expanded, depth);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_toml_rule_entries(
        &mut self,
        file: &Path,
        file_str: &str,
        locator: &TomlLocator<'_>,
        sec_hint: &str,
        rule_type: &str,
        fallback_line: usize,
        fallback_raw: &str,
        val: toml::Value,
    ) {
        if rule_type != "tag_rule" && rule_defer_reason(rule_type).is_none() {
            self.errors.record_error(
                Some(file_str),
                fallback_line,
                Some(fallback_raw),
                format!("unknown TOML rule type '{rule_type}'"),
            );
            return;
        }

        let tables: Vec<toml::Value> = match val {
            toml::Value::Array(items) => items,
            single @ toml::Value::Table(_) => vec![single],
            _ => {
                self.errors.record_error(
                    Some(file_str),
                    fallback_line,
                    Some(fallback_raw),
                    format!("TOML section '[[{sec_hint}]]' must contain table entries"),
                );
                return;
            }
        };

        for (occ, entry) in tables.into_iter().enumerate() {
            let (entry_line, entry_raw) = locator.find_section_header(sec_hint, occ);
            let toml::Value::Table(pairs) = entry else {
                self.errors.record_error(
                    Some(file_str),
                    entry_line,
                    Some(entry_raw),
                    format!("rule item in '[[{sec_hint}]]' must be a table"),
                );
                continue;
            };
            if rule_type == "tag_rule" {
                self.apply_toml_tag_rule(
                    file, file_str, locator, sec_hint, occ, entry_line, entry_raw, pairs,
                );
            } else if let Some(reason) = rule_defer_reason(rule_type) {
                self.record_unapplied(rule_type, file, entry_line, reason);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_toml_tag_rule(
        &mut self,
        file: &Path,
        file_str: &str,
        locator: &TomlLocator<'_>,
        sec_hint: &str,
        occ: usize,
        entry_line: usize,
        entry_raw: &str,
        pairs: toml::Table,
    ) {
        let mut owned: Vec<(String, String, usize, &str)> = Vec::with_capacity(pairs.len());
        for (key, v) in pairs {
            let (line, raw) = locator.find_section_or_key(sec_hint, occ, &key);
            let Some(scalar) = toml_scalar_string(v, true) else {
                self.errors.record_error(
                    Some(file_str),
                    line,
                    Some(raw),
                    format!("expected scalar value for 'tag_rule.{key}'"),
                );
                return;
            };
            let expanded = self
                .vars
                .expand(&scalar, Some(file_str), line, &mut self.errors);
            owned.push((key, expanded, line, raw));
        }
        if owned.is_empty() {
            self.errors.record_error(
                Some(file_str),
                entry_line,
                Some(entry_raw),
                "empty table in '[[rule.tag_rule]]'",
            );
            return;
        }
        let fields: Vec<TagRuleField<'_>> = owned
            .iter()
            .map(|(k, v, line, raw)| TagRuleField {
                key: k.as_str(),
                value: v.as_str(),
                line: *line,
                raw_line: raw,
            })
            .collect();
        if let Some((rule, deferred_notes)) =
            parse_tag_rule_pairs(&fields, file_str, &mut self.errors)
        {
            self.tag_rules.push(rule);
            for note in deferred_notes {
                self.record_unapplied(note.key, file, note.line, note.reason);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_toml_bind_tree(
        &mut self,
        file: &Path,
        file_str: &str,
        locator: &TomlLocator<'_>,
        bindtype: &str,
        path_segments: &[String],
        node: toml::Value,
    ) {
        let sec_name = path_segments.join(".");
        let (sec_line, sec_raw) = locator.find_section_header(&sec_name, 0);
        let toml::Value::Table(entries) = node else {
            self.errors.record_error(
                Some(file_str),
                sec_line,
                Some(sec_raw),
                format!("TOML section '[{sec_name}]' must be a table"),
            );
            return;
        };
        for (key, v) in entries {
            let (kline, kraw) = locator.find_section_or_key(&sec_name, 0, &key);
            match v {
                toml::Value::Table(sub) => {
                    let mut next_segments = path_segments.to_vec();
                    next_segments.push(key);
                    if next_segments.len() >= 3 {
                        let flag = next_segments.last().expect("non-empty segments");
                        if toml_bind_flag_char(flag).is_none() {
                            self.errors.record_error(
                                Some(file_str),
                                kline,
                                Some(kraw),
                                format!("unknown TOML bind flag '{flag}' under '[{bindtype}]'"),
                            );
                            continue;
                        }
                    }
                    self.walk_toml_bind_tree(
                        file,
                        file_str,
                        locator,
                        bindtype,
                        &next_segments,
                        toml::Value::Table(sub),
                    );
                }
                leaf => {
                    if path_segments.len() < 2 {
                        self.errors.record_error(
                            Some(file_str),
                            kline,
                            Some(kraw),
                            format!(
                                "bind keymode is required for '{bindtype}', e.g. [{bindtype}.default]"
                            ),
                        );
                        continue;
                    }
                    let ok = match leaf {
                        toml::Value::Array(items) => items
                            .into_iter()
                            .all(|item| toml_scalar_string(item, true).is_some()),
                        scalar => toml_scalar_string(scalar, true).is_some(),
                    };
                    if ok {
                        self.record_unapplied(
                            bindtype,
                            file,
                            kline,
                            "configurable key/mouse/axis/gesture/switch bindings are pending",
                        );
                    } else {
                        self.errors.record_error(
                            Some(file_str),
                            kline,
                            Some(kraw),
                            format!(
                                "invalid action value for binding '{key}' under '[{sec_name}]'"
                            ),
                        );
                    }
                }
            }
        }
    }
}

fn toml_bind_flag_char(name: &str) -> Option<char> {
    match name {
        "sym" => Some('s'),
        "lock" => Some('l'),
        "release" => Some('r'),
        "pass" => Some('p'),
        "conflict" => Some('c'),
        "norepeat" => Some('n'),
        _ => None,
    }
}

fn remove_conf_comment(raw: &str) -> &str {
    let bytes = raw.as_bytes();
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
                continue;
            }
            if q == b'"' && b == b'\\' {
                escaped = true;
                continue;
            }
            if b == q {
                quote = None;
            }
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'#' && (idx == 0 || bytes[idx - 1].is_ascii_whitespace()) {
            return &raw[..idx];
        }
    }
    raw
}

fn strip_outer_quotes(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    fn new(src: &str) -> Self {
        let mut starts = vec![0];
        for (idx, b) in src.bytes().enumerate() {
            if b == b'\n' {
                starts.push(idx + 1);
            }
        }
        Self { starts }
    }

    fn line_and_text<'a>(&self, byte_offset: usize, src: &'a str) -> (usize, &'a str) {
        let idx = match self.starts.binary_search(&byte_offset) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let start = self.starts.get(idx).copied().unwrap_or(0);
        let end = self
            .starts
            .get(idx + 1)
            .copied()
            .unwrap_or(src.len())
            .min(src.len());
        let line_slice = src[start..end].trim_end_matches(['\r', '\n']);
        (idx + 1, line_slice)
    }
}

struct TomlLocator<'a> {
    lines: Vec<&'a str>,
    sections: Vec<(String, usize, usize)>,
    keys: Vec<(String, usize, String, usize)>,
}

impl<'a> TomlLocator<'a> {
    fn new(src: &'a str) -> Self {
        let mut lines = Vec::new();
        let mut sections = Vec::new();
        let mut keys = Vec::new();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut cur_section = String::new();
        let mut cur_occ = 0usize;

        for (idx, raw) in src.lines().enumerate() {
            let line_no = idx + 1;
            lines.push(raw.trim_end_matches('\r'));
            let clean = strip_toml_comment(raw).trim();
            if clean.is_empty() {
                continue;
            }
            if clean.starts_with("[[") && clean.ends_with("]]") {
                let name = clean[2..clean.len() - 2].trim().to_owned();
                let occ = counts.entry(name.clone()).or_insert(0);
                cur_occ = *occ;
                *occ += 1;
                cur_section = name.clone();
                sections.push((name, cur_occ, line_no));
            } else if clean.starts_with('[') && clean.ends_with(']') {
                let name = clean[1..clean.len() - 1].trim().to_owned();
                let occ = counts.entry(name.clone()).or_insert(0);
                cur_occ = *occ;
                *occ += 1;
                cur_section = name.clone();
                sections.push((name, cur_occ, line_no));
            } else if let Some((k, _)) = clean.split_once('=') {
                let key = strip_outer_quotes(k.trim()).to_owned();
                keys.push((cur_section.clone(), cur_occ, key, line_no));
            }
        }
        Self {
            lines,
            sections,
            keys,
        }
    }

    fn raw_line(&self, line_no: usize) -> &str {
        self.lines
            .get(line_no.saturating_sub(1))
            .copied()
            .unwrap_or("")
    }

    fn section_start_line(&self, prefix: &str) -> usize {
        if let Some((_, _, _, line)) = self
            .keys
            .iter()
            .find(|(sec, idx, k, _)| sec.is_empty() && *idx == 0 && k == prefix)
        {
            return *line;
        }
        self.sections
            .iter()
            .filter(|(sec, _, _)| sec == prefix || sec.starts_with(&format!("{prefix}.")))
            .map(|(_, _, line)| *line)
            .min()
            .unwrap_or(1)
    }

    fn find_root_key(&self, key: &str) -> (usize, &str) {
        self.find_section_or_key("", 0, key)
    }

    fn find_section_header(&self, section: &str, occ: usize) -> (usize, &str) {
        if let Some((_, _, line_no)) = self
            .sections
            .iter()
            .find(|(sec, idx, _)| sec == section && *idx == occ)
        {
            (*line_no, self.raw_line(*line_no))
        } else {
            (1, self.raw_line(1))
        }
    }

    fn find_section_or_key(&self, section: &str, occ: usize, key: &str) -> (usize, &str) {
        if let Some((_, _, _, line_no)) = self
            .keys
            .iter()
            .find(|(sec, idx, k, _)| sec == section && *idx == occ && k == key)
        {
            return (*line_no, self.raw_line(*line_no));
        }
        self.find_section_header(section, occ)
    }
}

fn strip_toml_comment(raw: &str) -> &str {
    let bytes = raw.as_bytes();
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
                continue;
            }
            if q == b'"' && b == b'\\' {
                escaped = true;
                continue;
            }
            if b == q {
                quote = None;
            }
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'#' {
            return &raw[..idx];
        }
    }
    raw
}

fn toml_scalar_string(val: toml::Value, map_bool: bool) -> Option<String> {
    match val {
        toml::Value::String(s) => Some(s),
        toml::Value::Datetime(dt) => Some(dt.to_string()),
        toml::Value::Integer(i) => Some(i.to_string()),
        toml::Value::Float(f) => Some(f.to_string()),
        toml::Value::Boolean(b) => Some(if map_bool {
            if b { "1" } else { "0" }.to_owned()
        } else {
            b.to_string()
        }),
        toml::Value::Array(_) | toml::Value::Table(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::layout::Layout;

    use super::*;

    fn shipped_asset(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join(name)
    }

    #[test]
    fn resolves_default_config_in_upstream_conf_then_toml_order() {
        let root = tempfile::tempdir().unwrap();
        let xdg = root.path().join("xdg");
        let home = root.path().join("home");
        let sysconf = root.path().join("etc");

        let sys_toml = sysconf.join("mango/config.toml");
        let sys_conf = sysconf.join("mango/config.conf");
        let user_toml = xdg.join("mango/config.toml");
        let user_conf = xdg.join("mango/config.conf");
        let home_conf = home.join(".config/mango/config.conf");

        fs::create_dir_all(sys_toml.parent().unwrap()).unwrap();
        fs::create_dir_all(user_conf.parent().unwrap()).unwrap();
        fs::create_dir_all(home_conf.parent().unwrap()).unwrap();

        assert_eq!(
            resolve_default_config_path_with_roots(Some(&xdg), Some(&home), &sysconf),
            None
        );

        fs::write(&sys_toml, "[global]\n").unwrap();
        assert_eq!(
            resolve_default_config_path_with_roots(Some(&xdg), Some(&home), &sysconf),
            Some(sys_toml)
        );

        fs::write(&sys_conf, "gap_inner_horizontal=5\n").unwrap();
        assert_eq!(
            resolve_default_config_path_with_roots(Some(&xdg), Some(&home), &sysconf),
            Some(sys_conf)
        );

        fs::write(&user_toml, "[global]\n").unwrap();
        assert_eq!(
            resolve_default_config_path_with_roots(Some(&xdg), Some(&home), &sysconf),
            Some(user_toml)
        );

        fs::write(&user_conf, "gap_inner_horizontal=5\n").unwrap();
        assert_eq!(
            resolve_default_config_path_with_roots(Some(&xdg), Some(&home), &sysconf),
            Some(user_conf)
        );

        // Falls back to $HOME/.config when XDG_CONFIG_HOME is unset.
        fs::write(&home_conf, "gap_inner_horizontal=5\n").unwrap();
        assert_eq!(
            resolve_default_config_path_with_roots(None, Some(&home), &sysconf),
            Some(home_conf)
        );
    }

    #[test]
    fn shipped_conf_and_toml_configs_parse_cleanly_with_identical_layout_defaults() {
        let conf = MangoConfig::load_for_check(Some(&shipped_asset("config.conf"))).unwrap();
        let toml_cfg = MangoConfig::load_for_check(Some(&shipped_asset("config.toml"))).unwrap();

        assert!(
            !conf.errors.has_errors(),
            "shipped config.conf errors:\n{}",
            conf.errors.format_detailed_report()
        );
        assert!(
            !toml_cfg.errors.has_errors(),
            "shipped config.toml errors:\n{}",
            toml_cfg.errors.format_detailed_report()
        );

        assert_eq!(conf.layout, toml_cfg.layout);
        assert_eq!(
            conf.layout,
            crate::config::LayoutConfig {
                scroller_default_proportion: 0.8,
                scroller_proportion_preset: vec![0.5, 0.8, 1.0],
                ..crate::config::LayoutConfig::default()
            }
        );
        for tag in 1..=9 {
            assert_eq!(
                conf.resolve_tag_settings(tag, None),
                toml_cfg.resolve_tag_settings(tag, None)
            );
            assert_eq!(conf.resolve_tag_settings(tag, None).layout, Layout::Tile);
        }

        let summary = conf
            .format_unapplied_summary()
            .expect("shipped configs contain unapplied options");
        assert!(summary.contains("blur"));
        assert!(summary.contains("animations"));
        let toml_summary = toml_cfg
            .format_unapplied_summary()
            .expect("shipped toml contains unapplied options");
        assert!(toml_summary.contains("blur"));
    }

    #[test]
    fn custom_conf_and_toml_produce_identical_layout_and_geometry_changes() {
        let dir = tempfile::tempdir().unwrap();
        let included_conf = dir.path().join("inc.conf");
        fs::write(&included_conf, "smart_gaps=true\n").unwrap();

        let main_conf = dir.path().join("config.conf");
        fs::write(
            &main_conf,
            "\
# Conf parity test
var=outer_h,32
gap_inner_horizontal=18
gap_inner_vertical=12
gap_outer_horizontal=$outer_h
gap_outer_vertical=24
default_master_factor=0.65
default_master_count=2
monocle_no_gap=1
source=./inc.conf
tag_rule=id:1,layout_name:tile
tag_rule=id:2,layout_name:monocle
tag_rule=id:3,layout_name:right_tile,master_count:1,master_factor:0.7
",
        )
        .unwrap();

        let main_toml = dir.path().join("config.toml");
        fs::write(
            &main_toml,
            "\
[var]
outer_h = 32

[global]
gap_inner_horizontal = 18
gap_inner_vertical = 12
gap_outer_horizontal = \"$outer_h\"
gap_outer_vertical = 24
smart_gaps = true
default_master_factor = 0.65
default_master_count = 2
monocle_no_gap = true

[[rule.tag_rule]]
id = 1
layout_name = \"tile\"

[[rule.tag_rule]]
id = 2
layout_name = \"monocle\"

[[rule.tag_rule]]
id = 3
layout_name = \"right_tile\"
master_count = 1
master_factor = 0.7
",
        )
        .unwrap();

        let c_cfg = MangoConfig::load(Some(&main_conf)).unwrap();
        let t_cfg = MangoConfig::load(Some(&main_toml)).unwrap();
        assert!(
            !c_cfg.errors.has_errors(),
            "{}",
            c_cfg.errors.format_detailed_report()
        );
        assert!(
            !t_cfg.errors.has_errors(),
            "{}",
            t_cfg.errors.format_detailed_report()
        );
        assert_eq!(c_cfg.layout, t_cfg.layout);

        for tag in 1..=9 {
            assert_eq!(
                c_cfg.resolve_tag_settings(tag, None),
                t_cfg.resolve_tag_settings(tag, None)
            );
        }

        let tag1 = c_cfg.resolve_tag_settings(1, None);
        assert_eq!(tag1.layout, Layout::Tile);
        assert_eq!(tag1.master_count, 2);
        assert!((tag1.master_factor - 0.65).abs() < 1e-6);

        let tag2 = t_cfg.resolve_tag_settings(2, None);
        assert_eq!(tag2.layout, Layout::Monocle);

        let tag3 = t_cfg.resolve_tag_settings(3, None);
        assert_eq!(tag3.layout, Layout::RightTile);
        assert_eq!(tag3.master_count, 1);

        let custom_tiles = tag1
            .layout
            .arrange_with_config((1280, 800).into(), 3, &c_cfg.layout);
        let default_tiles = Layout::Tile.arrange((1280, 800).into(), 3);
        assert_ne!(custom_tiles, default_tiles);
        // 2 masters stacked on the left, 1 stack window on the right:
        assert_eq!(custom_tiles[0].loc, (32, 24).into());
        assert_eq!(custom_tiles[1].loc.x, 32);
        assert_eq!(custom_tiles[2].loc.y, 24);
        assert!(custom_tiles[2].loc.x > custom_tiles[0].loc.x);
    }

    #[test]
    fn reports_invalid_values_and_out_of_range_errors_with_file_line_and_key() {
        let dir = tempfile::tempdir().unwrap();
        let bad_conf = dir.path().join("bad.conf");
        fs::write(
            &bad_conf,
            "\
gap_inner_horizontal=notanint
gap_outer_vertical=-5
default_master_factor=1.5
tag_rule=id:1,layout_name:bogus_layout
unknown_option=42
missing_equals_line
",
        )
        .unwrap();

        let res = MangoConfig::load_for_check(Some(&bad_conf)).unwrap();
        assert!(res.errors.has_errors());
        let report = res.errors.format_detailed_report();
        let path_str = bad_conf.to_string_lossy();
        assert!(report.contains(&format!("{path_str}:1")));
        assert!(report.contains("gap_inner_horizontal"));
        assert!(report.contains(&format!("{path_str}:2")));
        assert!(report.contains("gap_outer_vertical"));
        assert!(report.contains(&format!("{path_str}:3")));
        assert!(report.contains("default_master_factor"));
        assert!(report.contains(&format!("{path_str}:4")));
        assert!(report.contains("tag_rule.layout_name"));
        assert!(report.contains(&format!("{path_str}:5")));
        assert!(report.contains("unknown_option"));
        assert!(report.contains(&format!("{path_str}:6")));

        let bad_toml = dir.path().join("bad.toml");
        fs::write(
            &bad_toml,
            "\
[global]
gap_inner_horizontal = \"abc\"
smart_gaps = \"maybe\"

[[rule.tag_rule]]
id = 99
layout_name = \"tile\"
",
        )
        .unwrap();
        let tres = MangoConfig::load_for_check(Some(&bad_toml)).unwrap();
        assert!(tres.errors.has_errors());
        let treport = tres.errors.format_detailed_report();
        let tpath_str = bad_toml.to_string_lossy();
        assert!(treport.contains(&format!("{tpath_str}:2")));
        assert!(treport.contains("gap_inner_horizontal"));
        assert!(treport.contains(&format!("{tpath_str}:3")));
        assert!(treport.contains("smart_gaps"));
        assert!(treport.contains(&format!("{tpath_str}:6")));
        assert!(treport.contains("tag_rule.id"));
    }

    #[test]
    fn explicit_missing_file_returns_error_and_default_search_without_files_uses_defaults() {
        let err = MangoConfig::load(Some(Path::new("/nonexistent/mango/config.conf"))).unwrap_err();
        assert!(err.to_string().contains("/nonexistent/mango/config.conf"));

        // Non-layout options (e.g. window_rule) are valid upstream syntax tracked as unapplied without error.
        let dir = tempfile::tempdir().unwrap();
        let deferred_conf = dir.path().join("deferred.conf");
        fs::write(&deferred_conf, "tag_rule=id:1,no_hide:1\n").unwrap();
        let loaded = MangoConfig::load_for_check(Some(&deferred_conf)).unwrap();
        assert!(!loaded.errors.has_errors());
        assert_eq!(loaded.resolve_tag_settings(1, None).layout, Layout::Tile);
        assert!(
            loaded
                .unapplied_options
                .iter()
                .any(|item| item.key.contains("no_hide"))
        );
    }

    #[test]
    fn toml_root_keys_before_global_apply_and_preserve_override_order() {
        let dir = tempfile::tempdir().unwrap();
        let root_only = dir.path().join("root.toml");
        fs::write(
            &root_only,
            "\
gap_outer_horizontal = 40

[global]
gap_inner_horizontal = 16
",
        )
        .unwrap();
        let loaded = MangoConfig::load(Some(&root_only)).unwrap();
        assert!(!loaded.errors.has_errors());
        assert_eq!(loaded.layout.gap_outer_horizontal, 40);
        assert_eq!(loaded.layout.gap_inner_horizontal, 16);

        let override_toml = dir.path().join("override.toml");
        let child_toml = dir.path().join("child.toml");
        fs::write(
            &child_toml,
            "\
[global]
gap_outer_horizontal = 32
gap_inner_horizontal = 14
",
        )
        .unwrap();
        fs::write(
            &override_toml,
            "\
gap_outer_horizontal = 40
gap_outer_vertical = 18

[global]
gap_outer_horizontal = 22
source = \"./child.toml\"
gap_outer_vertical = 36
",
        )
        .unwrap();
        let over = MangoConfig::load(Some(&override_toml)).unwrap();
        assert!(!over.errors.has_errors());
        // Line order: root outer_h=40 -> [global] outer_h=22 -> child outer_h=32;
        // outer_v=18 -> [global] outer_v=36 (line after child include stays 36).
        assert_eq!(over.layout.gap_outer_horizontal, 32);
        assert_eq!(over.layout.gap_inner_horizontal, 14);
        assert_eq!(over.layout.gap_outer_vertical, 36);
    }

    #[test]
    fn extensionless_config_with_leading_comments_detects_toml_and_applies() {
        let dir = tempfile::tempdir().unwrap();
        let extless = dir.path().join("mango-config");
        let content = "\
# leading comment
   # indented comment

[global]
gap_outer_horizontal = 40
gap_inner_horizontal = 12
";
        fs::write(&extless, content).unwrap();
        assert_eq!(detect_format(&extless, content), ConfigSourceKind::Toml);

        let loaded = MangoConfig::load(Some(&extless)).unwrap();
        assert!(!loaded.errors.has_errors());
        assert_eq!(loaded.layout.gap_outer_horizontal, 40);
        assert_eq!(loaded.layout.gap_inner_horizontal, 12);

        let crlf_content = "# crlf comment\r\n[global]\r\ngap_outer_horizontal = 44\r\n";
        assert_eq!(
            detect_format(Path::new("noext"), crlf_content),
            ConfigSourceKind::Toml
        );
        let conf_content = "# comment\ngap_outer_horizontal=40\n";
        assert_eq!(
            detect_format(Path::new("noext"), conf_content),
            ConfigSourceKind::Conf
        );
    }

    #[test]
    fn conf_include_override_order_and_tag_zero_match_upstream_syntax() {
        let dir = tempfile::tempdir().unwrap();
        let child = dir.path().join("child.conf");
        let main_conf = dir.path().join("main.conf");
        fs::write(&child, "gap_outer_horizontal=34\ngap_inner_horizontal=18\n").unwrap();
        fs::write(
            &main_conf,
            "\
gap_outer_horizontal=40
source=./child.conf
gap_inner_horizontal=8
tag_rule=id:0,layout_name:tile
",
        )
        .unwrap();
        let loaded = MangoConfig::load(Some(&main_conf)).unwrap();
        assert!(!loaded.errors.has_errors());
        assert_eq!(loaded.layout.gap_outer_horizontal, 34);
        assert_eq!(loaded.layout.gap_inner_horizontal, 8);
        assert!(
            loaded
                .unapplied_options
                .iter()
                .any(|item| item.key == "tag_rule.id(0)")
        );
    }

    #[test]
    fn conf_and_toml_enable_layout_rules_for_the_highest_tag() {
        let dir = tempfile::tempdir().unwrap();
        let conf = dir.path().join("tags.conf");
        let toml = dir.path().join("tags.toml");
        fs::write(&conf, "tag_num=31\ntag_rule=id:31,layout_name:monocle\n").unwrap();
        fs::write(
            &toml,
            "[global]\ntag_num=31\n[[rule.tag_rule]]\nid=31\nlayout_name=\"monocle\"\n",
        )
        .unwrap();

        for path in [conf, toml] {
            let loaded = MangoConfig::load(Some(&path)).unwrap();
            assert!(!loaded.errors.has_errors());
            assert_eq!(loaded.layout.tag_count, 31);
            assert_eq!(
                loaded.resolve_tag_settings(31, None).layout,
                Layout::Monocle
            );
        }
    }

    #[test]
    fn dwindle_options_and_tag_rule_apply_identically_in_conf_and_toml() {
        let dir = tempfile::tempdir().unwrap();
        let conf_path = dir.path().join("dwindle.conf");
        let toml_path = dir.path().join("dwindle.toml");

        fs::write(
            &conf_path,
            "\
dwindle_vertical_split=2
dwindle_horizontal_split=0
dwindle_preserve_split=1
dwindle_smart_split=1
dwindle_drop_simple_split=0
dwindle_manual_split=1
dwindle_split_ratio=0.65
tag_rule=id:1,layout_name:dwindle
",
        )
        .unwrap();

        fs::write(
            &toml_path,
            "\
[global]
dwindle_vertical_split = 2
dwindle_horizontal_split = 0
dwindle_preserve_split = 1
dwindle_smart_split = 1
dwindle_drop_simple_split = 0
dwindle_manual_split = 1
dwindle_split_ratio = 0.65

[[rule.tag_rule]]
id = 1
layout_name = \"dwindle\"
",
        )
        .unwrap();

        let conf_cfg = MangoConfig::load(Some(&conf_path)).unwrap();
        let toml_cfg = MangoConfig::load(Some(&toml_path)).unwrap();
        assert!(!conf_cfg.errors.has_errors());
        assert!(!toml_cfg.errors.has_errors());
        assert_eq!(conf_cfg.layout, toml_cfg.layout);
        assert!(conf_cfg.unapplied_options.is_empty());
        assert!(toml_cfg.unapplied_options.is_empty());
        assert_eq!(conf_cfg.layout.dwindle_vertical_split, 2);
        assert_eq!(conf_cfg.layout.dwindle_horizontal_split, 0);
        assert!(conf_cfg.layout.dwindle_preserve_split);
        assert!(conf_cfg.layout.dwindle_smart_split);
        assert!(!conf_cfg.layout.dwindle_drop_simple_split);
        assert!(conf_cfg.layout.dwindle_manual_split);
        assert!((conf_cfg.layout.dwindle_split_ratio - 0.65).abs() < 1e-6);
        assert_eq!(
            conf_cfg.resolve_tag_settings(1, None).layout,
            Layout::Dwindle
        );
        assert_eq!(
            toml_cfg.resolve_tag_settings(1, None).layout,
            Layout::Dwindle
        );

        let bad_dwindle = dir.path().join("bad-dwindle.conf");
        fs::write(
            &bad_dwindle,
            "\
dwindle_split_ratio=1.5
dwindle_horizontal_split=3
",
        )
        .unwrap();
        let bad = MangoConfig::load_for_check(Some(&bad_dwindle)).unwrap();
        assert!(bad.errors.has_errors());
        let report = bad.errors.format_detailed_report();
        assert!(report.contains("dwindle_split_ratio"));
        assert!(report.contains("dwindle_horizontal_split"));
    }

    #[test]
    fn scroller_options_and_tag_rule_apply_identically_in_conf_and_toml() {
        let dir = tempfile::tempdir().unwrap();
        let conf_path = dir.path().join("scroller.conf");
        let toml_path = dir.path().join("scroller.toml");

        fs::write(
            &conf_path,
            "\
scroller_structs=24
scroller_default_proportion=0.6
scroller_default_proportion_single=0.8
scroller_ignore_proportion_single=0
scroller_focus_center=1
scroller_prefer_center=1
scroller_prefer_overspread=0
scroller_proportion_preset=0.5,0.8,1.0
edge_scroller_pointer_focus=0
edge_scroller_focus_allow_speed=12.5
tag_rule=id:1,layout_name:scroller,scroller_default_proportion:0.65,scroller_default_proportion_single:0.85,scroller_ignore_proportion_single:0
tag_rule=id:2,layout_name:vertical_scroller
",
        )
        .unwrap();

        fs::write(
            &toml_path,
            "\
[global]
scroller_structs = 24
scroller_default_proportion = 0.6
scroller_default_proportion_single = 0.8
scroller_ignore_proportion_single = 0
scroller_focus_center = 1
scroller_prefer_center = 1
scroller_prefer_overspread = 0
scroller_proportion_preset = [0.5, 0.8, 1.0]
edge_scroller_pointer_focus = 0
edge_scroller_focus_allow_speed = 12.5

[[rule.tag_rule]]
id = 1
layout_name = \"scroller\"
scroller_default_proportion = 0.65
scroller_default_proportion_single = 0.85
scroller_ignore_proportion_single = 0

[[rule.tag_rule]]
id = 2
layout_name = \"vertical_scroller\"
",
        )
        .unwrap();

        let conf_cfg = MangoConfig::load(Some(&conf_path)).unwrap();
        let toml_cfg = MangoConfig::load(Some(&toml_path)).unwrap();
        assert!(!conf_cfg.errors.has_errors());
        assert!(!toml_cfg.errors.has_errors());
        assert_eq!(conf_cfg.layout, toml_cfg.layout);
        assert!(conf_cfg.unapplied_options.is_empty());
        assert!(toml_cfg.unapplied_options.is_empty());

        let t1 = conf_cfg.resolve_tag_settings(1, None);
        assert_eq!(t1, toml_cfg.resolve_tag_settings(1, None));
        assert_eq!(t1.layout, Layout::Scroller);
        assert!((t1.scroller_default_proportion - 0.65).abs() < 1e-6);
        assert!((t1.scroller_default_proportion_single - 0.85).abs() < 1e-6);
        assert!(!t1.scroller_ignore_proportion_single);
        assert_eq!(
            conf_cfg.resolve_tag_settings(2, None).layout,
            Layout::VerticalScroller
        );

        let bad_scroller = dir.path().join("bad-scroller.conf");
        fs::write(
            &bad_scroller,
            "\
scroller_default_proportion=1.5
scroller_structs=-1
scroller_proportion_preset=0.5,oops
",
        )
        .unwrap();
        let bad = MangoConfig::load_for_check(Some(&bad_scroller)).unwrap();
        assert!(bad.errors.has_errors());
        let report = bad.errors.format_detailed_report();
        assert!(report.contains("scroller_default_proportion"));
        assert!(report.contains("scroller_structs"));
        assert!(report.contains("scroller_proportion_preset"));
    }
}

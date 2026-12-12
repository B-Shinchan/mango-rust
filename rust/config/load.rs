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
        binding::{
            BindFlags, DeviceBinding, KeyBinding, KeyboardConfig, default_vt_bindings,
            parse_conf_key_binding, parse_toml_key_binding, resolve_and_check_conflicts,
        },
        error_store::ConfigErrorStore,
        schema::{
            AppliedTargets, GlobalValueKind, RuleField, comma_list_allows_toml_array,
            is_bind_conf_key, lookup_global_option, parse_and_apply_global, parse_tag_rule_pairs,
            parse_window_rule_pairs, rule_defer_reason,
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
    resolve_and_check_conflicts(&mut state.key_bindings, &state.keyboard, &mut state.errors);
    state.key_bindings.extend(default_vt_bindings());

    let mut cfg = MangoConfig {
        source_path: Some(entry_path),
        loaded_files: state.loaded_files,
        layout: state.layout,
        keyboard: state.keyboard,
        pointer: state.pointer,
        mouse_bindings: state.mouse_bindings,
        device_bindings: state.device_bindings,
        axis_bindings: state.axis_bindings,
        key_bindings: state.key_bindings,
        env: state.env,
        exec: state.exec,
        exec_once: state.exec_once,
        tag_rules: state.tag_rules,
        window_rules: state.window_rules,
        vars: state.vars,
        errors: state.errors,
        unapplied_options: state.unapplied.into_values().collect(),
    };
    cfg.unapplied_options.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(cfg)
}

struct LoadState {
    loaded_files: Vec<PathBuf>,
    include_stack: HashSet<PathBuf>,
    layout: crate::config::LayoutConfig,
    keyboard: KeyboardConfig,
    pub(crate) pointer: crate::config::pointer::PointerConfig,
    key_mode: String,
    mouse_bindings: Vec<super::binding::MouseBinding>,
    device_bindings: Vec<super::binding::DeviceBinding>,
    axis_bindings: Vec<super::binding::AxisBinding>,
    key_bindings: Vec<KeyBinding>,
    env: Vec<(String, String)>,
    exec: Vec<String>,
    exec_once: Vec<String>,
    tag_rules: Vec<crate::config::TagRuleConfig>,
    window_rules: Vec<crate::config::WindowRuleConfig>,
    vars: ConfigVarTable,
    errors: ConfigErrorStore,
    unapplied: BTreeMap<String, UnappliedOption>,
}

impl Default for LoadState {
    fn default() -> Self {
        Self {
            loaded_files: Vec::new(),
            include_stack: HashSet::new(),
            layout: crate::config::LayoutConfig::default(),
            keyboard: KeyboardConfig::default(),
            pointer: crate::config::pointer::PointerConfig::default(),
            key_mode: "default".to_owned(),
            mouse_bindings: Vec::new(),
            device_bindings: Vec::new(),
            axis_bindings: Vec::new(),
            key_bindings: Vec::new(),
            env: Vec::new(),
            exec: Vec::new(),
            exec_once: Vec::new(),
            tag_rules: Vec::new(),
            window_rules: Vec::new(),
            vars: ConfigVarTable::new(),
            errors: ConfigErrorStore::new(),
            unapplied: BTreeMap::new(),
        }
    }
}

impl LoadState {
    fn add_device_binding(
        &mut self,
        result: Result<DeviceBinding, String>,
        file: &Path,
        line: usize,
        raw: &str,
    ) {
        match result {
            Ok(binding) => {
                if let Some(name) = binding.action.unimplemented_name() {
                    self.record_unapplied(
                        format!("device binding:{name}"),
                        file,
                        line,
                        "device action is pending",
                    );
                }
                self.device_bindings.push(binding);
            }
            Err(msg) => {
                self.errors
                    .record_error(Some(&file.display().to_string()), line, Some(raw), msg)
            }
        }
    }
    fn add_mouse_binding(
        &mut self,
        binding: Result<super::binding::MouseBinding, String>,
        file: &Path,
        line: usize,
        raw: &str,
    ) {
        match binding {
            Ok(binding) => {
                if let super::binding::MouseAction::Dispatch(action) = &binding.action
                    && let Some(name) = action.unimplemented_name()
                {
                    self.record_unapplied(
                        format!("mousebind:{name}"),
                        file,
                        line,
                        "mouse action is pending",
                    );
                }
                self.mouse_bindings.push(binding);
            }
            Err(msg) => {
                self.errors
                    .record_error(Some(&file.display().to_string()), line, Some(raw), msg)
            }
        }
    }

    fn push_env(&mut self, key: String, value: String) {
        if let Some(existing) = self.env.iter_mut().find(|(k, _)| k == &key) {
            existing.1 = value;
        } else {
            self.env.push((key, value));
        }
    }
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
            rule_type @ ("tag_rule" | "window_rule" | "window_rule_once") => {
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
                            format!("malformed {rule_type} field '{token}' (expected key:value)"),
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
                        format!("empty rule definition for key '{rule_type}'"),
                    );
                    return;
                }
                let fields: Vec<RuleField<'_>> = pairs
                    .iter()
                    .map(|&(key, value)| RuleField {
                        key,
                        value,
                        line,
                        raw_line,
                    })
                    .collect();
                self.apply_parsed_rule(rule_type, &fields, file, file_str);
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
            "key_mode" => {
                let mode = value.trim();
                if mode.is_empty() {
                    self.errors.record_error(
                        Some(file_str),
                        line,
                        Some(raw_line),
                        "empty mode name for key 'key_mode'",
                    );
                } else {
                    self.key_mode = mode.chars().take(27).collect();
                }
            }
            "env" => {
                let Some((env_key, env_val)) = value.split_once(',') else {
                    self.errors.record_error(
                        Some(file_str),
                        line,
                        Some(raw_line),
                        "malformed 'env' entry (expected env=KEY,VALUE)",
                    );
                    return;
                };
                let env_key = env_key.trim();
                if env_key.is_empty() {
                    self.errors.record_error(
                        Some(file_str),
                        line,
                        Some(raw_line),
                        "empty variable name for key 'env'",
                    );
                    return;
                }
                self.push_env(env_key.to_owned(), env_val.trim().to_owned());
            }
            "exec" => {
                let cmd = value.trim();
                if cmd.is_empty() {
                    self.errors.record_error(
                        Some(file_str),
                        line,
                        Some(raw_line),
                        "empty command for key 'exec'",
                    );
                } else {
                    self.exec.push(cmd.to_owned());
                }
            }
            "exec_once" => {
                let cmd = value.trim();
                if cmd.is_empty() {
                    self.errors.record_error(
                        Some(file_str),
                        line,
                        Some(raw_line),
                        "empty command for key 'exec_once'",
                    );
                } else {
                    self.exec_once.push(cmd.to_owned());
                }
            }
            bind_key if is_bind_conf_key(bind_key) => {
                if bind_key.starts_with("bind") {
                    if let Some(binding) = parse_conf_key_binding(
                        bind_key,
                        value,
                        &self.key_mode,
                        file,
                        line,
                        raw_line,
                        &mut self.errors,
                    ) {
                        if let Some(action_name) = binding.action.unimplemented_name() {
                            self.record_unapplied(
                                format!("bind:{action_name}"),
                                file,
                                line,
                                "keybinding action is not implemented yet",
                            );
                        }
                        self.key_bindings.push(binding);
                    }
                } else if bind_key.starts_with("mousebind") {
                    self.add_mouse_binding(
                        super::binding::MouseBinding::parse(&self.key_mode, value),
                        file,
                        line,
                        raw_line,
                    );
                } else if bind_key.starts_with("axisbind") {
                    match super::binding::AxisBinding::parse(&self.key_mode, value) {
                        Ok(binding) => {
                            if let Some(name) = binding.action.unimplemented_name() {
                                self.record_unapplied(
                                    format!("axisbind:{name}"),
                                    file,
                                    line,
                                    "axis action is pending",
                                );
                            }
                            self.axis_bindings.push(binding);
                        }
                        Err(msg) => self.errors.record_error(
                            Some(&file.display().to_string()),
                            line,
                            Some(raw_line),
                            msg,
                        ),
                    }
                } else if let Some(base_kind) = non_key_bind_kind(bind_key) {
                    self.add_device_binding(
                        DeviceBinding::parse(&self.key_mode, base_kind, value),
                        file,
                        line,
                        raw_line,
                    );
                }
            }
            _ => {
                if let Some(spec) = lookup_global_option(key) {
                    if let Some(reason) = parse_and_apply_global(
                        AppliedTargets {
                            layout: &mut self.layout,
                            keyboard: &mut self.keyboard,
                            pointer: &mut self.pointer,
                        },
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
                    let mut ordered: Vec<(usize, &str, String, toml::Value)> = entries
                        .into_iter()
                        .map(|(env_k, env_v)| {
                            let (line, raw_line) = locator.find_section_or_key("env", 0, &env_k);
                            (line, raw_line, env_k, env_v)
                        })
                        .collect();
                    ordered.sort_by_key(|(line, _, _, _)| *line);
                    for (line, raw_line, env_k, env_v) in ordered {
                        match toml_scalar_string(env_v, false) {
                            Some(raw_val) => {
                                let expanded_k = self.vars.expand(
                                    &env_k,
                                    Some(&file_str),
                                    line,
                                    &mut self.errors,
                                );
                                let expanded_v = self.vars.expand(
                                    &raw_val,
                                    Some(&file_str),
                                    line,
                                    &mut self.errors,
                                );
                                let k = expanded_k.trim();
                                if k.is_empty() {
                                    self.errors.record_error(
                                        Some(&file_str),
                                        line,
                                        Some(raw_line),
                                        "empty variable name in [env]",
                                    );
                                } else {
                                    self.push_env(k.to_owned(), expanded_v);
                                }
                            }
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
                    let mut ordered_entries = Vec::new();
                    for (rule_type, rule_val) in rules {
                        let sec_hint = format!("rule.{rule_type}");
                        let (rline, rraw) = locator.find_section_or_key(&sec_hint, 0, &rule_type);
                        self.collect_toml_rule_entries(
                            &file_str,
                            &locator,
                            &sec_hint,
                            &rule_type,
                            rline,
                            rraw,
                            rule_val,
                            &mut ordered_entries,
                        );
                    }
                    ordered_entries.sort_by_key(|item| item.line);
                    for item in ordered_entries {
                        self.apply_toml_rule_item(file, &file_str, &locator, item);
                    }
                }
                rule_type
                    if is_supported_rule_type(rule_type)
                        || rule_defer_reason(rule_type).is_some() =>
                {
                    let (sec_line, sec_raw) = locator.find_section_header(&sec_name, 0);
                    let mut ordered_entries = Vec::new();
                    self.collect_toml_rule_entries(
                        &file_str,
                        &locator,
                        &sec_name,
                        &sec_name,
                        sec_line,
                        sec_raw,
                        sec_val,
                        &mut ordered_entries,
                    );
                    ordered_entries.sort_by_key(|item| item.line);
                    for item in ordered_entries {
                        self.apply_toml_rule_item(file, &file_str, &locator, item);
                    }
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

    fn apply_parsed_rule(
        &mut self,
        rule_type: &str,
        fields: &[RuleField<'_>],
        file: &Path,
        file_str: &str,
    ) {
        match rule_type {
            "tag_rule" => {
                if let Some((rule, deferred_notes)) =
                    parse_tag_rule_pairs(fields, file_str, &mut self.errors)
                {
                    self.tag_rules.push(rule);
                    for note in deferred_notes {
                        self.record_unapplied(note.key, file, note.line, note.reason);
                    }
                }
            }
            "window_rule" | "window_rule_once" => {
                if let Some((rule, deferred_notes)) = parse_window_rule_pairs(
                    fields,
                    rule_type == "window_rule_once",
                    file_str,
                    &mut self.errors,
                ) {
                    self.window_rules.push(rule);
                    for note in deferred_notes {
                        self.record_unapplied(note.key, file, note.line, note.reason);
                    }
                }
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_toml_rule_entries(
        &mut self,
        file_str: &str,
        locator: &TomlLocator<'_>,
        sec_hint: &str,
        rule_type: &str,
        fallback_line: usize,
        fallback_raw: &str,
        val: toml::Value,
        out: &mut Vec<TomlRuleItem>,
    ) {
        if !is_supported_rule_type(rule_type) && rule_defer_reason(rule_type).is_none() {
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
            let (line, raw) = locator.find_section_header(sec_hint, occ);
            let toml::Value::Table(pairs) = entry else {
                self.errors.record_error(
                    Some(file_str),
                    line,
                    Some(raw),
                    format!("rule item in '[[{sec_hint}]]' must be a table"),
                );
                continue;
            };
            out.push(TomlRuleItem {
                line,
                sec_hint: sec_hint.to_owned(),
                rule_type: rule_type.to_owned(),
                occ,
                pairs,
            });
        }
    }

    fn apply_toml_rule_item(
        &mut self,
        file: &Path,
        file_str: &str,
        locator: &TomlLocator<'_>,
        item: TomlRuleItem,
    ) {
        if is_supported_rule_type(&item.rule_type) {
            let raw = locator.raw_line(item.line);
            self.apply_toml_parsed_rule(
                &item.rule_type,
                file,
                file_str,
                locator,
                &item.sec_hint,
                item.occ,
                item.line,
                raw,
                item.pairs,
            );
        } else if let Some(reason) = rule_defer_reason(&item.rule_type) {
            self.record_unapplied(item.rule_type, file, item.line, reason);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_toml_parsed_rule(
        &mut self,
        rule_type: &str,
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
                    format!("expected scalar value for '{rule_type}.{key}'"),
                );
                return;
            };
            let expanded = self
                .vars
                .expand(&scalar, Some(file_str), line, &mut self.errors);
            owned.push((key, expanded, line, raw));
        }
        owned.sort_by_key(|(_, _, line, _)| *line);
        if owned.is_empty() {
            self.errors.record_error(
                Some(file_str),
                entry_line,
                Some(entry_raw),
                format!("empty table in '[[{sec_hint}]]'"),
            );
            return;
        }
        let fields: Vec<RuleField<'_>> = owned
            .iter()
            .map(|(k, v, line, raw)| RuleField {
                key: k.as_str(),
                value: v.as_str(),
                line: *line,
                raw_line: raw,
            })
            .collect();
        self.apply_parsed_rule(rule_type, &fields, file, file_str);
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

        let mut ordered: Vec<(usize, &str, String, toml::Value)> = entries
            .into_iter()
            .map(|(key, v)| {
                let (kline, kraw) = if matches!(v, toml::Value::Table(_)) {
                    if let Some(found) = locator.find_key_only(&sec_name, 0, &key) {
                        found
                    } else {
                        let line = locator.section_start_line(&format!("{sec_name}.{key}"));
                        (line, locator.raw_line(line))
                    }
                } else {
                    locator.find_section_or_key(&sec_name, 0, &key)
                };
                (kline, kraw, key, v)
            })
            .collect();
        ordered.sort_by_key(|(line, _, _, _)| *line);

        for (kline, kraw, key, v) in ordered {
            match v {
                toml::Value::Table(sub) => {
                    let mut next_segments = path_segments.to_vec();
                    next_segments.push(key);
                    if next_segments.len() >= 3 {
                        let flag = next_segments.last().expect("non-empty segments");
                        if let Err(msg) = BindFlags::default().apply_toml_word(flag) {
                            self.errors
                                .record_error(Some(file_str), kline, Some(kraw), msg);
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
                    let mode: String = path_segments[1].chars().take(27).collect();
                    let mut flags = BindFlags::default();
                    let mut flag_err = None;
                    for word in &path_segments[2..] {
                        if let Err(msg) = flags.apply_toml_word(word) {
                            flag_err = Some(msg);
                            break;
                        }
                    }
                    if let Some(msg) = flag_err {
                        self.errors
                            .record_error(Some(file_str), kline, Some(kraw), msg);
                        continue;
                    }
                    let actions: Vec<String> = match leaf {
                        toml::Value::Array(items) => {
                            if items.is_empty() {
                                self.errors.record_error(
                                    Some(file_str),
                                    kline,
                                    Some(kraw),
                                    format!(
                                        "empty action list for binding '{key}' under '[{sec_name}]'"
                                    ),
                                );
                                continue;
                            }
                            let mut list = Vec::with_capacity(items.len());
                            let mut bad = false;
                            for item in items {
                                if let Some(s) = toml_scalar_string(item, true) {
                                    list.push(s);
                                } else {
                                    bad = true;
                                    break;
                                }
                            }
                            if bad {
                                self.errors.record_error(
                                    Some(file_str),
                                    kline,
                                    Some(kraw),
                                    format!(
                                        "invalid action value for binding '{key}' under '[{sec_name}]'"
                                    ),
                                );
                                continue;
                            }
                            list
                        }
                        scalar => match toml_scalar_string(scalar, true) {
                            Some(s) => vec![s],
                            None => {
                                self.errors.record_error(
                                    Some(file_str),
                                    kline,
                                    Some(kraw),
                                    format!(
                                        "invalid action value for binding '{key}' under '[{sec_name}]'"
                                    ),
                                );
                                continue;
                            }
                        },
                    };

                    let expanded_combo =
                        self.vars
                            .expand(&key, Some(file_str), kline, &mut self.errors);
                    for raw_action in actions {
                        let expanded_action =
                            self.vars
                                .expand(&raw_action, Some(file_str), kline, &mut self.errors);
                        if matches!(bindtype, "bind" | "keybind") {
                            if let Some(binding) = parse_toml_key_binding(
                                &mode,
                                flags,
                                &expanded_combo,
                                &expanded_action,
                                file,
                                kline,
                                kraw,
                                &mut self.errors,
                            ) {
                                if let Some(action_name) = binding.action.unimplemented_name() {
                                    self.record_unapplied(
                                        format!("bind:{action_name}"),
                                        file,
                                        kline,
                                        "keybinding action is not implemented yet",
                                    );
                                }
                                self.key_bindings.push(binding);
                            }
                        } else if let Some(formatted) =
                            format_toml_non_key_binding(bindtype, &expanded_combo, &expanded_action)
                        {
                            if bindtype == "mousebind" {
                                self.add_mouse_binding(
                                    super::binding::MouseBinding::parse(&mode, &formatted),
                                    file,
                                    kline,
                                    kraw,
                                );
                            } else if bindtype == "axisbind" {
                                match super::binding::AxisBinding::parse(&mode, &formatted) {
                                    Ok(binding) => {
                                        if let Some(name) = binding.action.unimplemented_name() {
                                            self.record_unapplied(
                                                format!("axisbind:{name}"),
                                                file,
                                                kline,
                                                "axis action is pending",
                                            );
                                        }
                                        self.axis_bindings.push(binding);
                                    }
                                    Err(msg) => self.errors.record_error(
                                        Some(&file.display().to_string()),
                                        kline,
                                        Some(kraw),
                                        msg,
                                    ),
                                }
                            } else {
                                self.add_device_binding(
                                    DeviceBinding::parse(&mode, bindtype, &formatted),
                                    file,
                                    kline,
                                    kraw,
                                );
                            }
                        } else {
                            self.errors.record_error(
                                Some(file_str),
                                kline,
                                Some(kraw),
                                format!("malformed {bindtype} key combo '{expanded_combo}'"),
                            );
                        }
                    }
                }
            }
        }
    }
}

struct TomlRuleItem {
    line: usize,
    sec_hint: String,
    rule_type: String,
    occ: usize,
    pairs: toml::Table,
}

fn is_supported_rule_type(rule_type: &str) -> bool {
    matches!(rule_type, "tag_rule" | "window_rule" | "window_rule_once")
}

fn non_key_bind_kind(conf_key: &str) -> Option<&'static str> {
    if conf_key.starts_with("mousebind") {
        Some("mousebind")
    } else if conf_key.starts_with("axisbind") {
        Some("axisbind")
    } else if conf_key.starts_with("switchbind") {
        Some("switchbind")
    } else if conf_key.starts_with("gesturebind") {
        Some("gesturebind")
    } else {
        None
    }
}

fn format_toml_non_key_binding(bindtype: &str, combo: &str, action: &str) -> Option<String> {
    let segs: Vec<&str> = combo
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if segs.is_empty() {
        return None;
    }
    match bindtype {
        "switchbind" => (segs.len() == 1).then(|| format!("{},{action}", segs[0])),
        "gesturebind" => (segs.len() >= 3).then(|| {
            let n = segs.len();
            format!(
                "{},{},{},{action}",
                segs[..n - 2].join("+"),
                segs[n - 2],
                segs[n - 1]
            )
        }),
        _ => {
            let prefix = if segs.len() >= 2 {
                format!(
                    "{},{}",
                    segs[..segs.len() - 1].join("+"),
                    segs[segs.len() - 1]
                )
            } else {
                format!("none,{}", segs[0])
            };
            Some(format!("{prefix},{action}"))
        }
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

    fn find_key_only(&self, section: &str, occ: usize, key: &str) -> Option<(usize, &str)> {
        self.keys
            .iter()
            .find(|(sec, idx, k, _)| sec == section && *idx == occ && k == key)
            .map(|(_, _, _, line_no)| (*line_no, self.raw_line(*line_no)))
    }

    fn find_section_or_key(&self, section: &str, occ: usize, key: &str) -> (usize, &str) {
        if let Some(found) = self.find_key_only(section, occ, key) {
            return found;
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
mod tests;

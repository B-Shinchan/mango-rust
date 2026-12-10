//! Path resolution, color/value parsing, rlimit tuning, and child-process helpers.

use std::{
    fs,
    path::{Path, PathBuf},
};

use super::types::ColorRgba;

const MAX_SYMLINK_DEPTH: usize = 40;

/// Expands a leading `~` or `~/` to `$HOME`.
#[must_use]
pub fn expand_tilde(raw: &str) -> PathBuf {
    if raw == "~" {
        return std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(raw));
    }
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

/// Resolves relative paths against `base_dir` and follows symlinks up to 40 hops (Nix/HM friendly).
#[must_use]
pub fn resolve_config_path(base_dir: Option<&Path>, raw: &str) -> PathBuf {
    let expanded = expand_tilde(raw.trim());
    let joined = if expanded.is_relative()
        && let Some(dir) = base_dir
    {
        dir.join(expanded)
    } else {
        expanded
    };

    let mut current = joined;
    for _ in 0..MAX_SYMLINK_DEPTH {
        let Ok(meta) = fs::symlink_metadata(&current) else {
            break;
        };
        if !meta.file_type().is_symlink() {
            break;
        }
        let Ok(target) = fs::read_link(&current) else {
            break;
        };
        current = if target.is_relative() {
            current
                .parent()
                .map_or(target.clone(), |parent| parent.join(&target))
        } else {
            target
        };
    }
    current
}

/// Parses Mango color literals (`0xRRGGBBAA`, `0xRRGGBB`, `#RRGGBBAA`, `#RRGGBB`, `rgba(...)`, `rgb(...)`).
pub fn parse_color(raw: &str) -> Option<ColorRgba> {
    let s = raw.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return parse_hex_digits(hex);
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex_digits(hex);
    }
    if let Some(inner) = s.strip_prefix("rgba(").and_then(|v| v.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() != 4 {
            return None;
        }
        let r = parts[0].parse::<f32>().ok()?.clamp(0.0, 255.0) / 255.0;
        let g = parts[1].parse::<f32>().ok()?.clamp(0.0, 255.0) / 255.0;
        let b = parts[2].parse::<f32>().ok()?.clamp(0.0, 255.0) / 255.0;
        let a_raw = parts[3].parse::<f32>().ok()?;
        let a = if a_raw > 1.0 {
            a_raw.clamp(0.0, 255.0) / 255.0
        } else {
            a_raw.clamp(0.0, 1.0)
        };
        return Some(ColorRgba::new(r, g, b, a));
    }
    if let Some(inner) = s.strip_prefix("rgb(").and_then(|v| v.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() != 3 {
            return None;
        }
        let r = parts[0].parse::<f32>().ok()?.clamp(0.0, 255.0) / 255.0;
        let g = parts[1].parse::<f32>().ok()?.clamp(0.0, 255.0) / 255.0;
        let b = parts[2].parse::<f32>().ok()?.clamp(0.0, 255.0) / 255.0;
        return Some(ColorRgba::new(r, g, b, 1.0));
    }
    None
}

fn parse_hex_digits(hex: &str) -> Option<ColorRgba> {
    match hex.len() {
        8 => u32::from_str_radix(hex, 16)
            .ok()
            .map(ColorRgba::from_u32_rgba),
        6 => u32::from_str_radix(hex, 16)
            .ok()
            .map(|rgb| ColorRgba::from_u32_rgba((rgb << 8) | 0xff)),
        _ => None,
    }
}

/// Parses boolean-like integers matching Mango (`true`/`false`/`yes`/`no`/`on`/`off`/integers).
pub fn parse_bool_int(raw: &str) -> Option<i32> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("true")
        || s.eq_ignore_ascii_case("yes")
        || s.eq_ignore_ascii_case("on")
    {
        return Some(1);
    }
    if s.eq_ignore_ascii_case("false")
        || s.eq_ignore_ascii_case("no")
        || s.eq_ignore_ascii_case("off")
    {
        return Some(0);
    }
    s.parse::<i32>().ok().map(|v| i32::from(v != 0))
}

const LAYOUT_MAPPINGS: &[(&str, &str)] = &[
    ("English (US)", "us"),
    ("English (UK)", "gb"),
    ("Russian", "ru"),
    ("German", "de"),
    ("French", "fr"),
    ("Spanish", "es"),
    ("Italian", "it"),
    ("Japanese", "jp"),
    ("Chinese", "cn"),
    ("Korean", "kr"),
    ("Arabic", "ar"),
    ("Hebrew", "il"),
    ("Greek", "gr"),
    ("Turkish", "tr"),
    ("Portuguese", "pt"),
    ("Portuguese (Brazil)", "br"),
    ("Swedish", "se"),
    ("Norwegian", "no"),
    ("Danish", "dk"),
    ("Finnish", "fi"),
    ("Polish", "pl"),
    ("Czech", "cz"),
    ("Hungarian", "hu"),
    ("Ukrainian", "ua"),
    ("Belarusian", "by"),
    ("Bulgarian", "bg"),
    ("Croatian", "hr"),
    ("Romanian", "ro"),
    ("Serbian", "rs"),
    ("Slovak", "sk"),
    ("Slovenian", "si"),
    ("Estonian", "ee"),
    ("Latvian", "lv"),
    ("Lithuanian", "lt"),
    ("Dutch", "nl"),
    ("Flemish", "be"),
    ("Swiss German", "ch"),
    ("French (Canada)", "ca"),
    ("French (Switzerland)", "ch-fr"),
    ("Icelandic", "is"),
    ("Maltese", "mt"),
    ("Irish", "ie"),
    ("Albanian", "al"),
    ("Macedonian", "mk"),
    ("Bosnian", "ba"),
    ("Montenegrin", "me"),
    ("Dvorak", "dv"),
    ("Colemak", "cm"),
    ("Workman", "wm"),
    ("Norman", "nm"),
    ("QGMLWY", "qg"),
    ("AZERTY", "az"),
    ("QWERTZ", "qz"),
    ("BÉPO (French ergonomic)", "bepo"),
    ("Neo", "neo"),
    ("Turkish F", "trf"),
    ("Tibetan", "bo"),
    ("Thai", "th"),
    ("Vietnamese", "vn"),
    ("Lao", "la"),
    ("Khmer", "kh"),
    ("Hindi", "in"),
    ("Persian", "ir"),
    ("Urdu", "pk"),
    ("Bangla", "bd"),
    ("Sinhala", "lk"),
    ("Nepali", "np"),
    ("Tamil", "ta"),
    ("Telugu", "te"),
    ("Kannada", "kn"),
    ("Malayalam", "ml"),
];

/// Abbreviates an XKB layout description or short code matching upstream `get_layout_abbr`.
#[must_use]
pub fn get_layout_abbr(full_name: &str) -> String {
    for &(name, abbr) in LAYOUT_MAPPINGS {
        if full_name == name {
            return abbr.to_owned();
        }
    }
    if let (Some(open), Some(close)) = (full_name.rfind('('), full_name.rfind(')'))
        && close > open + 1
    {
        let inner = &full_name[open + 1..close];
        if (1..=4).contains(&inner.len()) {
            return inner.to_ascii_lowercase();
        }
    }
    let mut out = String::with_capacity(3);
    for ch in full_name.chars() {
        if ch.is_ascii_alphabetic() {
            out.push(ch.to_ascii_lowercase());
            if out.len() == 3 {
                break;
            }
        }
    }
    if out.len() >= 2 {
        return out;
    }
    if out.len() == 1 {
        if let Some(second) = full_name.chars().nth(1) {
            out.push(second.to_ascii_lowercase());
        }
        return out;
    }
    "xx".to_owned()
}

/// Raises `RLIMIT_NOFILE` up to the hard limit and returns the previous soft limit if changed.
pub fn raise_nofile_limit() -> Option<u64> {
    let cur = rustix::process::getrlimit(rustix::process::Resource::Nofile);
    let orig = cur.current;
    if cur.maximum > cur.current {
        let raised = rustix::process::Rlimit {
            current: cur.maximum,
            maximum: cur.maximum,
        };
        if rustix::process::setrlimit(rustix::process::Resource::Nofile, raised).is_ok() {
            return orig;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn parses_mango_color_variants() {
        assert_eq!(
            parse_color("0x201b14ff").map(ColorRgba::to_u32_rgba),
            Some(0x201b_14ff)
        );
        assert_eq!(
            parse_color("#ad741fff").map(ColorRgba::to_u32_rgba),
            Some(0xad74_1fff)
        );
        assert_eq!(
            parse_color("#334455").map(ColorRgba::to_u32_rgba),
            Some(0x3344_55ff)
        );
        assert_eq!(
            parse_color("rgba(255, 0, 128, 0.5)").map(ColorRgba::to_u32_rgba),
            Some(0xff00_8080)
        );
    }

    #[test]
    fn abbreviates_keyboard_layout_names() {
        assert_eq!(get_layout_abbr("English (US)"), "us");
        assert_eq!(get_layout_abbr("Russian"), "ru");
        assert_eq!(get_layout_abbr("Custom (DVK)"), "dvk");
        assert_eq!(get_layout_abbr("us"), "us");
        assert_eq!(get_layout_abbr(""), "xx");
    }

    #[test]
    fn symlink_resolution_follows_nested_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real.conf");
        fs::write(&real, "# ok\n").unwrap();
        let link1 = tmp.path().join("link1.conf");
        let link2 = tmp.path().join("link2.conf");
        symlink("real.conf", &link1).unwrap();
        symlink(&link1, &link2).unwrap();
        assert_eq!(resolve_config_path(None, link2.to_str().unwrap()), real);
    }
}

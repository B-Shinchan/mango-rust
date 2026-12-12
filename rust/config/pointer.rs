//! Defaults from Mango 0.19.13 option_defs.c.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PointerSettings {
    pub natural: bool,
    pub left: bool,
    pub middle: bool,
    pub speed: f32,
    pub profile: i32,
}
impl Default for PointerSettings {
    fn default() -> Self {
        Self {
            natural: false,
            left: false,
            middle: false,
            speed: 0.0,
            profile: 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PointerConfig {
    pub timeout_ms: u32,
    pub wheel_factor: f32,
    pub finger_factor: f32,
    pub mouse: PointerSettings,
    pub trackpad: PointerSettings,
    pub tap: bool,
    pub drag: bool,
    pub lock: bool,
    pub dwt: bool,
}
impl Default for PointerConfig {
    fn default() -> Self {
        Self {
            timeout_ms: 100,
            wheel_factor: 1.,
            finger_factor: 1.,
            mouse: PointerSettings::default(),
            trackpad: PointerSettings::default(),
            tap: true,
            drag: true,
            lock: true,
            dwt: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::config::MangoConfig;

    #[test]
    fn pointer_settings_are_applied_from_both_formats_and_runtime() {
        let dir = tempfile::tempdir().unwrap();
        for ext in ["conf", "toml"] {
            let path = dir.path().join(format!("input.{ext}"));
            std::fs::write(&path, "tap_to_click=0\nmouse_left_handed=1\ntrackpad_accel_speed=-0.25\nmouse_accel_profile=1\n").unwrap();
            let mut config = MangoConfig::load(Some(&path)).unwrap();
            assert!(
                !config.errors.has_errors(),
                "{}",
                config.errors.format_detailed_report()
            );
            assert!(config.unapplied_options.is_empty());
            assert!(!config.pointer.tap);
            assert!(config.pointer.mouse.left);
            assert!(!config.pointer.trackpad.left);
            assert_eq!(config.pointer.trackpad.speed, -0.25);
            assert_eq!(config.pointer.mouse.profile, 1);
            assert_eq!(config.pointer.trackpad.profile, 2);
            config
                .apply_runtime_option("mouse_accel_speed", "0.5")
                .unwrap();
            let good = config.pointer;
            for invalid in ["nan", "1.1", "-2"] {
                assert!(
                    config
                        .apply_runtime_option("mouse_accel_speed", invalid)
                        .is_err()
                );
                assert_eq!(config.pointer, good);
            }
        }
    }
}

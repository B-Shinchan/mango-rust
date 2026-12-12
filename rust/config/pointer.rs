//! Defaults from Mango 0.19.13 option_defs.c.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PointerSettings {
    pub natural: bool,
    pub left: bool,
    pub middle: bool,
    pub speed: f32,
    pub profile: i32,
    pub scroll_method: i32,
    pub scroll_button: u32,
    pub send_events: i32,
    pub click_method: i32,
}
impl Default for PointerSettings {
    fn default() -> Self {
        Self {
            natural: false,
            left: false,
            middle: false,
            speed: 0.0,
            profile: 2,
            scroll_method: 1,
            scroll_button: 274,
            send_events: 0,
            click_method: 1,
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
    pub disable_trackpad: bool,
    pub button_map: i32,
    pub send_events: i32,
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
            disable_trackpad: false,
            button_map: 0,
            send_events: 0,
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
    fn scroll_click_and_event_options_are_scoped_and_reload_safely() {
        let dir = tempfile::tempdir().unwrap();
        for ext in ["conf", "toml"] {
            let path = dir.path().join(format!("device.{ext}"));
            std::fs::write(&path, "mouse_scroll_method=4\nmouse_scroll_button=275\ntrackpad_click_method=2\ntrackpad_scroll_method=2\nbutton_map=1\ntrackpad_send_events_mode=2\ndisable_trackpad=1\nsend_events_mode=1\n").unwrap();
            let mut cfg = MangoConfig::load(Some(&path)).unwrap();
            assert!(
                !cfg.errors.has_errors(),
                "{}",
                cfg.errors.format_detailed_report()
            );
            assert!(cfg.unapplied_options.is_empty());
            let p = cfg.pointer;
            assert_eq!(
                (
                    p.mouse.scroll_method,
                    p.mouse.scroll_button,
                    p.mouse.click_method,
                    p.mouse.send_events
                ),
                (4, 275, 1, 0)
            );
            assert_eq!(
                (
                    p.trackpad.scroll_method,
                    p.trackpad.scroll_button,
                    p.trackpad.click_method,
                    p.trackpad.send_events
                ),
                (2, 274, 2, 2)
            );
            assert_eq!(
                (p.button_map, p.send_events, p.disable_trackpad),
                (1, 1, true)
            );
            for (key, value) in [
                ("mouse_click_method", "0"),
                ("mouse_scroll_method", "3"),
                ("trackpad_scroll_button", "280"),
                ("button_map", "2"),
                ("mouse_send_events_mode", "3"),
            ] {
                assert!(cfg.apply_runtime_option(key, value).is_err());
                assert_eq!(cfg.pointer, p);
            }
            cfg.apply_runtime_option("disable_trackpad", "0").unwrap();
            assert!(!cfg.pointer.disable_trackpad);
            assert_eq!(cfg.pointer.trackpad.send_events, 2);
        }
    }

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

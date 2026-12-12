use std::fs;

use std::time::{Duration, Instant};

use smithay::{
    backend::input::KeyState,
    input::keyboard::Keycode,
    output::{Mode, Output, PhysicalProperties, Subpixel},
    utils::Transform,
};

use super::*;
use crate::layout::{dwindle::DwindleTree, scroll::ScrollerState};

fn synthetic_output(name: &str, x: i32) -> Output {
    let output = Output::new(
        name.to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "MangoTest".into(),
            model: name.into(),
        },
    );
    let mode = Mode {
        size: (1920, 1080).into(),
        refresh: 60_000,
    };
    output.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        None,
        Some((x, 0).into()),
    );
    output.set_preferred(mode);
    output
}

#[test]
fn adding_output_preserves_other_outputs_current_layout_and_master_settings() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("mango.conf");
    fs::write(
        &cfg_path,
        "\
default_master_count=1
default_master_factor=0.55
tag_rule=monitor_name:^HDMI-A-2$,id:1,layout_name:monocle,master_count:2,master_factor:0.7
",
    )
    .unwrap();

    let cfg = MangoConfig::load(Some(&cfg_path)).unwrap();
    assert!(!cfg.errors.has_errors());

    let mut registry = OutputRegistry::new(&cfg);

    let first = synthetic_output("HDMI-A-1", 0);
    registry.register_output(&cfg, &first);

    assert_eq!(registry.layout_for("HDMI-A-1", 0), Layout::Tile);
    assert_eq!(registry.master_settings_for("HDMI-A-1", 0), (1, 0.55));

    // Mutate the first output's layout, master state, and tag view at runtime.
    registry.set_layout(Some("HDMI-A-1"), Layout::Grid);
    registry.set_view(Some("HDMI-A-1"), TagSet::single(1), false);
    {
        let first_state = registry.state_for_mut(Some("HDMI-A-1"));
        first_state.master_counts[0] = 3;
        first_state.master_factors[0] = 0.65;
    }
    assert_eq!(registry.layout_for("HDMI-A-1", 0), Layout::Grid);
    assert_eq!(registry.master_settings_for("HDMI-A-1", 0), (3, 0.65));
    assert_eq!(registry.view_for("HDMI-A-1"), TagSet::single(1));

    // Adding a second output with monitor-specific rules must NOT overwrite HDMI-A-1.
    let second = synthetic_output("HDMI-A-2", 1920);
    registry.register_output(&cfg, &second);

    assert_eq!(registry.layout_for("HDMI-A-1", 0), Layout::Grid);
    assert_eq!(registry.master_settings_for("HDMI-A-1", 0), (3, 0.65));
    assert_eq!(registry.view_for("HDMI-A-1"), TagSet::single(1));

    assert_eq!(registry.layout_for("HDMI-A-2", 0), Layout::Monocle);
    assert_eq!(registry.master_settings_for("HDMI-A-2", 0), (2, 0.7));
    assert_eq!(registry.view_for("HDMI-A-2"), TagSet::FIRST);

    // Disconnecting HDMI-A-2 preserves HDMI-A-1's runtime layout and master settings.
    let fallback = registry.remove_output("HDMI-A-2", Some("HDMI-A-1".into()));
    assert_eq!(fallback.as_deref(), Some("HDMI-A-1"));
    assert_eq!(registry.layout_for("HDMI-A-1", 0), Layout::Grid);
    assert_eq!(registry.master_settings_for("HDMI-A-1", 0), (3, 0.65));
    assert_eq!(registry.view_for("HDMI-A-1"), TagSet::single(1));
}

#[test]
fn dwindle_trees_and_resizes_stay_isolated_per_output_and_tag() {
    let cfg = MangoConfig::default();
    let mut registry = OutputRegistry::new(&cfg);
    let first = synthetic_output("HDMI-A-1", 0);
    let second = synthetic_output("DP-1", 1920);
    registry.register_output(&cfg, &first);
    registry.register_output(&cfg, &second);

    let area = Rectangle::new((10, 10).into(), (1900, 1060).into());
    // Populate (HDMI-A-1, tag 1) and resize it to 0.7ish (+380px on 1900px split).
    {
        let tree = registry.state_for_mut(Some("HDMI-A-1")).dwindle_trees[0]
            .get_or_insert_with(DwindleTree::new);
        let r1 = tree.sync_and_arrange(
            area,
            10,
            10,
            &[(1, Rectangle::default())],
            Some(1),
            None,
            Point::default(),
            &cfg.layout,
        );
        let _ = tree.sync_and_arrange(
            area,
            10,
            10,
            &[(2, Rectangle::default()), (1, r1[0].1)],
            Some(2),
            Some(1),
            Point::default(),
            &cfg.layout,
        );
        assert!(tree.resize_step(1, 380, 0));
    }

    // Tag 2 on HDMI-A-1 and Tag 1 on DP-1 remain completely untouched and default 0.50 split.
    assert!(
        registry.state_for(Some("HDMI-A-1")).dwindle_trees[1].is_none(),
        "tag 2 must keep its own dwindle slot"
    );
    {
        let dp_tree = registry.state_for_mut(Some("DP-1")).dwindle_trees[0]
            .get_or_insert_with(DwindleTree::new);
        let r1 = dp_tree.sync_and_arrange(
            area,
            10,
            10,
            &[(10, Rectangle::default())],
            Some(10),
            None,
            Point::default(),
            &cfg.layout,
        );
        let r2 = dp_tree.sync_and_arrange(
            area,
            10,
            10,
            &[(11, Rectangle::default()), (10, r1[0].1)],
            Some(11),
            Some(10),
            Point::default(),
            &cfg.layout,
        );
        assert_eq!(r2.iter().find(|(id, _)| *id == 10).unwrap().1.size.w, 945);
    }

    // Verify HDMI-A-1 tag 1 retained its resized width (~1325px).
    let h_tree = registry.state_for_mut(Some("HDMI-A-1")).dwindle_trees[0]
        .as_mut()
        .unwrap();
    let h_rects = h_tree.assign(area, 10, 10);
    assert_eq!(
        h_rects.iter().find(|(id, _)| *id == 1).unwrap().1.size.w,
        1325
    );
}

#[test]
fn scroller_states_and_proportions_stay_isolated_per_output_and_tag() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("scroller-multi.conf");
    fs::write(
            &cfg_path,
            "\
scroller_default_proportion=0.8
tag_rule=monitor_name:^HDMI-A-1$,id:1,layout_name:scroller,scroller_default_proportion:0.6,scroller_default_proportion_single:0.9,scroller_ignore_proportion_single:0
tag_rule=monitor_name:^DP-1$,id:1,layout_name:vertical_scroller,scroller_default_proportion:0.5,scroller_ignore_proportion_single:1
",
        )
        .unwrap();
    let cfg = MangoConfig::load(Some(&cfg_path)).unwrap();
    let mut registry = OutputRegistry::new(&cfg);
    let h = synthetic_output("HDMI-A-1", 0);
    let d = synthetic_output("DP-1", 1920);
    registry.register_output(&cfg, &h);
    registry.register_output(&cfg, &d);

    let bounds = Rectangle::new((0, 0).into(), (1920, 1080).into());
    {
        let h_state = registry.state_for_mut(Some("HDMI-A-1"));
        assert_eq!(h_state.layouts[0], Layout::Scroller);
        let h_defaults = h_state.scroller_defaults[0];
        assert!((h_defaults.default_proportion - 0.6).abs() < 1e-6);
        assert!((h_defaults.default_proportion_single - 0.9).abs() < 1e-6);
        assert!(!h_defaults.ignore_proportion_single);

        let sc = h_state.scroller_states[0].get_or_insert_with(ScrollerState::new);
        let r1 = sc.sync_and_arrange(
            ScrollOrientation::Horizontal,
            bounds,
            bounds,
            &[(1, Rectangle::default()), (2, Rectangle::default())],
            Some(1),
            None,
            &cfg.layout,
            h_defaults,
        );
        assert_eq!(r1[0].1.size.w, ((1920 - 40 - 5) as f32 * 0.6) as i32);
        assert!(sc.set_proportion(1, 0.45, h_defaults.ignore_proportion_single));
    }

    // Tag 2 on HDMI-A-1 and Tag 1 on DP-1 remain isolated.
    assert!(registry.state_for(Some("HDMI-A-1")).scroller_states[1].is_none());
    {
        let d_state = registry.state_for_mut(Some("DP-1"));
        assert_eq!(d_state.layouts[0], Layout::VerticalScroller);
        let d_defaults = d_state.scroller_defaults[0];
        assert!((d_defaults.default_proportion - 0.5).abs() < 1e-6);
        assert!(d_defaults.ignore_proportion_single);

        let sc = d_state.scroller_states[0].get_or_insert_with(ScrollerState::new);
        let r = sc.sync_and_arrange(
            ScrollOrientation::Vertical,
            bounds,
            bounds,
            &[(10, Rectangle::default())],
            Some(10),
            None,
            &cfg.layout,
            d_defaults,
        );
        assert_eq!(r[0].1.size.h, ((1080 - 40 - 5) as f32 * 0.5) as i32);
    }
}

#[test]
fn view_current_to_back_toggles_previous_tag_when_reenabling_same_tag() {
    let cfg = MangoConfig::default();
    let mut registry = OutputRegistry::new(&cfg);
    let out = synthetic_output("HDMI-A-1", 0);
    registry.register_output(&cfg, &out);

    assert_eq!(registry.view_for("HDMI-A-1"), TagSet::FIRST);
    assert!(registry.set_view(Some("HDMI-A-1"), TagSet::single(2), true));
    assert_eq!(registry.view_for("HDMI-A-1"), TagSet::single(2));

    // Selecting tag 3 again with view_current_to_back=false is a no-op.
    assert!(!registry.set_view(Some("HDMI-A-1"), TagSet::single(2), false));
    assert_eq!(registry.view_for("HDMI-A-1"), TagSet::single(2));

    // Selecting tag 3 again with view_current_to_back=true swaps back to tag 1.
    assert!(registry.set_view(Some("HDMI-A-1"), TagSet::single(2), true));
    assert_eq!(registry.view_for("HDMI-A-1"), TagSet::FIRST);
}

#[test]
fn switch_layout_and_runtime_gaps_and_setoption_update_desktop_state() {
    let display = smithay::reexports::wayland_server::Display::<Desktop>::new().unwrap();
    let mut desktop = Desktop::new(display.handle()).unwrap();
    let out = synthetic_output("HDMI-A-1", 0);
    desktop.space.map_output(&out, (0, 0));
    desktop.apply_tag_rules_for_output(&out);

    desktop
        .set_option("circle_layout", "tile,scroller,monocle")
        .unwrap();
    assert_eq!(desktop.layout_for("HDMI-A-1", 0), Layout::Tile);
    desktop.switch_layout();
    assert_eq!(desktop.layout_for("HDMI-A-1", 0), Layout::Scroller);
    desktop.switch_layout();
    assert_eq!(desktop.layout_for("HDMI-A-1", 0), Layout::Monocle);
    desktop.switch_layout();
    assert_eq!(desktop.layout_for("HDMI-A-1", 0), Layout::Tile);

    desktop.adjust_gaps(4, 4, 2, 2);
    assert_eq!(
        desktop.output_states.state_for(Some("HDMI-A-1")).gaps,
        (14, 14, 7, 7)
    );
    desktop.toggle_gaps();
    assert!(
        !desktop
            .output_states
            .state_for(Some("HDMI-A-1"))
            .enable_gaps
    );
    desktop.reset_gaps();
    assert!(
        desktop
            .output_states
            .state_for(Some("HDMI-A-1"))
            .enable_gaps
    );
    assert_eq!(
        desktop.output_states.state_for(Some("HDMI-A-1")).gaps,
        (10, 10, 5, 5)
    );

    desktop.set_option("xkb_rules_layout", "de").unwrap();
    assert_eq!(desktop.keyboard_layout_abbr(), "de");
}

#[test]
fn set_option_gap_updates_all_outputs_and_slot_reset_preserves_monitor_rules() {
    let display = smithay::reexports::wayland_server::Display::<Desktop>::new().unwrap();
    let mut desktop = Desktop::new(display.handle()).unwrap();
    desktop.config.tag_rules.push(crate::config::TagRuleConfig {
        id: Some(2),
        layout_name: Some("monocle".into()),
        monitor_name: Some("^DP-1$".into()),
        ..Default::default()
    });
    let left = synthetic_output("HDMI-A-1", 0);
    let right = synthetic_output("DP-1", 1920);
    desktop.space.map_output(&left, (0, 0));
    desktop.space.map_output(&right, (1920, 0));
    desktop.apply_tag_rules_for_output(&left);
    desktop.apply_tag_rules_for_output(&right);

    desktop.set_option("gap_outer_horizontal", "24").unwrap();
    assert_eq!(desktop.output_states.state_for(Some("HDMI-A-1")).gaps.0, 24);
    assert_eq!(desktop.output_states.state_for(Some("DP-1")).gaps.0, 24);

    let monitor = desktop.monitor_match_for_output_name("DP-1").unwrap();
    let config_snapshot = desktop.config.clone();
    let dp_state = desktop.output_states.state_for_mut(Some("DP-1"));
    dp_state.layouts[1] = Layout::Grid;
    dp_state.reset_slot(1, &config_snapshot, Some(monitor.as_match()));
    assert_eq!(dp_state.layouts[1], Layout::Monocle);
}

#[test]
fn live_config_shrinks_views_and_reapplies_monitor_rules() {
    let display = smithay::reexports::wayland_server::Display::<Desktop>::new().unwrap();
    let mut desktop = Desktop::new(display.handle()).unwrap();
    let main = synthetic_output("HDMI-A-1", 0);
    let second = synthetic_output("DP-1", 1920);
    for (output, x) in [(&main, 0), (&second, 1920)] {
        desktop.space.map_output(output, (x, 0));
        desktop.apply_tag_rules_for_output(output);
    }
    desktop.set_option("tag_num", "31").unwrap();
    let both = TagSet::parse("2|31").unwrap();
    desktop
        .output_states
        .set_view(Some("HDMI-A-1"), both, false);
    desktop
        .output_states
        .set_view(Some("DP-1"), TagSet::single(30), false);
    desktop.set_layout(Layout::Grid);

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.conf");
    fs::write(
        &path,
        "tag_num=4\ndefault_master_count=3\ntag_rule=id:4,monitor_name:^DP-1$,layout_name:monocle\n",
    )
    .unwrap();
    desktop.reload_config(Some(&path)).unwrap();

    assert_eq!(desktop.view_for("HDMI-A-1"), TagSet::single(1));
    assert_eq!(desktop.view_for("DP-1"), TagSet::single(3));
    assert_eq!(desktop.layout_for("HDMI-A-1", 1), Layout::Grid);
    assert_eq!(desktop.layout_for("DP-1", 3), Layout::Monocle);
    assert_eq!(desktop.output_states.master_settings_for("DP-1", 3).0, 3);
    assert_eq!(desktop.layout_for("DP-1", 30), Layout::Tile);
    assert!(desktop.set_option("focus_on_activate", "0").is_err());
}

fn tap_key(desktop: &mut Desktop, code: Keycode, time: &mut u32) {
    desktop.key(code, KeyState::Pressed, *time);
    *time += 10;
    desktop.key(code, KeyState::Released, *time);
    *time += 10;
}

#[test]
fn configured_keybindings_modes_modifiers_and_flags_drive_desktop() {
    const KC_1: Keycode = Keycode::new(10);
    const KC_2: Keycode = Keycode::new(11);
    const KC_R: Keycode = Keycode::new(27);
    const KC_P: Keycode = Keycode::new(33);
    const KC_J: Keycode = Keycode::new(44);
    const KC_CAPS: Keycode = Keycode::new(66);
    const KC_NUMLOCK: Keycode = Keycode::new(77);
    const KC_ESC: Keycode = Keycode::new(9);
    const KC_LCTRL: Keycode = Keycode::new(37);
    const KC_LALT: Keycode = Keycode::new(64);
    const KC_LSHIFT: Keycode = Keycode::new(50);
    const KC_M: Keycode = Keycode::new(58);
    const KC_LSUPER: Keycode = Keycode::new(133);

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("binds.conf");
    let env_marker = dir.path().join("env_spawn.txt");
    fs::write(
        &cfg_path,
        format!(
            "\
repeat_rate=40
repeat_delay=300
env=MANGO_BIND_ENV,ok_env_val
bind=ALT,2,view,2
bindc=ALT,r,setkeymode,resize
bindc=ALT,r,setlayout,grid
bindr=SUPER,Super_L,setlayout,grid
bindn=ALT,j,incnmaster,1
bindp=ALT,p,view,3
key_mode=resize
bind=NONE,m,setlayout,monocle
bind=NONE,Escape,setkeymode,default
key_mode=common
bind=SUPER,1,view,1
bind=SUPER+SHIFT,e,spawn,sh -c 'printf \"%s\" \"$MANGO_BIND_ENV\" > {0}.tmp && mv {0}.tmp {0}'
",
            env_marker.display()
        ),
    )
    .unwrap();

    let cfg = crate::config::MangoConfig::load_for_check(Some(&cfg_path)).unwrap();
    assert!(
        !cfg.errors.has_errors(),
        "{}",
        cfg.errors.format_detailed_report()
    );
    let display = smithay::reexports::wayland_server::Display::<Desktop>::new().unwrap();
    let mut desktop = Desktop::new_with_config(display.handle(), cfg).unwrap();
    let output = synthetic_output("HDMI-A-1", 0);
    desktop.space.map_output(&output, (0, 0));
    desktop.apply_tag_rules_for_output(&output);
    desktop.output_states.set_active("HDMI-A-1".into());

    let mut t = 100u32;

    // Wrong modifiers: Ctrl+Alt+2 must NOT trigger Alt+2.
    desktop.key(KC_LCTRL, KeyState::Pressed, t);
    t += 10;
    desktop.key(KC_LALT, KeyState::Pressed, t);
    t += 10;
    tap_key(&mut desktop, KC_2, &mut t);
    desktop.key(KC_LALT, KeyState::Released, t);
    t += 10;
    desktop.key(KC_LCTRL, KeyState::Released, t);
    t += 10;
    assert_eq!(desktop.view_for("HDMI-A-1"), TagSet::single(0));

    // Toggle CapsLock and NumLock on: CLEANMASK ignores lock modifiers.
    tap_key(&mut desktop, KC_CAPS, &mut t);
    tap_key(&mut desktop, KC_NUMLOCK, &mut t);
    desktop.key(KC_LALT, KeyState::Pressed, t);
    t += 10;
    tap_key(&mut desktop, KC_2, &mut t);
    desktop.key(KC_LALT, KeyState::Released, t);
    t += 10;
    assert_eq!(desktop.view_for("HDMI-A-1"), TagSet::single(1));

    // Mode isolation: bare 'm' in default mode does not switch to Monocle.
    tap_key(&mut desktop, KC_M, &mut t);
    assert_eq!(desktop.key_mode, "default");
    assert_eq!(desktop.layout_for("HDMI-A-1", 1), Layout::Tile);

    // Switch to 'resize' mode via Alt+r, run bare 'm', verify 'common' Super+1 still fires, then Escape back.
    desktop.key(KC_LALT, KeyState::Pressed, t);
    t += 10;
    tap_key(&mut desktop, KC_R, &mut t);
    desktop.key(KC_LALT, KeyState::Released, t);
    t += 10;
    assert_eq!(desktop.key_mode, "resize");
    assert_eq!(desktop.layout_for("HDMI-A-1", 1), Layout::Tile);
    tap_key(&mut desktop, KC_M, &mut t);
    assert_eq!(desktop.layout_for("HDMI-A-1", 1), Layout::Monocle);

    // Hold Super, press '1' (common mode), then release Super:
    // releasing Super must NOT trigger `bindr=SUPER,Super_L,setlayout,grid` because `1` invalidated tap hold.
    desktop.key(KC_LSUPER, KeyState::Pressed, t);
    t += 10;
    tap_key(&mut desktop, KC_1, &mut t);
    desktop.key(KC_LSUPER, KeyState::Released, t);
    t += 10;
    assert_eq!(desktop.view_for("HDMI-A-1"), TagSet::single(0));
    assert_ne!(desktop.layout_for("HDMI-A-1", 0), Layout::Grid);
    desktop.key(KC_LSUPER, KeyState::Pressed, t);
    t += 10;
    desktop.release_host_input(t);
    t += 10;
    assert_ne!(desktop.layout_for("HDMI-A-1", 0), Layout::Grid);

    // Exit resize mode with Escape, then clean Super_L tap DOES fire bindr.
    tap_key(&mut desktop, KC_ESC, &mut t);
    assert_eq!(desktop.key_mode, "default");
    tap_key(&mut desktop, KC_LSUPER, &mut t);
    assert_eq!(desktop.layout_for("HDMI-A-1", 0), Layout::Grid);

    // bindn (`norepeat`): repeat press on same held key does not double-increment master count.
    let initial_master = desktop.output_states.master_settings_for("HDMI-A-1", 0).0;
    desktop.key(KC_LALT, KeyState::Pressed, t);
    t += 10;
    desktop.key(KC_J, KeyState::Pressed, t);
    t += 10;
    desktop.key(KC_J, KeyState::Pressed, t);
    t += 10;
    desktop.key(KC_J, KeyState::Released, t);
    t += 10;
    // bindp (`pass`): triggers action WITHOUT marking KC_P in `desktop.shortcuts`.
    desktop.key(KC_P, KeyState::Pressed, t);
    t += 10;
    assert!(!desktop.shortcuts.contains(&KC_P));
    desktop.key(KC_P, KeyState::Released, t);
    t += 10;
    desktop.key(KC_LALT, KeyState::Released, t);
    t += 10;
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        initial_master + 1
    );
    assert_eq!(desktop.view_for("HDMI-A-1"), TagSet::single(2));

    // Spawn binding runs command with configured [env] variables.
    const KC_E: Keycode = Keycode::new(26);
    desktop.key(KC_LSUPER, KeyState::Pressed, t);
    t += 10;
    desktop.key(KC_LSHIFT, KeyState::Pressed, t);
    t += 10;
    tap_key(&mut desktop, KC_E, &mut t);
    desktop.key(KC_LSHIFT, KeyState::Released, t);
    t += 10;
    desktop.key(KC_LSUPER, KeyState::Released, t);

    let deadline = Instant::now() + Duration::from_secs(2);
    while !env_marker.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::read_to_string(&env_marker).unwrap(), "ok_env_val");
}

#[test]
fn reload_config_preserves_working_bindings_on_failure_and_reapplies_on_success() {
    const KC_2: Keycode = Keycode::new(11);
    const KC_3: Keycode = Keycode::new(12);
    const KC_LALT: Keycode = Keycode::new(64);

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("config.conf");
    let exec_marker = dir.path().join("reload_exec.txt");
    let once_marker = dir.path().join("reload_once.txt");

    fs::write(
        &cfg_path,
        "repeat_rate=33\nrepeat_delay=450\nbind=ALT,2,view,2\n",
    )
    .unwrap();
    let cfg = crate::config::MangoConfig::load_for_check(Some(&cfg_path)).unwrap();
    let display = smithay::reexports::wayland_server::Display::<Desktop>::new().unwrap();
    let mut desktop = Desktop::new_with_config(display.handle(), cfg).unwrap();
    let output = synthetic_output("HDMI-A-1", 0);
    desktop.space.map_output(&output, (0, 0));
    desktop.apply_tag_rules_for_output(&output);
    desktop.output_states.set_active("HDMI-A-1".into());

    let mut t = 500u32;

    // Break the config on disk with an invalid binding + invalid repeat_rate.
    fs::write(
        &cfg_path,
        "repeat_rate=99999\nbind=ALT,2,view,2\nbind=ALT,2,view,3\nbind=BADMOD,4,quit\n",
    )
    .unwrap();
    let err = desktop.reload_config(None).unwrap_err();
    assert!(err.contains("repeat_rate"));
    assert!(err.contains("unknown modifier"));
    assert!(desktop.last_reload_error.is_some());
    assert_eq!(desktop.config.keyboard.repeat_rate, 33);

    // Last working binding still switches to tag 2!
    desktop.key(KC_LALT, KeyState::Pressed, t);
    t += 10;
    tap_key(&mut desktop, KC_2, &mut t);
    desktop.key(KC_LALT, KeyState::Released, t);
    t += 10;
    assert_eq!(desktop.view_for("HDMI-A-1"), TagSet::single(1));

    // Fix the config with a new binding + `exec` + `exec_once` and reload cleanly.
    fs::write(
        &cfg_path,
        format!(
            "\
repeat_rate=50
repeat_delay=350
bind=ALT,3,view,3
exec=touch {}
exec_once=touch {}
",
            exec_marker.display(),
            once_marker.display()
        ),
    )
    .unwrap();
    desktop.reload_config(None).unwrap();
    assert!(desktop.last_reload_error.is_none());
    assert_eq!(desktop.config.keyboard.repeat_rate, 50);
    assert_eq!(desktop.config.keyboard.repeat_delay, 350);

    // Old Alt+2 binding no longer switches away from tag 2; new Alt+3 moves to tag 3.
    desktop.key(KC_LALT, KeyState::Pressed, t);
    t += 10;
    tap_key(&mut desktop, KC_2, &mut t);
    assert_eq!(desktop.view_for("HDMI-A-1"), TagSet::single(1));
    tap_key(&mut desktop, KC_3, &mut t);
    desktop.key(KC_LALT, KeyState::Released, t);
    assert_eq!(desktop.view_for("HDMI-A-1"), TagSet::single(2));

    let deadline = Instant::now() + Duration::from_secs(2);
    while !exec_marker.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(exec_marker.exists(), "exec should run on reload_config");
    assert!(
        !once_marker.exists(),
        "exec_once must not run again on reload_config"
    );
}

#[test]
fn window_rules_assign_float_tags_and_once_to_mapped_xdg_clients() {
    use std::{
        os::fd::AsFd,
        os::unix::net::UnixStream,
        sync::{Arc, mpsc},
        thread,
    };

    use smithay::reexports::wayland_server::Display;
    use wayland_client::{
        Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_buffer, wl_compositor, wl_output, wl_registry, wl_seat, wl_shm, wl_shm_pool,
            wl_surface,
        },
    };
    use wayland_protocols::{
        ext::foreign_toplevel_list::v1::client::{
            ext_foreign_toplevel_handle_v1 as foreign_handle,
            ext_foreign_toplevel_list_v1 as foreign_list,
        },
        xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base},
    };
    use wayland_protocols_wlr::foreign_toplevel::v1::client::{
        zwlr_foreign_toplevel_handle_v1 as task_window,
        zwlr_foreign_toplevel_manager_v1 as task_list,
    };

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct WindowSnap {
        app_id: String,
        title: String,
        floating: bool,
        tags: Vec<usize>,
        has_float_geometry: bool,
        foreign_toplevel_id: String,
    }

    enum ServerCmd {
        Snapshot(mpsc::Sender<Vec<WindowSnap>>),
        Reload(mpsc::Sender<Result<(), String>>),
        ActiveTags(mpsc::Sender<TagSet>),
    }

    #[derive(Default)]
    struct Client {
        configured: usize,
        close_requests: usize,
        toplevels: std::collections::HashMap<wayland_client::backend::ObjectId, ForeignWindow>,
        task_windows:
            std::collections::HashMap<task_window::ZwlrForeignToplevelHandleV1, TaskWindow>,
        task_list_finished: bool,
    }
    #[derive(Default)]
    struct ForeignWindow {
        id: String,
        title: String,
        app_id: String,
        done: usize,
    }
    #[derive(Default)]
    struct TaskWindow {
        title: String,
        app_id: String,
        states: Vec<u32>,
        output: Option<wl_output::WlOutput>,
        closed: bool,
    }
    impl TaskWindow {
        fn has(&self, state: task_window::State) -> bool {
            self.states.contains(&u32::from(state))
        }
    }
    impl Dispatch<task_list::ZwlrForeignToplevelManagerV1, ()> for Client {
        fn event(
            client: &mut Self,
            _: &task_list::ZwlrForeignToplevelManagerV1,
            event: task_list::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if matches!(event, task_list::Event::Finished) {
                client.task_list_finished = true;
            }
        }

        wayland_client::event_created_child!(Client, task_list::ZwlrForeignToplevelManagerV1, [
            task_list::EVT_TOPLEVEL_OPCODE => (task_window::ZwlrForeignToplevelHandleV1, ()),
        ]);
    }
    impl Dispatch<task_window::ZwlrForeignToplevelHandleV1, ()> for Client {
        fn event(
            client: &mut Self,
            handle: &task_window::ZwlrForeignToplevelHandleV1,
            event: task_window::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let entry = client.task_windows.entry(handle.clone()).or_default();
            match event {
                task_window::Event::Title { title } => entry.title = title,
                task_window::Event::AppId { app_id } => entry.app_id = app_id,
                task_window::Event::State { state } => {
                    entry.states = state
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .copied()
                        .map(u32::from_ne_bytes)
                        .collect();
                }
                task_window::Event::OutputEnter { output } => entry.output = Some(output),
                task_window::Event::OutputLeave { .. } => entry.output = None,
                task_window::Event::Closed => entry.closed = true,
                _ => {}
            }
        }
    }
    impl Dispatch<foreign_list::ExtForeignToplevelListV1, ()> for Client {
        fn event(
            _: &mut Self,
            _: &foreign_list::ExtForeignToplevelListV1,
            _: foreign_list::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }

        wayland_client::event_created_child!(Client, foreign_list::ExtForeignToplevelListV1, [
            foreign_list::EVT_TOPLEVEL_OPCODE => (foreign_handle::ExtForeignToplevelHandleV1, ()),
        ]);
    }
    impl Dispatch<foreign_handle::ExtForeignToplevelHandleV1, ()> for Client {
        fn event(
            client: &mut Self,
            handle: &foreign_handle::ExtForeignToplevelHandleV1,
            event: foreign_handle::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let entry = client.toplevels.entry(handle.id()).or_default();
            match event {
                foreign_handle::Event::Identifier { identifier } => entry.id = identifier,
                foreign_handle::Event::Title { title } => entry.title = title,
                foreign_handle::Event::AppId { app_id } => entry.app_id = app_id,
                foreign_handle::Event::Done => entry.done += 1,
                foreign_handle::Event::Closed => {
                    client.toplevels.remove(&handle.id());
                    handle.destroy();
                }
                _ => {}
            }
        }
    }
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Client {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Client {
        fn event(
            _: &mut Self,
            wm: &xdg_wm_base::XdgWmBase,
            event: xdg_wm_base::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_wm_base::Event::Ping { serial } = event {
                wm.pong(serial);
            }
        }
    }
    impl Dispatch<xdg_surface::XdgSurface, ()> for Client {
        fn event(
            client: &mut Self,
            xdg_surface: &xdg_surface::XdgSurface,
            event: xdg_surface::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_surface::Event::Configure { serial } = event {
                client.configured += 1;
                xdg_surface.ack_configure(serial);
            }
        }
    }
    delegate_noop!(Client: ignore wl_compositor::WlCompositor);
    delegate_noop!(Client: ignore wl_surface::WlSurface);
    delegate_noop!(Client: ignore wl_shm::WlShm);
    delegate_noop!(Client: ignore wl_shm_pool::WlShmPool);
    delegate_noop!(Client: ignore wl_buffer::WlBuffer);
    delegate_noop!(Client: ignore wl_seat::WlSeat);
    delegate_noop!(Client: ignore wl_output::WlOutput);
    impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Client {
        fn event(
            client: &mut Self,
            _: &xdg_toplevel::XdgToplevel,
            event: xdg_toplevel::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if matches!(event, xdg_toplevel::Event::Close) {
                client.close_requests += 1;
            }
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("window-rules.conf");
    fs::write(
        &cfg_path,
        "\
tag_rule=id:3,open_as_floating:1
window_rule=app_id:^org\\.test\\.FloatApp$,is_floating:1
window_rule=app_id:^org\\.test\\.TaggedApp$,title:Alpha,tags:2|3
window_rule=app_id:^org\\.test\\.ForceTiledOnFloatTag$,tags:3,is_floating:0
window_rule=app_id:^org\\.test\\.TagThreeDefault$,tags:3
window_rule=app_id:^org\\.test\\.QuietApp$,tags:4,is_tag_silent:1
window_rule_once=app_id:^org\\.test\\.OnceApp$,is_floating:1,tags:2
window_rule=title:broken,is_floating:1
",
    )
    .unwrap();

    let cfg = crate::config::MangoConfig::load_for_check(Some(&cfg_path)).unwrap();
    assert!(
        !cfg.errors.has_errors(),
        "{}",
        cfg.errors.format_detailed_report()
    );

    let (server_socket, client_socket) = UnixStream::pair().unwrap();
    let (cmd_tx, cmd_rx) = mpsc::channel::<ServerCmd>();
    let (ready_tx, ready_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut display = Display::<Desktop>::new().unwrap();
        let mut desktop = Desktop::new_with_config(display.handle(), cfg).unwrap();
        let output = synthetic_output("HDMI-A-1", 0);
        output.create_global::<Desktop>(&display.handle());
        desktop.space.map_output(&output, (0, 0));
        desktop.apply_tag_rules_for_output(&output);
        desktop.output_states.set_active("HDMI-A-1".into());
        display
            .handle()
            .insert_client(
                server_socket,
                Arc::new(crate::protocols::ClientState::default()),
            )
            .unwrap();
        ready_tx.send(()).unwrap();
        loop {
            display.dispatch_clients(&mut desktop).unwrap();
            desktop.sync_taskbars();
            display.flush_clients().unwrap();
            match cmd_rx.recv_timeout(Duration::from_millis(1)) {
                Ok(ServerCmd::Snapshot(reply)) => {
                    let snaps = desktop
                        .mapped_windows()
                        .map(|entry| {
                            let (app_id, title) = crate::desktop::window_identifiers(&entry.window);
                            WindowSnap {
                                app_id: app_id.unwrap_or_default(),
                                title: title.unwrap_or_default(),
                                floating: entry.floating,
                                tags: entry.tags.numbers().collect(),
                                has_float_geometry: entry.float_geometry.is_some(),
                                foreign_toplevel_id: entry.foreign_toplevel_id().unwrap(),
                            }
                        })
                        .collect();
                    let _ = reply.send(snaps);
                }
                Ok(ServerCmd::Reload(reply)) => {
                    let res = desktop.reload_config(None);
                    let _ = reply.send(res);
                }
                Ok(ServerCmd::ActiveTags(reply)) => {
                    let _ = reply.send(desktop.view());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let snapshot = || {
        let (tx, rx) = mpsc::channel();
        cmd_tx.send(ServerCmd::Snapshot(tx)).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap()
    };
    let current_tags = || {
        let (tx, rx) = mpsc::channel();
        cmd_tx.send(ServerCmd::ActiveTags(tx)).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap()
    };

    let connection = Connection::from_socket(client_socket).unwrap();
    let (globals, mut queue) = registry_queue_init::<Client>(&connection).unwrap();
    let handle = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&handle, 1..=5, ()).unwrap();
    let wm_base: xdg_wm_base::XdgWmBase = globals.bind(&handle, 1..=5, ()).unwrap();
    let shm: wl_shm::WlShm = globals.bind(&handle, 1..=1, ()).unwrap();

    let shm_file = tempfile::tempfile().unwrap();
    shm_file.set_len(64).unwrap();
    let pool = shm.create_pool(shm_file.as_fd(), 64, &handle, ());
    let buffer = pool.create_buffer(0, 4, 4, 16, wl_shm::Format::Argb8888, &handle, ());

    let mut client = Client::default();
    let mut spawn_mapped_window = |app_id: Option<&str>, title: Option<&str>| {
        let surface = compositor.create_surface(&handle, ());
        let xdg_surface = wm_base.get_xdg_surface(&surface, &handle, ());
        let toplevel = xdg_surface.get_toplevel(&handle, ());
        if let Some(id) = app_id {
            toplevel.set_app_id(id.to_owned());
        }
        if let Some(t) = title {
            toplevel.set_title(t.to_owned());
        }
        surface.commit();
        let before = client.configured;
        while client.configured == before {
            queue.blocking_dispatch(&mut client).unwrap();
        }
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        queue.roundtrip(&mut client).unwrap();
        (surface, xdg_surface, toplevel)
    };

    let (surface, xdg_surface, toplevel) =
        spawn_mapped_window(Some("org.test.FloatApp"), Some("Player"));
    let _w2 = spawn_mapped_window(Some("org.test.TaggedApp"), Some("Alpha Omega"));
    assert_eq!(current_tags(), TagSet::parse("2|3").unwrap());
    let _w3 = spawn_mapped_window(Some("org.test.TaggedApp"), Some("Other"));
    let _w4 = spawn_mapped_window(Some("org.test.ForceTiledOnFloatTag"), Some("Tiled"));
    let _w5 = spawn_mapped_window(Some("org.test.TagThreeDefault"), Some("TagThree"));
    let _w6 = spawn_mapped_window(Some("org.test.OnceApp"), Some("Once1"));
    let _w7 = spawn_mapped_window(Some("org.test.OnceApp"), Some("Once2"));
    let _w8 = spawn_mapped_window(Some("org.test.Unlabelled"), None);
    let _quiet = spawn_mapped_window(Some("org.test.QuietApp"), Some("Quiet"));
    assert_eq!(current_tags(), TagSet::parse("2|3").unwrap());

    let snaps = snapshot();
    assert_eq!(snaps.len(), 9);
    let find = |id: &str, title: &str| {
        snaps
            .iter()
            .find(|s| s.app_id == id && s.title == title)
            .expect("mapped client missing")
    };

    let float_app = find("org.test.FloatApp", "Player");
    assert!(float_app.floating);
    assert!(float_app.has_float_geometry);
    assert_eq!(float_app.tags, vec![1]);

    let tagged_alpha = find("org.test.TaggedApp", "Alpha Omega");
    assert!(!tagged_alpha.floating);
    assert_eq!(tagged_alpha.tags, vec![2, 3]);

    let tagged_other = find("org.test.TaggedApp", "Other");
    assert!(!tagged_other.floating);
    assert_eq!(tagged_other.tags, vec![2, 3]);

    let forced_tiled = find("org.test.ForceTiledOnFloatTag", "Tiled");
    assert!(!forced_tiled.floating);
    assert_eq!(forced_tiled.tags, vec![3]);

    let tag3_default = find("org.test.TagThreeDefault", "TagThree");
    assert!(tag3_default.floating);
    assert_eq!(tag3_default.tags, vec![3]);

    let once1 = find("org.test.OnceApp", "Once1");
    assert!(once1.floating);
    assert_eq!(once1.tags, vec![2]);

    let once2 = find("org.test.OnceApp", "Once2");
    assert!(!once2.floating);
    assert_eq!(once2.tags, vec![2, 3]);

    let broken = find("org.test.Unlabelled", "");
    assert!(broken.floating);
    assert_eq!(find("org.test.QuietApp", "Quiet").tags, vec![4]);

    // Reloading config clears one-shot tracking, so the next OnceApp matches again.
    let (rtx, rrx) = mpsc::channel();
    cmd_tx.send(ServerCmd::Reload(rtx)).unwrap();
    rrx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    let _w9 = spawn_mapped_window(Some("org.test.OnceApp"), Some("OnceAfterReload"));
    let after = snapshot();
    let once3 = after
        .iter()
        .find(|s| s.title == "OnceAfterReload")
        .expect("reloaded OnceApp missing");
    assert!(once3.floating);
    assert_eq!(once3.tags, vec![2]);

    // A list bound after mapping reports all existing windows and their current metadata.
    let _list: foreign_list::ExtForeignToplevelListV1 = globals.bind(&handle, 1..=1, ()).unwrap();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(client.toplevels.len(), after.len());
    let id = &float_app.foreign_toplevel_id;
    let find_handle = |client: &Client| {
        client
            .toplevels
            .iter()
            .find_map(|(handle, entry)| (entry.id == *id).then(|| handle.clone()))
            .unwrap()
    };
    let original_handle = find_handle(&client);
    let original = &client.toplevels[&original_handle];
    assert_eq!(original.title, "Player");
    assert_eq!(original.app_id, "org.test.FloatApp");
    assert_eq!(original.done, 1);

    let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ()).unwrap();
    let taskbar: task_list::ZwlrForeignToplevelManagerV1 =
        globals.bind(&handle, 2..=2, ()).unwrap();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(client.task_windows.len(), after.len());
    let task_for_title = |client: &Client, title: &str| {
        client
            .task_windows
            .iter()
            .find(|(_, window)| window.title == title && !window.closed)
            .map(|(handle, _)| handle.clone())
            .unwrap()
    };
    let task = task_for_title(&client, "Player");
    // Panels may bind wl_output after the manager.
    let output: wl_output::WlOutput = globals.bind(&handle, 1..=1, ()).unwrap();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(client.task_windows[&task].output.as_ref(), Some(&output));

    task.set_maximized();
    queue.roundtrip(&mut client).unwrap();
    assert!(client.task_windows[&task].has(task_window::State::Maximized));
    task.set_minimized();
    queue.roundtrip(&mut client).unwrap();
    assert!(client.task_windows[&task].has(task_window::State::Minimized));
    task.activate(&seat);
    queue.roundtrip(&mut client).unwrap();
    let restored = &client.task_windows[&task];
    assert!(!restored.has(task_window::State::Minimized));
    assert!(restored.has(task_window::State::Maximized));
    assert!(restored.has(task_window::State::Activated));
    assert_eq!(current_tags(), TagSet::FIRST);

    task.unset_maximized();
    task.set_fullscreen(Some(&output));
    queue.roundtrip(&mut client).unwrap();
    assert!(client.task_windows[&task].has(task_window::State::Fullscreen));
    assert!(!client.task_windows[&task].has(task_window::State::Maximized));
    task.unset_fullscreen();
    queue.roundtrip(&mut client).unwrap();
    assert!(!client.task_windows[&task].has(task_window::State::Fullscreen));

    toplevel.set_title("Renamed player".into());
    toplevel.set_app_id("org.test.Renamed".into());
    queue.roundtrip(&mut client).unwrap();
    let renamed = &client.toplevels[&original_handle];
    assert_eq!(renamed.id, *id);
    assert_eq!(renamed.title, "Renamed player");
    assert_eq!(renamed.app_id, "org.test.Renamed");
    assert!(renamed.done > 1);
    assert_eq!(client.task_windows[&task].title, "Renamed player");
    assert_eq!(client.task_windows[&task].app_id, "org.test.Renamed");

    surface.attach(None, 0, 0);
    surface.commit();
    queue.roundtrip(&mut client).unwrap();
    assert!(!client.toplevels.contains_key(&original_handle));
    assert!(client.task_windows[&task].closed);

    let before = client.configured;
    toplevel.set_title("Mapped again".into());
    surface.commit();
    queue.roundtrip(&mut client).unwrap();
    assert!(client.configured > before);
    assert_eq!(client.toplevels.len(), after.len() - 1);
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(client.toplevels.len(), after.len());
    let remapped = client
        .toplevels
        .values()
        .find(|entry| {
            !after
                .iter()
                .any(|window| window.foreign_toplevel_id == entry.id)
        })
        .unwrap();
    assert_eq!(remapped.done, 1);
    assert!(
        snapshot()
            .iter()
            .any(|window| window.foreign_toplevel_id == remapped.id)
    );

    let new_task = task_for_title(&client, "Mapped again");
    assert_ne!(task, new_task);
    task.close();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(client.close_requests, 0);
    task.destroy();
    taskbar.stop();
    queue.roundtrip(&mut client).unwrap();
    assert!(client.task_list_finished);
    new_task.close();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(client.close_requests, 1);
    assert!(!client.task_windows[&new_task].closed);

    toplevel.destroy();
    xdg_surface.destroy();
    surface.destroy();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(client.toplevels.len(), after.len() - 1);
    assert!(client.task_windows[&new_task].closed);

    drop(cmd_tx);
    server.join().unwrap();
}

#[test]
fn shortcut_repeat_fires_after_delay_and_cadence_and_stops_on_release() {
    const KC_LALT: Keycode = Keycode::new(64);
    const KC_J: Keycode = Keycode::new(44);
    const KC_P: Keycode = Keycode::new(33);

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("repeat.conf");
    fs::write(
        &cfg_path,
        "\
repeat_rate=50
repeat_delay=200
bind=ALT,j,incnmaster,1
bindp=ALT,p,incnmaster,10
",
    )
    .unwrap();
    let cfg = crate::config::MangoConfig::load_for_check(Some(&cfg_path)).unwrap();
    assert!(!cfg.errors.has_errors());

    let display = smithay::reexports::wayland_server::Display::<Desktop>::new().unwrap();
    let mut desktop = Desktop::new_with_config(display.handle(), cfg).unwrap();
    let output = synthetic_output("HDMI-A-1", 0);
    desktop.space.map_output(&output, (0, 0));
    desktop.apply_tag_rules_for_output(&output);
    desktop.output_states.set_active("HDMI-A-1".into());

    let base_master = desktop.output_states.master_settings_for("HDMI-A-1", 0).0;
    let t0 = Instant::now();

    // Press Alt+j: fires once immediately and arms repeat for repeat_delay (200ms).
    desktop.key_at(KC_LALT, KeyState::Pressed, 100, t0);
    desktop.key_at(KC_J, KeyState::Pressed, 110, t0);
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 1
    );
    assert_eq!(
        desktop.next_shortcut_repeat_timeout(t0),
        Some(Duration::from_millis(200))
    );

    // Before repeat_delay: must not repeat.
    assert!(!desktop.process_shortcut_repeats(t0 + Duration::from_millis(199)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 1
    );

    // At repeat_delay (200ms): fires repeat #1 and re-arms for 1000/50 = 20ms.
    assert!(desktop.process_shortcut_repeats(t0 + Duration::from_millis(200)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 2
    );
    assert_eq!(
        desktop.next_shortcut_repeat_timeout(t0 + Duration::from_millis(200)),
        Some(Duration::from_millis(20))
    );

    // Before next interval (219ms): must not fire.
    assert!(!desktop.process_shortcut_repeats(t0 + Duration::from_millis(219)));

    // At 220ms: fires repeat #2.
    assert!(desktop.process_shortcut_repeats(t0 + Duration::from_millis(220)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 3
    );

    // Even after a large stall (e.g. +200ms), a single wakeup executes one repeat tick.
    assert!(desktop.process_shortcut_repeats(t0 + Duration::from_millis(420)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 4
    );

    // Releasing the bound key disarms shortcut repeat immediately.
    desktop.key_at(
        KC_J,
        KeyState::Released,
        530,
        t0 + Duration::from_millis(430),
    );
    assert_eq!(
        desktop.next_shortcut_repeat_timeout(t0 + Duration::from_millis(430)),
        None
    );
    assert!(!desktop.process_shortcut_repeats(t0 + Duration::from_millis(600)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 4
    );

    // Releasing modifier while bound key stays held also disarms shortcut repeat.
    let t1 = t0 + Duration::from_millis(700);
    desktop.key_at(KC_J, KeyState::Pressed, 700, t1);
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 5
    );
    assert!(desktop.next_shortcut_repeat_timeout(t1).is_some());
    desktop.key_at(
        KC_LALT,
        KeyState::Released,
        750,
        t1 + Duration::from_millis(50),
    );
    assert_eq!(
        desktop.next_shortcut_repeat_timeout(t1 + Duration::from_millis(50)),
        None
    );
    assert!(!desktop.process_shortcut_repeats(t1 + Duration::from_millis(500)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 5
    );
    desktop.key_at(
        KC_J,
        KeyState::Released,
        800,
        t1 + Duration::from_millis(100),
    );

    // bindp (`pass`) runs once on initial press and never arms compositor repeat.
    let t2 = t0 + Duration::from_secs(2);
    desktop.key_at(KC_LALT, KeyState::Pressed, 2000, t2);
    desktop.key_at(KC_P, KeyState::Pressed, 2010, t2);
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 15
    );
    assert_eq!(desktop.next_shortcut_repeat_timeout(t2), None);
    assert!(!desktop.process_shortcut_repeats(t2 + Duration::from_secs(1)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 15
    );
}

#[test]
fn shortcut_repeat_respects_bindn_focus_loss_key_mode_and_config_reload() {
    const KC_LALT: Keycode = Keycode::new(64);
    const KC_LSUPER: Keycode = Keycode::new(133);
    const KC_J: Keycode = Keycode::new(44);
    const KC_N: Keycode = Keycode::new(57);
    const KC_R: Keycode = Keycode::new(27);

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("repeat-edge.conf");
    fs::write(
        &cfg_path,
        "\
repeat_rate=40
repeat_delay=150
bind=ALT,j,incnmaster,1
bindn=ALT,n,incnmaster,1
bindr=SUPER,Super_L,setlayout,grid
bind=ALT,r,setkeymode,resize
key_mode=resize
bind=ALT,r,incnmaster,10
",
    )
    .unwrap();
    let cfg = crate::config::MangoConfig::load_for_check(Some(&cfg_path)).unwrap();
    assert!(!cfg.errors.has_errors());

    let display = smithay::reexports::wayland_server::Display::<Desktop>::new().unwrap();
    let mut desktop = Desktop::new_with_config(display.handle(), cfg).unwrap();
    let output = synthetic_output("HDMI-A-1", 0);
    desktop.space.map_output(&output, (0, 0));
    desktop.apply_tag_rules_for_output(&output);
    desktop.output_states.set_active("HDMI-A-1".into());

    let base_master = desktop.output_states.master_settings_for("HDMI-A-1", 0).0;
    let t0 = Instant::now();

    // 1. bindn fires once on press, does not arm timer repeat, and ignores duplicate press.
    desktop.key_at(KC_LALT, KeyState::Pressed, 10, t0);
    desktop.key_at(KC_N, KeyState::Pressed, 20, t0);
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 1
    );
    assert_eq!(desktop.next_shortcut_repeat_timeout(t0), None);
    assert!(!desktop.process_shortcut_repeats(t0 + Duration::from_millis(500)));
    desktop.key_at(KC_N, KeyState::Pressed, 30, t0 + Duration::from_millis(200));
    desktop.key_at(
        KC_N,
        KeyState::Released,
        40,
        t0 + Duration::from_millis(220),
    );
    desktop.key_at(
        KC_LALT,
        KeyState::Released,
        50,
        t0 + Duration::from_millis(230),
    );
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 1
    );

    // 2. Host focus loss clears held repeat and cancels pending bindr release tap.
    let t1 = t0 + Duration::from_secs(1);
    desktop.key_at(KC_LALT, KeyState::Pressed, 1000, t1);
    desktop.key_at(KC_J, KeyState::Pressed, 1010, t1);
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 2
    );
    assert!(desktop.next_shortcut_repeat_timeout(t1).is_some());
    desktop.release_host_input(1050);
    assert_eq!(
        desktop.next_shortcut_repeat_timeout(t1 + Duration::from_millis(50)),
        None
    );
    assert!(!desktop.process_shortcut_repeats(t1 + Duration::from_millis(500)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 2
    );

    // Hold Super_L (bindr) and lose host focus: bindr tap must NOT trigger.
    let t2 = t0 + Duration::from_secs(2);
    desktop.key_at(KC_LSUPER, KeyState::Pressed, 2000, t2);
    desktop.release_host_input(2050);
    assert_eq!(desktop.layout_for("HDMI-A-1", 0), Layout::Tile);

    // 3. Key-mode change while a key is held stops repeat (including setkeymode key itself).
    let t3 = t0 + Duration::from_secs(3);
    desktop.key_at(KC_LALT, KeyState::Pressed, 3000, t3);
    desktop.key_at(KC_R, KeyState::Pressed, 3010, t3);
    assert_eq!(desktop.key_mode, "resize");
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 2
    );
    assert_eq!(desktop.next_shortcut_repeat_timeout(t3), None);
    assert!(!desktop.process_shortcut_repeats(t3 + Duration::from_millis(500)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 2
    );
    desktop.key_at(
        KC_R,
        KeyState::Released,
        3520,
        t3 + Duration::from_millis(510),
    );
    desktop.key_at(
        KC_LALT,
        KeyState::Released,
        3530,
        t3 + Duration::from_millis(520),
    );
    desktop.set_key_mode("default");

    // Switching key_mode externally while another repeating binding is held stops it too.
    let t4 = t0 + Duration::from_secs(4);
    desktop.key_at(KC_LALT, KeyState::Pressed, 4000, t4);
    desktop.key_at(KC_J, KeyState::Pressed, 4010, t4);
    assert!(desktop.process_shortcut_repeats(t4 + Duration::from_millis(150)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 4
    );
    desktop.set_key_mode("resize");
    assert_eq!(
        desktop.next_shortcut_repeat_timeout(t4 + Duration::from_millis(160)),
        None
    );
    assert!(!desktop.process_shortcut_repeats(t4 + Duration::from_millis(400)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 4
    );
    desktop.key_at(
        KC_J,
        KeyState::Released,
        4410,
        t4 + Duration::from_millis(410),
    );
    desktop.key_at(
        KC_LALT,
        KeyState::Released,
        4420,
        t4 + Duration::from_millis(420),
    );
    desktop.set_key_mode("default");

    // 4. Config reload while held: failed reload keeps working repeat; successful reload disarms it.
    let t5 = t0 + Duration::from_secs(5);
    desktop.key_at(KC_LALT, KeyState::Pressed, 5000, t5);
    desktop.key_at(KC_J, KeyState::Pressed, 5010, t5);
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 5
    );
    fs::write(&cfg_path, "bind=BADMOD,j,quit\n").unwrap();
    assert!(desktop.reload_config(None).is_err());
    assert!(desktop.process_shortcut_repeats(t5 + Duration::from_millis(150)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 6
    );

    fs::write(
        &cfg_path,
        "repeat_rate=40\nrepeat_delay=150\nbind=ALT,j,view,2\n",
    )
    .unwrap();
    desktop.reload_config(None).unwrap();
    assert_eq!(
        desktop.next_shortcut_repeat_timeout(t5 + Duration::from_millis(160)),
        None
    );
    assert!(!desktop.process_shortcut_repeats(t5 + Duration::from_millis(400)));
    assert_eq!(desktop.view_for("HDMI-A-1"), TagSet::single(0));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        base_master + 6
    );
}

#[test]
fn shortcut_repeat_cancels_on_keymap_and_repeat_changes_and_preserves_chain_termination() {
    const KC_LALT: Keycode = Keycode::new(64);
    const KC_C: Keycode = Keycode::new(54);
    const KC_G: Keycode = Keycode::new(42);
    const KC_J: Keycode = Keycode::new(44);
    const KC_K: Keycode = Keycode::new(45);
    const KC_Y: Keycode = Keycode::new(29);

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("keymap-repeat.conf");
    let base_conf = "\
xkb_rules_layout=us
repeat_rate=40
repeat_delay=150
binds=ALT,j,incnmaster,1
bindc=ALT,k,incnmaster,1
bindc=ALT,k,incnmaster,2
bindc=ALT,c,incnmaster,1
bindc=ALT,c,setkeymode,resize
bindc=ALT,c,incnmaster,50
bindc=ALT,g,reload_config
bindc=ALT,g,incnmaster,50
bind=ALT,y,setoption,xkb_rules_layout,fr
";
    fs::write(&cfg_path, base_conf).unwrap();
    let cfg = crate::config::MangoConfig::load_for_check(Some(&cfg_path)).unwrap();
    assert!(!cfg.errors.has_errors());

    let display = smithay::reexports::wayland_server::Display::<Desktop>::new().unwrap();
    let mut desktop = Desktop::new_with_config(display.handle(), cfg).unwrap();
    let output = synthetic_output("HDMI-A-1", 0);
    desktop.space.map_output(&output, (0, 0));
    desktop.apply_tag_rules_for_output(&output);
    desktop.output_states.set_active("HDMI-A-1".into());

    let mut expected_master = desktop.output_states.master_settings_for("HDMI-A-1", 0).0;
    let t0 = Instant::now();

    // 1. Non-terminating `bindc` chain repeats all chained actions together.
    desktop.key_at(KC_LALT, KeyState::Pressed, 10, t0);
    desktop.key_at(KC_K, KeyState::Pressed, 20, t0);
    expected_master += 3;
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        expected_master
    );
    assert!(desktop.process_shortcut_repeats(t0 + Duration::from_millis(150)));
    expected_master += 3;
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        expected_master
    );
    desktop.key_at(
        KC_K,
        KeyState::Released,
        190,
        t0 + Duration::from_millis(160),
    );

    // 2. Dispatch-chain termination at SetKeyMode stops trailing `bindc` and disarms repeat.
    let t1 = t0 + Duration::from_millis(300);
    desktop.key_at(KC_C, KeyState::Pressed, 300, t1);
    expected_master += 1;
    assert_eq!(desktop.key_mode, "resize");
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        expected_master
    );
    assert_eq!(desktop.next_shortcut_repeat_timeout(t1), None);
    assert!(!desktop.process_shortcut_repeats(t1 + Duration::from_millis(300)));
    desktop.key_at(
        KC_C,
        KeyState::Released,
        620,
        t1 + Duration::from_millis(310),
    );
    desktop.set_key_mode("default");

    // 3. Dispatch-chain termination at ReloadConfig stops trailing `bindc` and disarms repeat.
    let t2 = t0 + Duration::from_millis(800);
    desktop.key_at(KC_G, KeyState::Pressed, 800, t2);
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        expected_master
    );
    assert_eq!(desktop.next_shortcut_repeat_timeout(t2), None);
    assert!(!desktop.process_shortcut_repeats(t2 + Duration::from_millis(300)));
    desktop.key_at(
        KC_G,
        KeyState::Released,
        1120,
        t2 + Duration::from_millis(310),
    );

    // 4. Changing XKB keymap via setoption cancels a held repeat (including binds).
    let t3 = t0 + Duration::from_secs(2);
    desktop.key_at(KC_J, KeyState::Pressed, 2000, t3);
    expected_master += 1;
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        expected_master
    );
    assert!(desktop.process_shortcut_repeats(t3 + Duration::from_millis(150)));
    expected_master += 1;
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        expected_master
    );
    desktop.set_option("xkb_rules_layout", "de").unwrap();
    assert_eq!(
        desktop.next_shortcut_repeat_timeout(t3 + Duration::from_millis(160)),
        None
    );
    assert!(!desktop.process_shortcut_repeats(t3 + Duration::from_millis(400)));
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        expected_master
    );
    desktop.key_at(
        KC_J,
        KeyState::Released,
        2410,
        t3 + Duration::from_millis(410),
    );

    // Holding a key bound to `setoption,xkb_rules_layout,...` itself must not arm repeat.
    let t4 = t0 + Duration::from_secs(3);
    desktop.key_at(KC_Y, KeyState::Pressed, 3000, t4);
    assert_eq!(desktop.config.keyboard.layout, "fr");
    assert_eq!(desktop.next_shortcut_repeat_timeout(t4), None);
    assert!(!desktop.process_shortcut_repeats(t4 + Duration::from_millis(300)));
    desktop.key_at(
        KC_Y,
        KeyState::Released,
        3310,
        t4 + Duration::from_millis(310),
    );

    // 5. Changing repeat_rate or repeat_delay via setoption cancels a held repeat;
    //    invalid setoption values fail without cancelling the active repeat.
    let t5 = t0 + Duration::from_secs(4);
    desktop.key_at(KC_J, KeyState::Pressed, 4000, t5);
    expected_master += 1;
    assert!(desktop.set_option("repeat_rate", "0").is_err());
    assert!(desktop.process_shortcut_repeats(t5 + Duration::from_millis(150)));
    expected_master += 1;
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        expected_master
    );
    desktop.set_option("repeat_rate", "80").unwrap();
    assert_eq!(
        desktop.next_shortcut_repeat_timeout(t5 + Duration::from_millis(160)),
        None
    );
    assert!(!desktop.process_shortcut_repeats(t5 + Duration::from_millis(400)));
    desktop.key_at(
        KC_J,
        KeyState::Released,
        4410,
        t5 + Duration::from_millis(410),
    );

    let t6 = t0 + Duration::from_secs(5);
    desktop.key_at(KC_J, KeyState::Pressed, 5000, t6);
    expected_master += 1;
    assert!(desktop.next_shortcut_repeat_timeout(t6).is_some());
    desktop.set_option("repeat_delay", "250").unwrap();
    assert_eq!(
        desktop.next_shortcut_repeat_timeout(t6 + Duration::from_millis(10)),
        None
    );
    assert!(!desktop.process_shortcut_repeats(t6 + Duration::from_millis(400)));
    desktop.key_at(
        KC_J,
        KeyState::Released,
        5410,
        t6 + Duration::from_millis(410),
    );

    // 6. Reloading config with changed variant/repeat (keeping key_bindings identical) cancels repeat.
    let t7 = t0 + Duration::from_secs(6);
    desktop.key_at(KC_J, KeyState::Pressed, 6000, t7);
    expected_master += 1;
    assert!(desktop.next_shortcut_repeat_timeout(t7).is_some());
    fs::write(
        &cfg_path,
        base_conf.replacen(
            "xkb_rules_layout=us",
            "xkb_rules_layout=us\nxkb_rules_variant=altgr-intl",
            1,
        ),
    )
    .unwrap();
    desktop.reload_config(None).unwrap();
    assert_eq!(
        desktop.next_shortcut_repeat_timeout(t7 + Duration::from_millis(10)),
        None
    );
    assert!(!desktop.process_shortcut_repeats(t7 + Duration::from_millis(400)));
    desktop.key_at(
        KC_J,
        KeyState::Released,
        6410,
        t7 + Duration::from_millis(410),
    );
    desktop.key_at(
        KC_LALT,
        KeyState::Released,
        6420,
        t7 + Duration::from_millis(420),
    );
    assert_eq!(
        desktop.output_states.master_settings_for("HDMI-A-1", 0).0,
        expected_master
    );
}

#[test]
fn unplug_and_reconnect_keep_pointer_on_a_mapped_output() {
    let display = smithay::reexports::wayland_server::Display::<Desktop>::new().unwrap();
    let mut desktop = Desktop::new(display.handle()).unwrap();
    let left = synthetic_output("left", -1920);
    let right = synthetic_output("right", 0);
    for output in [&left, &right] {
        desktop.space.map_output(output, output.current_location());
        desktop.apply_tag_rules_for_output(output);
    }
    let pointer = desktop.seat.get_pointer().unwrap();
    pointer.set_location((450., 320.).into());
    desktop.space.unmap_output(&right);
    desktop.remove_output(&right);
    let pos = pointer.current_location();
    assert!(pos.x < 0. && pos.x > -1.);
    assert_eq!(pos.y, 320.);
    desktop.space.unmap_output(&left);
    desktop.remove_output(&left);
    assert!(desktop.surface_under(pos).is_none());
    desktop.space.map_output(&right, (0, 0));
    desktop.apply_tag_rules_for_output(&right);
    assert_eq!(pointer.current_location(), Point::from((0., 320.)));
}

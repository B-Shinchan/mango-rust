use std::fs;

use smithay::{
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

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
            focus_color: crate::common::types::ColorRgba::from_u32_rgba(0xc9b890ff),
            root_color: crate::common::types::ColorRgba::from_u32_rgba(0x201b14ff),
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

    // Unsupported fields (e.g. tag_rule.no_hide) are valid upstream
    // syntax tracked explicitly as unapplied without error.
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

#[test]
fn valid_conf_and_toml_bindings_modes_flags_and_env_exec_match() {
    let dir = tempfile::tempdir().unwrap();
    let conf_path = dir.path().join("binds.conf");
    let toml_path = dir.path().join("binds.toml");

    fs::write(
        &conf_path,
        "\
var=MOD,SUPER+SHIFT
xkb_rules_layout=us,de
repeat_rate=40
repeat_delay=300
env=MANGO_TEST_ENV,hello
exec=true exec
exec_once=true once
key_mode=default
bind=$MOD,Return,spawn,foot --title \"hi\"
bindr=SUPER,Super_L,switch_layout
binds=ALT,I,restore_minimized
bindp=NONE,code:10,view,1
bindnc=ALT,j,focusstack,next
key_mode=resize
bind=NONE,Escape,setkeymode,default
key_mode=common
bindl=CTRL+ALT,Delete,quit
bindc=ALT,j,togglefloating
",
    )
    .unwrap();

    fs::write(
        &toml_path,
        "\
[var]
MOD = \"SUPER+SHIFT\"

[global]
xkb_rules_layout = \"us,de\"
repeat_rate = 40
repeat_delay = 300
exec = [\"true exec\"]
exec_once = [\"true once\"]

[env]
MANGO_TEST_ENV = \"hello\"

[bind.default]
\"$MOD+Return\" = \"spawn,foot --title \\\"hi\\\"\"

[bind.default.release]
\"SUPER+Super_L\" = \"switch_layout\"

[bind.default.sym]
\"ALT+I\" = \"restore_minimized\"

[bind.default.pass]
\"code:10\" = \"view,1\"

[bind.default.norepeat.conflict]
\"ALT+j\" = \"focusstack,next\"

[bind.resize]
\"Escape\" = \"setkeymode,default\"

[bind.common.lock]
\"CTRL+ALT+Delete\" = \"quit\"

[bind.common.conflict]
\"ALT+j\" = \"togglefloating\"
",
    )
    .unwrap();

    let conf = MangoConfig::load_for_check(Some(&conf_path)).unwrap();
    let toml_cfg = MangoConfig::load_for_check(Some(&toml_path)).unwrap();
    assert!(
        !conf.errors.has_errors(),
        "{}",
        conf.errors.format_detailed_report()
    );
    assert!(
        !toml_cfg.errors.has_errors(),
        "{}",
        toml_cfg.errors.format_detailed_report()
    );
    assert_eq!(conf.keyboard, toml_cfg.keyboard);
    assert_eq!(conf.keyboard.repeat_rate, 40);
    assert_eq!(conf.keyboard.repeat_delay, 300);
    assert_eq!(conf.env, vec![("MANGO_TEST_ENV".into(), "hello".into())]);
    assert_eq!(toml_cfg.env, conf.env);
    assert_eq!(conf.exec, vec!["true exec"]);
    assert_eq!(toml_cfg.exec, conf.exec);
    assert_eq!(conf.exec_once, vec!["true once"]);
    assert_eq!(toml_cfg.exec_once, conf.exec_once);
    assert_eq!(conf.key_bindings.len(), toml_cfg.key_bindings.len());

    let conf_user: Vec<_> = conf
        .key_bindings
        .iter()
        .filter(|b| b.line > 0)
        .map(|b| (&b.mode, b.flags, b.mods, &b.action))
        .collect();
    let toml_user: Vec<_> = toml_cfg
        .key_bindings
        .iter()
        .filter(|b| b.line > 0)
        .map(|b| (&b.mode, b.flags, b.mods, &b.action))
        .collect();
    assert_eq!(conf_user, toml_user);
    assert!(
        conf_cfg_has_binding(&conf, "resize", false),
        "resize binding missing"
    );
    assert!(
        conf_cfg_has_binding(&conf, "common", true),
        "common lock binding missing"
    );
}

fn conf_cfg_has_binding(cfg: &MangoConfig, mode: &str, require_lock: bool) -> bool {
    cfg.key_bindings
        .iter()
        .any(|b| b.mode == mode && (!require_lock || b.flags.lock))
}

#[test]
fn rejects_duplicate_conflicting_and_invalid_bindings_in_conf_and_toml() {
    let dir = tempfile::tempdir().unwrap();

    let conflict_conf = dir.path().join("conflict.conf");
    fs::write(
        &conflict_conf,
        "\
bind=ALT,j,focusstack,next
bindc=ALT,j,focusstack,prev
key_mode=common
bind=ALT,k,quit
key_mode=default
bind=ALT,k,switch_layout
",
    )
    .unwrap();
    let res = MangoConfig::load_for_check(Some(&conflict_conf)).unwrap();
    assert!(res.errors.has_errors());
    let report = res.errors.format_detailed_report();
    assert!(report.contains("key binding conflict"));
    assert!(report.contains("keymode 'default'"));
    assert!(report.contains("keymode 'common'"));

    let dup_toml = dir.path().join("dup.toml");
    fs::write(
        &dup_toml,
        "\
[bind.default]
\"ALT+j\" = \"quit\"
\"ALT+j\" = \"reload_config\"
",
    )
    .unwrap();
    let dup_res = MangoConfig::load_for_check(Some(&dup_toml)).unwrap();
    assert!(dup_res.errors.has_errors());
    assert!(
        dup_res
            .errors
            .format_detailed_report()
            .contains("duplicate key")
    );

    let bad_conf = dir.path().join("bad-binds.conf");
    fs::write(
        &bad_conf,
        "\
bind=BOGUS,q,quit
bind=SUPER,NotARealKeyName_XYZ,quit
bindz=SUPER,q,quit
bind=SUPER,q,nonexistent_action
bind=SUPER,q,spawn,\"unclosed
bind=SUPER,q,setkeymode,
bind=SUPER,code:0,quit
exec=
env=MISSING_COMMA
key_mode=
repeat_rate=9999
repeat_delay=0
",
    )
    .unwrap();
    let bad = MangoConfig::load_for_check(Some(&bad_conf)).unwrap();
    assert!(bad.errors.has_errors());
    let bad_report = bad.errors.format_detailed_report();
    for needle in [
        "unknown modifier",
        "unknown key 'NotARealKeyName_XYZ'",
        "unknown configuration keyword 'bindz'",
        "unknown dispatch in bind: 'nonexistent_action'",
        "invalid spawn quoting",
        "invalid keymode",
        "invalid keycode",
        "empty command for key 'exec'",
        "malformed 'env' entry",
        "empty mode name for key 'key_mode'",
        "repeat_rate",
        "repeat_delay",
    ] {
        assert!(
            bad_report.contains(needle),
            "missing '{needle}' in:\n{bad_report}"
        );
    }

    let bad_toml = dir.path().join("bad-binds.toml");
    fs::write(
        &bad_toml,
        "\
[bind]
\"SUPER+q\" = \"quit\"

[bind.default.bogusflag]
\"SUPER+a\" = \"quit\"
",
    )
    .unwrap();
    let bt = MangoConfig::load_for_check(Some(&bad_toml)).unwrap();
    assert!(bt.errors.has_errors());
    let bt_report = bt.errors.format_detailed_report();
    assert!(bt_report.contains("bind keymode is required"));
    assert!(bt_report.contains("unknown TOML bind flag 'bogusflag'"));
}

#[test]
fn window_rules_and_once_parse_identically_and_record_unsupported_fields() {
    let dir = tempfile::tempdir().unwrap();
    let conf_path = dir.path().join("winrules.conf");
    let toml_path = dir.path().join("winrules.toml");

    fs::write(
            &conf_path,
            "\
var=APP_RE,^org\\.example\\.(Player|Dialog)$
window_rule=app_id:$APP_RE,is_floating:1,width:800,height:600,monitor:DP-1
window_rule=app_id:^foot$,title:scratch,tags:2|4,no_border:1,scroller_proportion:0.75
window_rule_once=title:Welcome,is_floating:0,tags:3,is_named_scratchpad:1,animation_type_open:zoom,global_key_binding:SUPER-w
window_rule=app_id:sp,tags:0,offset_x:20
",
        )
        .unwrap();

    fs::write(
        &toml_path,
        "\
[var]
APP_RE = \"^org\\\\.example\\\\.(Player|Dialog)$\"

[[rule.window_rule]]
app_id = \"$APP_RE\"
is_floating = 1
width = 800
height = 600
monitor = \"DP-1\"

[[rule.window_rule]]
app_id = \"^foot$\"
title = \"scratch\"
tags = \"2|4\"
no_border = 1
scroller_proportion = 0.75

[[rule.window_rule_once]]
title = \"Welcome\"
is_floating = 0
tags = 3
is_named_scratchpad = 1
animation_type_open = \"zoom\"
global_key_binding = \"SUPER-w\"

[[rule.window_rule]]
app_id = \"sp\"
tags = 0
offset_x = 20
",
    )
    .unwrap();

    let conf = MangoConfig::load_for_check(Some(&conf_path)).unwrap();
    let toml_cfg = MangoConfig::load_for_check(Some(&toml_path)).unwrap();
    assert!(
        !conf.errors.has_errors(),
        "{}",
        conf.errors.format_detailed_report()
    );
    assert!(
        !toml_cfg.errors.has_errors(),
        "{}",
        toml_cfg.errors.format_detailed_report()
    );
    assert_eq!(conf.window_rules, toml_cfg.window_rules);
    assert_eq!(conf.window_rules.len(), 4);

    let r0 = &conf.window_rules[0];
    assert!(!r0.once);
    assert!(r0.matches(Some("org.example.Player"), None));
    assert!(!r0.matches(Some("other"), Some("org.example.Player")));

    let r1 = &conf.window_rules[1];
    assert!(r1.matches(Some("foot"), Some("my-scratch-win")));
    assert!(!r1.matches(Some("foot"), Some("normal")));
    assert_eq!(
        r1.resolved_tags(9).unwrap().numbers().collect::<Vec<_>>(),
        vec![2, 4]
    );

    let r2 = &conf.window_rules[2];
    assert!(r2.once);
    assert_eq!(r2.is_floating, Some(false));
    assert!(r2.matches(None, Some("Welcome to Mango")));

    let unapplied_keys: Vec<&str> = conf
        .unapplied_options
        .iter()
        .map(|u| u.key.as_str())
        .collect();
    let toml_unapplied_keys: Vec<&str> = toml_cfg
        .unapplied_options
        .iter()
        .map(|u| u.key.as_str())
        .collect();
    assert_eq!(unapplied_keys, toml_unapplied_keys);
    assert_eq!(conf.window_rules[0].width, Some(800.));
    assert_eq!(conf.window_rules[0].height, Some(600.));
    assert_eq!(conf.window_rules[1].no_border, Some(true));
    assert_eq!(conf.window_rules[3].offset_x, Some(20));
    for applied_key in [
        "window_rule.width",
        "window_rule.height",
        "window_rule.offset_x",
        "window_rule.no_border",
    ] {
        assert!(
            !unapplied_keys.contains(&applied_key),
            "applied field '{applied_key}' should not be in {unapplied_keys:?}"
        );
    }
    for expected_key in [
        "window_rule.animation_type_open",
        "window_rule.global_key_binding",
        "window_rule.is_named_scratchpad",
        "window_rule.monitor",
        "window_rule.scroller_proportion",
        "window_rule.tags(0)",
    ] {
        assert!(
            unapplied_keys.contains(&expected_key),
            "missing unsupported field '{expected_key}' in {unapplied_keys:?}"
        );
    }
}

#[test]
fn window_rules_reject_invalid_regex_tags_values_and_unknown_options() {
    let dir = tempfile::tempdir().unwrap();
    let bad_conf = dir.path().join("bad-rules.conf");
    fs::write(
        &bad_conf,
        "\
window_rule=app_id:[unclosed,is_floating:1
window_rule=title:(bad,tags:2
window_rule=app_id:mpv,is_floating:2
window_rule=app_id:mpv,tags:32
window_rule=app_id:mpv,width:-5
window_rule=app_id:mpv,focused_opacity:1.5
window_rule=app_id:mpv,global_key_binding:SUPER
window_rule=app_id:mpv,bogus_field:1
",
    )
    .unwrap();

    let res = MangoConfig::load_for_check(Some(&bad_conf)).unwrap();
    assert!(res.errors.has_errors());
    let report = res.errors.format_detailed_report();
    for needle in [
        "window_rule.app_id",
        "window_rule.title",
        "window_rule.is_floating",
        "window_rule.tags",
        "window_rule.width",
        "window_rule.focused_opacity",
        "window_rule.global_key_binding",
        "unknown window rule option 'bogus_field'",
    ] {
        assert!(report.contains(needle), "missing '{needle}' in:\n{report}");
    }

    let bad_toml = dir.path().join("bad-rules.toml");
    fs::write(
        &bad_toml,
        "\
[[rule.window_rule_once]]
title = \"[invalid\"
unknown_toml_rule_key = 1
",
    )
    .unwrap();
    let tres = MangoConfig::load_for_check(Some(&bad_toml)).unwrap();
    assert!(tres.errors.has_errors());
    let treport = tres.errors.format_detailed_report();
    assert!(treport.contains("window_rule.title"));
    assert!(treport.contains("unknown window rule option 'unknown_toml_rule_key'"));
    assert!(treport.contains("window_rule_once"));
}

#[test]
fn wheel_bindings_match_shipped_modes_modifiers_and_actions() {
    use crate::config::binding::{AxisBinding, BindModifiers};
    let mods = BindModifiers::parse("SUPER").unwrap();
    for name in ["config.conf", "config.toml"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join(name);
        let cfg = crate::config::MangoConfig::load(Some(&path)).unwrap();
        for (dir, verb) in [
            ("up", "viewtoleft_have_client"),
            ("down", "viewtoright_have_client"),
        ] {
            let b = cfg
                .axis_bindings
                .iter()
                .find(|b| b.matches("default", mods, dir))
                .unwrap();
            assert!(!b.matches("other", mods, dir));
            assert!(!b.matches("default", BindModifiers::default(), dir));
            assert_eq!(
                b.action,
                crate::dispatch::DispatchAction::parse_bind_parts(verb, None).unwrap()
            );
        }
    }
    assert!(
        AxisBinding::parse("common", "SUPER,ALLDIR,quit")
            .unwrap()
            .matches("other", mods, "left")
    );
    assert!(AxisBinding::parse("default", "SUPER,diagonal,quit").is_err());
}

#[test]
fn mouse_bindings_match_in_both_formats_and_reject_invalid_codes() {
    use crate::config::binding::{BindModifiers, MouseAction, MouseBinding};
    let conf = MangoConfig::load(Some(&shipped_asset("config.conf"))).unwrap();
    let toml = MangoConfig::load(Some(&shipped_asset("config.toml"))).unwrap();
    assert_eq!(conf.mouse_bindings, toml.mouse_bindings);
    let mods = BindModifiers::parse("super").unwrap();
    for (button, action) in [(0x110, MouseAction::Move), (0x111, MouseAction::Resize)] {
        let b = conf
            .mouse_bindings
            .iter()
            .find(|b| b.matches("default", mods, button))
            .unwrap();
        assert_eq!(b.action, action);
        assert!(!b.matches("other", mods, button));
        assert!(!b.matches("default", BindModifiers::default(), button));
    }
    let b = MouseBinding::parse("common", "SUPER,code:275,quit").unwrap();
    assert!(b.matches("other", mods, 0x113));
    for key in [
        "code:-1",
        "code:4294967295",
        "code:275oops",
        "button_unknown",
    ] {
        assert!(MouseBinding::parse("common", &format!("SUPER,{key},quit")).is_err());
    }
}

#[test]
fn device_bindings_and_shadows_match_across_formats() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("input.conf");
    let b = dir.path().join("input.toml");
    fs::write(&a,"shadows=1\nshadows_position_x=-4\nswipe_min_threshold=17\ngesturebind=SUPER+SHIFT,left,3,focusdir,left\nswitchbind=fold,toggle_render_border\n").unwrap();
    fs::write(
        &b,
        r#"[global]
shadows=1
shadows_position_x=-4
swipe_min_threshold=17
[gesturebind.default]
"SUPER+SHIFT+left+3"="focusdir,left"
[switchbind.default]
"fold"="toggle_render_border"
"#,
    )
    .unwrap();
    let conf = MangoConfig::load_for_check(Some(&a)).unwrap();
    let toml = MangoConfig::load_for_check(Some(&b)).unwrap();
    for cfg in [&conf, &toml] {
        assert!(
            !cfg.errors.has_errors(),
            "{}",
            cfg.errors.format_detailed_report()
        );
        assert_eq!(cfg.device_bindings.len(), 2);
        assert!(cfg.layout.shadows);
        assert_eq!(cfg.layout.shadows_position_x, -4);
        assert_eq!(cfg.layout.swipe_min_threshold, 17.);
        assert!(cfg.unapplied_options.is_empty());
    }
    assert_eq!(conf.device_bindings, toml.device_bindings);
}

#[test]
fn visual_input_and_non_key_bindings_match_in_conf_and_toml() {
    let dir = tempfile::tempdir().unwrap();
    let conf_path = dir.path().join("full.conf");
    let toml_path = dir.path().join("full.toml");

    fs::write(
        &conf_path,
        "\
border_px=6
root_color=0x112233ff
focus_color=0xabcdefcc
focused_opacity=0.95
unfocused_opacity=0.80
shadows=1
shadow_only_floating=0
shadows_size=12
shadows_blur=20
shadows_position_x=3
shadows_position_y=5
dim_enable=1
dim_unfocused_color=0x00000044
no_border_when_single=1
monocle_no_border=1
sloppy_focus=0
axis_bind_apply_timeout=250
swipe_min_threshold=3.5
tap_to_click=0
trackpad_natural_scrolling=1
mouse_accel_profile=flat
mouse_accel_speed=-0.4
button_map=lmr
axis_scroll_factor=1.5
trackpad_scroll_factor=0.75
mousebind=SUPER,btn_left,moveresize,curmove
mousebind=SUPER,btn_right,moveresize,curresize
axisbind=SUPER,UP,viewtoleft_have_client
gesturebind=none,left,3,focusdir,left
switchbind=fold,toggle_render_border
",
    )
    .unwrap();

    fs::write(
        &toml_path,
        "\
[global]
border_px = 6
root_color = \"0x112233ff\"
focus_color = \"0xabcdefcc\"
focused_opacity = 0.95
unfocused_opacity = 0.80
shadows = 1
shadow_only_floating = 0
shadows_size = 12
shadows_blur = 20
shadows_position_x = 3
shadows_position_y = 5
dim_enable = 1
dim_unfocused_color = \"0x00000044\"
no_border_when_single = 1
monocle_no_border = 1
sloppy_focus = 0
axis_bind_apply_timeout = 250
swipe_min_threshold = 3.5
tap_to_click = 0
trackpad_natural_scrolling = 1
mouse_accel_profile = \"flat\"
mouse_accel_speed = -0.4
button_map = \"lmr\"
axis_scroll_factor = 1.5
trackpad_scroll_factor = 0.75

[mousebind.default]
\"SUPER+btn_left\" = \"moveresize,curmove\"
\"SUPER+btn_right\" = \"moveresize,curresize\"

[axisbind.default]
\"SUPER+UP\" = \"viewtoleft_have_client\"

[gesturebind.default]
\"none+left+3\" = \"focusdir,left\"

[switchbind.default]
\"fold\" = \"toggle_render_border\"
",
    )
    .unwrap();

    let conf = MangoConfig::load_for_check(Some(&conf_path)).unwrap();
    let toml_cfg = MangoConfig::load_for_check(Some(&toml_path)).unwrap();
    assert!(
        !conf.errors.has_errors(),
        "{}",
        conf.errors.format_detailed_report()
    );
    assert!(
        !toml_cfg.errors.has_errors(),
        "{}",
        toml_cfg.errors.format_detailed_report()
    );
    assert_eq!(conf.layout, toml_cfg.layout);
    assert_eq!(conf.pointer, toml_cfg.pointer);
    assert!(!conf.layout.sloppy_focus);
    assert_eq!(conf.pointer.timeout_ms, 250);
    assert_eq!(conf.layout.swipe_min_threshold, 3.5);
    assert_eq!(conf.pointer.button_map, 1);
    assert_eq!(conf.pointer.mouse.profile, 1);
    assert!(!conf.pointer.tap);
    assert!(conf.pointer.trackpad.natural);
    assert_eq!(conf.pointer.mouse.speed, -0.4);
    for cfg in [&conf, &toml_cfg] {
        assert_eq!(cfg.mouse_bindings.len(), 2);
        assert_eq!(cfg.axis_bindings.len(), 1);
        assert_eq!(cfg.device_bindings.len(), 2);
    }
}

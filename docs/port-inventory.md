# Mango 0.19.13 (`da23e6c`) → Rust Port Inventory

This inventory tracks every project-owned C source, header, protocol definition, companion binary, asset, build script, and Nix module from the Mango `0.19.13` baseline (`da23e6ce9eb0a3f13ceb0c609824fe19c815d638`) to its pure-Rust replacement in `gemini/rust-parity`.

## Summary Legend

- **Done**: Ported with equivalent behavior and verified by automated tests.
- **In Progress**: Partially implemented (e.g. baseline nested prototype) and scheduled for expansion to full `0.19.13` parity.
- **Pending**: Not yet ported.

---

## 1. Build System, Assets, Protocols & Packaging

| Reference File | Purpose / Behavior | Rust / Target Replacement | Verification / Parity Criteria | Status | Gap / Notes |
|---|---|---|---|---|---|
| `meson.build` | C build, dep checks (`wayland-server >= 1.23.1`, `wlroots-0.20`, `scenefx-0.5`, `libinput >= 1.27.1`, `libdrm`, `xcb*`, `libpcre2-8`, `libcjson`, `pangocairo`, `glesv2`), installs `mango`, `mmsg`, `mangonag`, desktop/portal/systemd assets, man pages | `Cargo.toml`, `Cargo.lock`, `rust/lib.rs`, `nix/default.nix`, `.github/workflows/rust.yml` | Locked Cargo build + Nix build without C Mango / wlroots / SceneFX | In Progress | Add `mango`, `mangonag` bins & updated dependencies |
| `meson_options.txt` | Optional `xwayland` feature flag | Cargo feature `xwayland` (enabled by default) | `--no-default-features` and default `--locked` builds | Pending | Add feature gate matching `meson_options.txt` |
| `protocols/meson.build` | Wayland XML codegen (`wlr-layer-shell`, `wlr-foreign-toplevel-management`, `wlr-output-power-management`, `xdg-shell`, `ext-*`, `wp-*`, `zwp-*`) | `wayland-protocols`, `wayland-protocols-wlr`, `wayland-protocols-misc`, `wayland-protocols-plasma` | Protocol globals test (`wayland-info`) | In Progress | Baseline exposes core 5 globals; wire remaining globals |
| `protocols/*.xml` | Local XML definitions for wlr layer-shell, foreign-toplevel, output-power-management | Kept intact + bound via `wayland-protocols-wlr` | `wayland-info` interface checks | Done (XML kept) | Server handlers pending |
| `assets/config.conf`, `assets/config.toml` | Shipped default configurations (conf & TOML formats) | Kept in `assets/`, validated by config parser tests & `mango -p` | Parse + default-equivalence tests on both files | Pending | Port `.conf` and `.toml` parsers |
| `assets/mango.desktop`, `assets/mango-portals.conf`, `assets/mango-session.target`, `assets/mango.svg`, `assets/crypto_sponserme_qrcode.png` | Session, XDG portal, systemd user target, icons | Kept in `assets/`, installed by `nix/default.nix` | `nix build` output check & session startup | Pending | Update `nix/` package install phase |
| `flake.nix`, `nix/{default,generate-options,hm-modules,lib,nixos-modules}.nix`, `rust/shell.nix` | Flake outputs (`packages`, `hmModules.mango`, `nixosModules.mango`, `devShells`), config validation (`mango -c "$out" -p`) | Pure-Rust `rustPlatform.buildRustPackage` in `nix/default.nix` + updated `flake.nix` & `rust/shell.nix` | `nix build`, option eval check, NixOS session check | In Progress | `rust/shell.nix` updated; `nix/default.nix` pending |
| `mmsg/mmsg.1.in`, `mangonag/mangonag.1.in` | Troff man pages installed as `mmsg.1` & `mangonag.1` | Kept (and updated if needed) & installed by `nix/default.nix` | `nix build` man page check | Pending | Install in `postInstall` |
| `mangowm.scm`, `format.sh` | Upstream Guix recipe & C formatter helper | `rustfmt` / `cargo fmt --all -- --check` + `nix fmt` | CI formatting check | Done (Rust fmt) | Fix baseline `mmsg.rs` formatting |

---

## 2. Entry Point, Common Utilities & Scene Helpers

| Reference Files (`src/` + `include/mango/`) | Behavior | Rust Replacement | Verification | Status | Gap / Notes |
|---|---|---|---|---|---|
| `src/main.c` (`include/mango/main.h`) | CLI (`-s`, `-c`, `-r`, `-d`, `-v`, `-p`, `-h`), `RLIMIT_NOFILE` raise, env/dbus activation, `setup()`, `run()`, `-p` config check exit status, `cleanup()` | `rust/cli.rs`, `rust/main.rs`, `rust/bin/mango.rs`, `rust/server.rs` | CLI flag unit tests + `-p` validation tests + smoke tests | In Progress | Baseline supports `--version`/`--help`/`-- CMD` nested only |
| `src/common/server.c`, `include/mango/common/server.h` | Global `MangoServer` singleton state, listener init, scene tree layers (`LyrBg..LyrSpecialOverlay`), startup `exec`/`exec_once` | `rust/server.rs` | Integration startup/teardown tests | Pending | Port full `MangoServer` state |
| `src/common/util.c`, `include/mango/common/util.h`, `types.h`, `macros.h`, `input-event-codes.h` | Alloc helpers, geometry intersect/clamp, rect/color helpers, bitmask macros, FD helpers (`set_cloexec`, `setsid_exec`), keycode constants | `rust/common/util.rs`, `rust/common/types.rs` | Unit tests for geometry, bitmasks, spawning | In Progress | Tag masks ported in `rust/tags.rs`; expand rest |
| `src/common/log.c`, `include/mango/common/log.h` | Timestamped logging (`-d` debug vs info/error), `mango_error` routing | `rust/common/log.rs` | Log formatting & `-d` verbosity tests | Pending | Port formatted logging |
| `src/common/scene_node.c`, `include/mango/common/scene_node.h` | Tagged `MangoSceneNode` userdata on scene tree nodes for hit-testing (`Client`, `LayerSurface`, `DragCard`, `GroupBar`, `TabBar`, `JumpLabel`, `WsovCard`, `WsovBg`, ignore-hit flag) | `rust/render/scene_node.rs` | Hit-test ordering & ignore-hit unit tests | Pending | Replace wlroots node addons with typed Rust scene nodes |

---

## 3. Configuration, Error Store, Hot Reload & Companion Tools (`mmsg`, `mangonag`)

| Reference Files | Behavior | Rust Replacement | Verification | Status | Gap / Notes |
|---|---|---|---|---|---|
| `src/config/option_defs.c`, `preset.c`, `include/mango/config/{parse,preset}.h` | 150+ config options, `set_value_default()`, `override_config()` clamping, layout codes/presets, named color/border/opacity defaults | `rust/config/defs.rs`, `rust/config/preset.rs` | Default value & bounds clamping parity tests | Pending | Exact numerical/default fidelity required |
| `src/config/value_parse.c` | Color parsing (`0xRRGGBBAA`, `#RRGGBBAA`, `rgba()`), monitor transform/mode/hdr/vrr strings, rules (`windowrule`, `layerrule`, `tagrule`, `monitorrule`, `devicerule`), curve arrays, ints/floats/bools | `rust/config/value_parse.rs` | Differential value parsing tests | Pending | Cover all rule attributes & regex (`fancy-regex`) |
| `src/config/variable_expand.c` | `$VAR` / `${VAR}` recursive expansion with cycle detection & `[var]` scoping | `rust/config/variable_expand.rs` | Expansion, nested vars, cycle/missing var error tests | Pending | Port exact expansion semantics |
| `src/config/binding_parse.c` | Keybindings (`bind`, `bindl`, `bindr`, `bindp`, `binds`, `keybind` + flags `n/l/e/i/s/p/r`), mousebinds, axisbinds, gesturebinds, switchbinds, `key_mode`, `keysym`/`keycode` via `xkbcommon` | `rust/config/binding_parse.rs` | XKB key/modifier/flag/dispatch parsing parity tests | Pending | Support both legacy `bind*` & new `*bind` syntax |
| `src/config/load.c`, `toml_parse.c`, `cleanup.c` | `.conf` line parser (`source`, `source_optional`, `env=`, `$var=`, section-less directives), `.toml` parser (`[global]`, `[var]`, `[env]`, `[[rule.*]]`, `[bind.*]`, unquoted `0xhex`, arrays), XDG config path resolution, `-c` override | `rust/config/load.rs`, `rust/config/toml_parse.rs` | Parse `assets/config.conf` & `assets/config.toml` + edge-case fixtures | Pending | Match TOML & `.conf` semantics |
| `src/config/conflict_check.c` | Detect duplicate bindings (same mode/mods/key/type) & invalid options, emit structured config errors | `rust/config/conflict_check.rs` | Conflict detection & error message tests | Pending | Port conflict diagnostics |
| `src/config/error_store.c`, `error_nag.c`, `include/mango/config/error_{store,nag}.h` | Thread-safe config error accumulation, log formatting, spawning/killing `mangonag` with `-d` / detailed message | `rust/config/error_store.rs`, `rust/config/error_nag.rs` | Error store + `mangonag` launch/format tests | Pending | Wire into startup, reload, `-p` check |
| `src/config/watcher.c`, `reapply.c`, `include/mango/config/{watcher,reapply}.h` | Symlink-resolving (depth 40) `inotify` parent-dir watcher with 150ms debounce + diff-based live reload | `rust/config/watcher.rs`, `rust/config/reapply.rs` | Symlink edit reload test with `tempfile` | Pending | Crucial for Home Manager symlinked configs |
| `mmsg/mmsg.c` | CLI IPC client (`MANGO_INSTANCE_SIGNATURE`, `get`/`watch`/`dispatch`/`-s`/`-c`/etc., 4096-byte buffer, `MSG_NOSIGNAL`, exit status) | `rust/mmsg.rs` | Unit + integration tests vs live socket & `mmsg.c` parity | In Progress | Port full usage text, stderr prefixes, exit codes |
| `mangonag/mangonag.c` | Layer-shell notification bar with Pango+Cairo text, ANSI/bracket color tags, buttons (`-b`/`-B`/`-s`/`-l`), `--detailed-message`, fonts, timeout, Esc dismiss | `rust/mangonag.rs`, `rust/nag/mod.rs` | Unit tests for CLI/ANSI parsing + Wayland client smoke test | Pending | Port complete Wayland layer-shell client |

---

## 4. IPC & Dispatchers

| Reference Files | Behavior | Rust Replacement | Verification | Status | Gap / Notes |
|---|---|---|---|---|---|
| `src/ipc/ipc.c`, `include/mango/ipc/ipc.h` | `mango-<pid>.sock` server: `get` (clients, focused, outputs, taginfo, layout, options, keybinds, keymode, overview, version, etc.), `watch` event stream (tag/layout/focused/title/floating/fullscreen/monitor/device), `dispatch` + `client,<id>` targeting | `rust/ipc/mod.rs` | Real `mmsg` client tests + JSON schema parity checks | Pending | Implement full JSON protocol & watch broadcast |
| `src/dispatch/bind.c`, `include/mango/dispatch/bind.h` | 80+ dispatchers (views, tags, tag0 special, cross-monitor, focus, exchange, move/resize, smart move/resize, center, zoom, scratchpad, named scratchpad, float/fullscreen/fakefullscreen/max/min/global/overlay, groups, layouts, scroller stack/proportion, dwindle split, gaps, mfact/nmaster, overview/jump/overcircle, VT, virtual outputs, spawn/spawn_shell/spawn_on_empty, setoption, set_key_mode, switch_keyboard_layout, monitor power/enable/disable, quit, reload_config) | `rust/dispatch/mod.rs` | Exhaustive dispatcher unit & compositor integration tests | Pending | Port every action & alias in `bind.c` |

---

## 5. Window Management & Layout Engine

| Reference Files | Behavior | Rust Replacement | Verification | Status | Gap / Notes |
|---|---|---|---|---|---|
| `src/layout/arrange.c`, `include/mango/layout/{arrange,layout}.h` | `set_size_per`, per-tag layout dispatch, borders/gaps toggle, master/stack weights persistence, arranged callbacks | `rust/layout/arrange.rs` | Differential layout geometry suite vs C reference | In Progress | Only `tile` and `monocle` prototypes exist in `rust/layout.rs` |
| `src/layout/horizontal.c`, `include/mango/layout/horizontal.h` | Horizontal layouts: `tile`, `monocle`, `grid`, `deck`, `center_tile`, `right_tile`, `fair`, `overcircle` | `rust/layout/horizontal.rs` | Geometry tests across 1..N windows, tiny outputs, master=0 | In Progress | Expand `tile`/`monocle` & add 5+ missing layouts |
| `src/layout/vertical.c`, `include/mango/layout/vertical.h` | Vertical layouts: `vertical_tile`, `vertical_grid`, `vertical_deck`, `vertical_fair` | `rust/layout/vertical.rs` | Portrait & rotated output geometry tests | Pending | Port all 4 vertical layouts |
| `src/layout/scroll.c`, `include/mango/layout/scroll.h` | `scroller` & `vertical_scroller`, `TagScrollerState`, stack stacking/splitting, viewport offset clamping, proportions/presets | `rust/layout/scroller.rs` | Scroller pan/stack/proportion/preset geometry tests | Pending | Port complete stack tree & viewport scroll |
| `src/layout/dwindle.c`, `include/mango/layout/dwindle.h` | `dwindle` BSP tree, proportional rollback on close, smart/manual split directions, locked border resize | `rust/layout/dwindle.rs` | Insert/remove rollback/split/resize tree tests | Pending | Port full `DwindleNode` tree |
| `src/layout/tag_ratio.c`, `include/mango/layout/tag_ratio.h` | `TagRatioState` save/restore ratios on layout/tag switches | `rust/layout/tag_ratio.rs` | Ratio preservation tests | Pending | Port ratio snapshots |
| `src/layout/overview.c`, `include/mango/layout/overview.h` | `try_place` 2D bin packing, row centering, scaling overview cards & `begin_jump_mode` | `rust/layout/overview.rs` | Packing & row-centering determinism tests | Pending | Port overview packer |
| `src/manage/client.c`, `include/mango/manage/client.h` | `Client` lifecycle, XDG/XWayland surfaces, focus/stayfocused/urgent, floating/fullscreen/max/min/scratchpad/named_scratchpad/global/overlay, terminal swallowing, window rules (fixed/runtime/initial), clipping, snap, fractional/XWayland scaling | `rust/manage/client.rs` | State transition, rule precedence, swallow, snap, scratchpad tests | In Progress | Replace minimal `DesktopWindow` in `rust/desktop.rs` |
| `src/manage/tab.c`, `include/mango/manage/tab.h` | `TagTabState` auto-tabbing (`monocle_tab_mode`, `deck_tab_mode`), manual window groups (`group_join`/`group_leave`/`group_focus`), tab & group bar updates & hover/close | `rust/manage/tab.rs` | Group join/leave/close/cycle & auto-tab tests | Pending | Port both grouping and tabbing |
| `src/manage/drag_drop.c`, `include/mango/manage/drag_drop.h` | Interactive move/resize grab, drop zones, floating-to-tile placement, drag card handoff into/out of workspace overview | `rust/manage/drag_drop.rs` | Drop target computation & tile reorder tests | Pending | Port full DnD state machine |
| `src/manage/monitor.c`, `include/mango/manage/monitor.h` | `Monitor` lifecycle, `Pertag`, rules matching, mode/scale/transform, HDR/ICC, VRR, output management/power, skip-frame timer, virtual outputs | `rust/manage/monitor.rs` | Monitor rule matching, pertag, tag status, VRR policy tests | In Progress | Replace single-output assumption |
| `src/manage/layer.c`, `include/mango/manage/layer.h` | `wlr_layer_shell_v1` arrangement & exclusive zones, layer rules (`blur`, `shadow`, `animation`, `ignore_focus`), XDG popup unconstrain & reposition | `rust/manage/layer.rs` | Exclusive zone & popup unconstrain tests | Pending | Not yet present |
| `src/manage/misc.c`, `include/mango/manage/misc.h` | Layered hit-testing (`node_at_point`), idle inhibit, xdg/kde decorations, session lock, image copy capture shields, DRM lease, primary selection filter | `rust/manage/misc.rs` | Hit-test ordering, session lock & selection filter tests | Pending | Port all security & misc policies |
| `src/manage/xwayland_primary.c`, `include/mango/manage/xwayland_primary.h` | Standalone XWayland lifecycle & X11 RandR primary monitor sync | `rust/manage/xwayland.rs` | Rule priority & X11 geometry conversion tests + live XWayland check | Pending | Wire Smithay XWayland + X11 RandR |

---

## 6. Input Stack & Wayland Extensions

| Reference Files | Behavior | Rust Replacement | Verification | Status | Gap / Notes |
|---|---|---|---|---|---|
| `src/input/device.c`, `include/mango/input/device.h` | Device tracking, seat capabilities update (`touch_enable` + mouse emul), device rules matching | `rust/input/device.rs` | Device rule matching & capability mask tests | In Progress | Expand `rust/input.rs` |
| `src/input/keyboard.c`, `include/mango/input/keyboard.h` | `wlr_keyboard_group`, per-device custom XKB keymap rules, key repeat, hard modifiers, bound-key surface suppression, key modes, shortcuts inhibitor, virtual keyboard | `rust/input/keyboard.rs` | Keybinding match/suppress/release/keymode tests | In Progress | Expand keymap + group + inhibitor |
| `src/input/pointer.c`, `include/mango/input/pointer.h` | Libinput config (accel/tap/dwt/natural/middle-emul/left-handed), hotareas, pointer constraints & confine rule, resize cursor/grab, group/tab bar clicks, sloppy focus, cursor shape/hide, virtual pointer | `rust/input/pointer.rs` | Hotarea, constraint, resize edge & focus tests | In Progress | Port libinput/constraints/grabs |
| `src/input/seat.c`, `include/mango/input/seat.h` | Overview input barriers around seat/tablet/gestures/relative-pointer/IM grabs | `rust/input/seat.rs` | Input-blocking barrier unit tests | Pending | Gate all input pathways during overview |
| `src/input/touch.c`, `switch.c`, `tablet.c`, `trackpad.c` + headers | Touch + mouse emulation; lid/tablet/keypad switch bindings; Tablet v2 tool & pad pairing; live touchpad swipe/pinch/hold gestures & 2-finger axis bindings | `rust/input/{touch,switch,tablet,trackpad}.rs` | Swipe/pinch/hold threshold & state machine tests | Pending | Port all 4 specialized input modules |
| `src/ext-protocol/{ext-workspace,foreign-toplevel,hdr,tearing,text-input,xdg-activation,xdg-output}.c` + headers | `ext-workspace-v1`, `wlr-foreign-toplevel-management-v1` + `ext-foreign-toplevel-list-v1`, HDR primaries/luminance, `wp-tearing-control-v1`, `zwp-text-input-v3` + `zwp-input-method-v2` popup relay, `xdg-activation-v1` (token trust + bypass + urgency), physical/logical `zxdg-output-manager-v1` for XWayland | `rust/protocols/*.rs` | Global exposure checks + protocol state tests (activation/tearing/xdg-output) | In Progress | Custom protocol handlers needed cleanly on Smithay |

---

## 7. Rendering, Visual Effects, Animations & Overviews

| Reference Files | Behavior | Rust Replacement | Verification | Status | Gap / Notes |
|---|---|---|---|---|---|
| `src/animation/{common,client,layer,tag}.c` + headers | 31+ cubic-bezier & named easing curves, client/layer/tag tick & fadeout snapshot animations, focus opacity fade | `rust/animation/{common,client,layer,tag}.rs` | Easing math parity & animation lifecycle tests | Pending | Port exact bezier solver & curve formulas |
| `src/draw/{dim-node,text-node,title_message_bar}.c` + headers | Dim overlay node, Pango+Cairo `MangoBarDecoration` (`group_bar`, `tab_bar`, `title_message_bar`, close button hover/hit), `MangoJumpLabel` | `rust/draw/{dim,text,title_message_bar}.rs` | Text/color/close hit-test & buffer render tests | Pending | Backed by safe `pangocairo` |
| `src/overview/overview.c`, `src/switcher/switcher.c` + headers | Standard overview card surface scaling & click-to-focus; Alt-Tab live tile switcher bar | `rust/overview/mod.rs`, `rust/overview/switcher.rs` | Overview tile scaling & switcher ordering tests | Pending | Port both interactive modes |
| `src/workspace_overview/*.c` (all 12 files) + `include/mango/workspace_overview/*.h` | Interactive multi-workspace grid & scroll overview: camera zoom/pan, live surface projection, offscreen thumbnail cache, layer previews, cross-tag/monitor drag-and-drop, keyboard/pointer/wheel navigation, background blur & effects | `rust/overview/workspace_overview/*.rs` | Cell layout, scroll/camera math, tag eligibility, DnD target tests | Pending | Port all 12 workspace overview modules |
| Custom SceneFX Visual Effects (configured across `client.c`, `layer.c`, `monitor.c`) | Rounded corners, shadows, dual-pass Kawase blur + noise/brightness/contrast/saturation + wallpaper caching, dim overlays, borders & split indicators, capture shield | `rust/render/{shaders,scene}.rs` | Custom GLES2 shader compile + offscreen render + multi-output/layer/popup checks | Pending | Pure-Rust GLES2 elements via Smithay `GlesRenderer` |

---

## 8. Native Backends & Hardware Session

| Area | Behavior | Rust Replacement | Verification | Status | Gap / Notes |
|---|---|---|---|---|---|
| Multi-backend runtime | Nested `winit` (dev/CI), `headless` (automated headless tests & virtual outputs), native `udev` + `DRM/KMS` + `GBM` + `EGL` + `libseat` + `libinput` (VT switch, hotplug, suspend/resume) | `rust/backend/{mod,winit,headless,native}.rs` | Headless/nested smoke tests + NixOS real AMD GPU DRM/KMS desktop session verification | In Progress | Only `winit` exists on `eb7a64b` |

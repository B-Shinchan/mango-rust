# Mango 0.19.13 -> Rust Port Inventory

Upstream C baseline: **`da23e6ce9eb0a3f13ceb0c609824fe19c815d638`** (`Mango 0.19.13`, preserved on branch `main`).
Reconciled branch baseline: `antigravity/full-rust-port` (`673ff42`, merge of `8f84d10` `integration/native-layouts` and `99129b1` `origin/rust-port`).

Rules for status tracking:
- **Verified**: End-to-end or unit/smoke-tested in Rust against observable upstream behavior, with exact Rust module and test/check evidence listed.
- **Partial**: Compiled and exercised in part; remaining upstream behaviors or runtime hardware paths are explicitly listed under Gaps.
- **Dormant / Stub**: Code exists on disk or compiles only as a placeholder stub, or is not yet wired into `rust/lib.rs` / runtime dispatch.
- **Pending**: Not yet ported to Rust.

No upstream C source files are compiled or linked into the Cargo/Nix Rust build (`Cargo.toml`, `nix/default.nix`). System libraries (`wayland`, `libdrm`, `libgbm`, `libinput`, `libseat`, `udev`, `xkbcommon`, `mesa`/`libglvnd`, `cairo`/`pango`/`pixman`, optional `xwayland`) remain OS/runtime dependencies via Smithay (`use_system_lib`) and companion crates.

---

## 1. Entry Point, Common Runtime & Utilities

| Upstream C / Header | Upstream Behavior | Rust Replacement | Verification Evidence | Status & Gaps |
| :--- | :--- | :--- | :--- | :--- |
| `src/main.c` | CLI flags (`-v`, `-d`, `-c <file>`, `-p`, `-s <cmd>`, `-r <fd>`), `RLIMIT_NOFILE` raise, env setup, startup/cleanup | `rust/main.rs` (`mango-rust`), `rust/bin/mango.rs` (`mango`), `rust/cli.rs` | `cargo test --locked` (`cli::tests`), `nix build .#default` | **Partial**: `-d/--debug`, `-v/-V/--version`, `-h/--help`, `--native`/`--nested`, `-- PROGRAM` work; missing `-c <file>`, `-p`, `-s <cmd>`, `-r <fd>`, `RLIMIT_NOFILE` wiring, systemd activation env (`nix/hm-modules.nix` invokes `mango -c "$out" -p`). |
| `src/common/log.c`, `include/mango/common/log.h` | Timestamped stderr logs (`ERROR`/`WARN`/`INFO`/`DEBUG`) gated by `-d` | `rust/common/log.rs` (on disk; `tracing_subscriber` currently in `rust/cli.rs`) | `cargo test` not yet wired (`common` unreferenced in `rust/lib.rs`) | **Dormant**: Needs module exposure in `rust/lib.rs` and unified logger integration. |
| `src/common/util.c`, `include/mango/common/util.h` | `~` expansion, symlink-following path resolution, color parsing (`0x`/hex/`rgb`/`rgba`), bool-int parsing, `RLIMIT_NOFILE`, helper wrappers | `rust/common/util.rs` (on disk, not exposed in `rust/lib.rs`) | Unit tests inside `rust/common/util.rs` not yet compiled into `mango_core` | **Dormant**: Expose via `rust/lib.rs` and wire into CLI + config loader. |
| `src/common/types.h` (via `include/mango/common/types.h`), `include/mango/common/input-event-codes.h`, `include/mango/data/static_keymap.h` | Core geometry (`wlr_box`), color channels, `SceneLayer` (10 layers), `Direction`, tag bitmasks (`31` tags + scratchpad tag `0`), Linux input codes & default keymap | `rust/common/types.rs` (on disk), `rust/tags.rs` (`TAG_COUNT = 9`, `TagSet`) | `rust/tags.rs` (`tags::tests` under `cargo test --locked`) | **Partial**: Active runtime uses `9` tags in `rust/tags.rs`; `31` tags + `TAG0_MASK`, scene layers, `ColorRgba`, `BoxI32` in `rust/common/types.rs` are not yet wired. |
| `src/common/server.c`, `include/mango/common/server.h`, `src/common/scene_node.c`, `include/mango/common/scene_node.h` | Global `Server` state, wlroots/SceneFX scene tree & tag/layer node bookkeeping | `rust/desktop.rs` (`Desktop` over Smithay `Space<Window>`) | Live nested `smoke-test.sh` window map/unmap/tag/focus | **Partial**: Manages single-space tiled windows on nested & native backends; scene-layer trees, SceneFX effects, damage optimizations, and server-wide state fields pending. |

---

## 2. Display Backends, Outputs & Input Stack

| Upstream C / Header | Upstream Behavior | Rust Replacement | Verification Evidence | Status & Gaps |
| :--- | :--- | :--- | :--- | :--- |
| wlroots multi-backend runtime (DRM/KMS, Wayland/X11 nested), `src/manage/monitor.c`, `include/mango/manage/monitor.h` | Auto backend selection, DRM/KMS connector/CRTC/mode picking, GBM/EGL multi-GPU rendering, output hotplug, multi-monitor layout, scaling, transform/rotation, VRR, DPMS | `rust/backend/mod.rs`, `rust/nested.rs`, `rust/backend/native.rs` | `cargo test --locked` (`backend::tests`, `backend::native::tests`), `xvfb-run ... smoke-test.sh` (nested software GL) | **Partial**: Nested `winit` backend verified in CI/Xvfb. Native DRM/KMS/GBM/EGL/`libseat`/`udev` backend compiles cleanly with `6` unit tests, but hardware DRM scanout, hotplug, fractional/per-monitor scaling, rotation, VRR, DPMS, and VT switching are unverified on a live TTY (`seat0`/`tty1` occupied by active `niri` session). |
| `src/input/seat.c`, `src/input/keyboard.c`, `src/input/pointer.c`, `src/input/device.c`, `src/input/trackpad.c`, `src/input/touch.c`, `src/input/tablet.c`, `src/input/switch.c` (+ `include/mango/input/*.h`) | Libinput device hotplug/rules, XKB keymap/repeat/numlock, hardcoded & config keybindings, pointer/warp/border-resize/sloppy focus, trackpad gestures/tap/scroll, touch, tablet, lid switches | `rust/input.rs`, `rust/backend/native.rs` (libinput/seat loop + VtSwitch `Ctrl+Alt+F1..F12`) | Compiles + unit tests (`select_backend`, native key/VT helpers); nested pointer/keyboard stubs present | **Partial**: Only hardcoded `Alt+*` dev shortcuts, basic keyboard/pointer forwarding, and native VT switch combos exist; XKB rules (`xkb_rules_*`), repeat rate/delay runtime config, libinput device tuning, touch, tablet, lid switches, gestures, mouse resize/move, sloppy focus, cursor hide/warp pending. |

---

## 3. Window Management, Layouts, Overview & Switcher

| Upstream C / Header | Upstream Behavior | Rust Replacement | Verification Evidence | Status & Gaps |
| :--- | :--- | :--- | :--- | :--- |
| `src/layout/horizontal.c`, `src/layout/vertical.c`, `include/mango/layout/{layout,horizontal,vertical}.h` | 11 core layouts (`tile`, `grid`, `monocle`, `deck`, `center_tile`, `right_tile`, `vertical_tile`, `vertical_grid`, `vertical_deck`, `fair`, `vertical_fair`) with custom gaps, `smart_gaps`, `mfact`, `nmaster`, saved ratios | `rust/layout.rs`, `rust/layout/grid.rs` | `cargo test --locked` (`layout::tests`), live `smoke-test.sh` verifying all 11 layouts (`mmsg get all-clients` geometry checks) | **Partial**: All 11 layout geometry formulas pass with hardcoded defaults (`outer = 10`, `inner = 5`, `mfact = 0.55`, `nmaster = 1`); config-driven gaps/`smart_gaps`/`mfact`/`nmaster`, `center_master_*`, interactive split/resize ratio persistence (`tag_ratio.c`), and `tag_rule` selection are pending next commit. |
| `src/layout/scroll.c`, `include/mango/layout/scroll.h` | `scroller` & `vertical_scroller` strip/stack layouts, proportion presets, overspread, center focus | — (`LayoutId::Scroller`, `VerticalScroller` declared in `rust/config/preset.rs` only) | None | **Pending**: Layout geometry, stack grouping, and scroll viewport animations not yet ported. |
| `src/layout/dwindle.c`, `include/mango/layout/dwindle.h` | `dwindle` binary-tree BSP layout (`dwindle_vsplit`, `hsplit`, `smart_split`, `preserve_split`, `split_ratio`) | — (`LayoutId::Dwindle` declared in `rust/config/preset.rs` only) | None | **Pending**: BSP tree state and split placement/resizing not yet ported. |
| `src/layout/arrange.c`, `src/layout/tag_ratio.c`, `include/mango/layout/{arrange,tag_ratio}.h` | Unified arrange pass, `tag_gather`, per-tag layout/ratio/master persistence, `set_size_per` / drag resize | `rust/desktop.rs` (`Desktop::relayout`) | Partial (`smoke-test.sh` layout/tag switching) | **Partial**: Relayout tiles visible XDG toplevels on first output only; per-monitor pertag state, `nmaster`/`mfact` adjustment, `tag_gather`, and saved resize proportions pending. |
| `src/manage/{client,monitor,layer,tab,misc,drag_drop,xwayland_primary}.c` (+ `include/mango/manage/*.h`) | XDG/XWayland window rules, float/fullscreen/maximize/minimize, groups/tabs, swallowing, overlays, special/named scratchpads, multi-monitor client migration, layer-shell zones | `rust/desktop.rs`, `rust/protocols.rs` | Partial (`add_window`, `update_window`, `remove_window`, `view`/`retag` tested in `smoke-test.sh`) | **Partial**: Basic XDG toplevel map/unmap/focus/tags only; floating, fullscreen, maximize, scratchpads, window rules, tabs/groups, swallowing, layer-shell workarea reservation, and multi-monitor movement pending. |
| `src/layout/overview.c`, `src/overview/overview.c`, `src/workspace_overview/*.c`, `src/switcher/switcher.c` (+ headers) | Scale overview with jump hints (`begin_jump_mode`), workspace overview grid/drag/camera/cards, application switcher | — | None | **Pending**. |

---

## 4. Wayland Protocols & XWayland

| Upstream C / XML / Header | Upstream Behavior | Rust Replacement | Verification Evidence | Status & Gaps |
| :--- | :--- | :--- | :--- | :--- |
| Core Wayland + XDG Shell (`wl_compositor`, `wl_shm`, `wl_seat`, `wl_output`, `wl_data_device`, `zwp_linux_dmabuf_v1`, `xdg_wm_base`, `xdg_output_manager_v1`) | Surface lifecycle, SHM/DMA-BUF buffers, clipboard/DnD, XDG toplevels/popups, `xdg_output` | `rust/desktop.rs`, `rust/protocols.rs`, `rust/backend/native.rs` (`init_dmabuf`) | `smoke-test.sh` checks globals (`wl_compositor`, `wl_shm`, `wl_seat`, `wl_output`, `xdg_wm_base`) & SHM client configure/ack/commit/release | **Partial**: `xdg-decoration`, `primary-selection`, `data-control`, `idle-inhibit`, `pointer-constraints`, `relative-pointer`, `virtual-pointer`, `screencopy`, `session-lock`, `gamma-control`, `fractional-scale`, `viewporter` still need parity audit and wiring. |
| `protocols/wlr-layer-shell-unstable-v1.xml`, `src/manage/layer.c` | Panels, launchers, notifications (`waybar`, `rofi`, `mangonag`) across 4 layers & exclusive zones | — | None | **Pending** (`smithay` supports `wlr_layer_shell`; not yet wired into `Desktop`). |
| `protocols/wlr-foreign-toplevel-management-unstable-v1.xml`, `src/ext-protocol/foreign-toplevel.c` | Taskbar/dock client list & control | — | None | **Pending**. |
| `protocols/wlr-output-power-management-unstable-v1.xml` | DPMS / output power management | — | None | **Pending**. |
| `src/ext-protocol/{ext-workspace,xdg-activation,text-input,tearing,hdr,xdg-output}.c` (+ headers) | `ext_workspace_v1`, XDG activation + bypass heuristics, IME (`text-input-v3`), tearing control, HDR/color management | Only `xdg-output` via Smithay `OutputManagerState::new_with_xdg_output` | Global init in `Desktop::new` | **Pending** for `ext-workspace`, `xdg-activation`, `text-input-v3`, `tearing`, `hdr`. |
| XWayland paths in `src/main.c`, `src/manage/client.c`, `src/manage/xwayland_primary.c` (`meson` `-DXWAYLAND`) | XWayland server spawn/restart (`xwayland_persistence`), X11 WM hints/unmanaged/fullscreen/scale handling | Cargo feature `xwayland` (`smithay/xwayland`) enabled by default (`--no-default-features` disables) | `cargo check --locked --no-default-features` compiles; `nix/default.nix` wraps PATH with `xwayland` | **Pending**: Runtime XWayland server startup, `DISPLAY` export, X11 client management, and `xwayland_ignore_scale` / `xwayland_persistence` not yet implemented. |

---

## 5. Rendering, Visual Effects & Animations

| Upstream C / Header | Upstream Behavior | Rust Replacement | Verification Evidence | Status & Gaps |
| :--- | :--- | :--- | :--- | :--- |
| `src/animation/{common,client,layer,tag}.c`, `include/mango/animation/*.h` | Bezier easing curves (`animation_curve_*`), open/move/close/tag/focus/opacity transitions | — | None | **Pending**. |
| `src/draw/{dim-node,text-node,title_message_bar}.c`, SceneFX (`blur`, `shadows`, `border_radius`, borders, `opacity`) | SceneFX blur/rounded corners/shadows, borders (`border_px`, `focus_color`, etc.), Pango/Cairo title/group/tab/jump/nag rendering | Smithay `GlesRenderer` / `MultiRenderer` space rendering only (`rust/nested.rs`, `rust/backend/native.rs`) | Plain client surface scanout in nested/native renderer | **Partial**: `cairo-rs`, `pango`, `pangocairo` are in `Cargo.toml`, but custom shaders/effects (borders, blur, shadows, rounded corners, opacity, dimming, bars) are not yet implemented. |

---

## 6. Configuration System & Dispatch

| Upstream C / Header | Upstream Behavior | Rust Replacement | Verification Evidence | Status & Gaps |
| :--- | :--- | :--- | :--- | :--- |
| `src/config/load.c`, `toml_parse.c`, `value_parse.c`, `option_defs.c`, `binding_parse.c`, `reapply.c`, `conflict_check.c`, `watcher.c`, `cleanup.c`, `include/mango/config/*.h` | Config file lookup (`-c`, `~/.config/mango/config.{conf,toml}`, `/etc/mango/config.{conf,toml}`), `-p` check mode, `source`/`source_optional`, TOML `[global]`/`[env]`/`[var]`/`[bind.*]`/`[[rule.*]]`, value clamping, key/mouse/axis/gesture/switch bindings, 6 rule types, conflict checks, auto-reload `inotify` watcher | Dormant files in `rust/config/{preset,error_store,variable_expand}.rs` (not yet in `rust/lib.rs`) | Existing unit tests inside those files not compiled yet | **Dormant**: Wiring `-c`/`-p`, `.conf`/`.toml` loading, variable expansion, `source`, error reporting (`ConfigErrorStore`), `tag_rule`, and live gap/master layout options is the next commit on this branch. Live reload watcher, remaining global options, rules, and user bindings remain pending. |
| `src/config/error_store.c`, `src/config/error_nag.c` | Collecting parse errors with file/line/source/reason and spawning `mangonag` banner on error | `rust/config/error_store.rs` (dormant) | Not yet wired into `rust/lib.rs` or `cli.rs` | **Dormant**: Needs wiring into config loader, `-p` output, and `mangonag` invocation. |
| `src/config/preset.c` | Default 31 tags and 14 layout metadata descriptors | `rust/config/preset.rs` (dormant), active `rust/layout.rs` + `rust/tags.rs` | `rust/layout.rs` has 11 active layouts (`tile`..`vertical_fair`) | **Dormant / Partial**: `rust/config/preset.rs` defines all 14 `LayoutDescriptor` entries cleanly; integrate into active `layout.rs` as layouts reach parity. |
| `src/dispatch/bind.c`, `include/mango/dispatch/bind.h` | Dispatcher actions (`view`, `toggleview`, `tag`, `toggletag`, `setlayout`, `switch_layout`, `focusstack`, `focusdir`, `killclient`, `spawn`, `spawn_shell`, `reload_config`, `incnmaster`, `setmfact`, gaps, scratchpads, etc.) | Partial dispatch in `rust/desktop.rs` + `rust/ipc/commands.rs` (`view`, `toggleview`, `tag`, `toggletag`, `setlayout`, `focusstack`, `killclient`) + hardcoded `Alt` bindings in `rust/input.rs` | `smoke-test.sh` exercises `view`, `toggleview`, `setlayout`, invalid command error | **Partial**: Only 7 IPC dispatch commands work; `spawn`, `reload_config`, focus direction, move/resize, scratchpad, overview, gap adjustment, and configurable bindings are pending. |

---

## 7. IPC & Companion Binaries

| Upstream C / Tool / Doc | Upstream Behavior | Rust Replacement | Verification Evidence | Status & Gaps |
| :--- | :--- | :--- | :--- | :--- |
| `src/ipc/ipc.c`, `include/mango/ipc/ipc.h`, `mmsg/mmsg.c`, `mmsg/mmsg.1.in` | Unix socket IPC (`MANGO_INSTANCE_SIGNATURE`, JSON lines, `get`/`watch`/`dispatch`), `mmsg` CLI & man page | `rust/ipc/{mod.rs,commands.rs}`, `rust/mmsg.rs`, `mmsg/mmsg.1.in` | `cargo test --locked` (`mmsg` 3 tests), `smoke-test.sh` checks `version`, `all-monitors`, `focusing-client`, `client`, `tag`, `watch tags`, `layouts`, `all-clients`, `dispatch` | **Partial**: Core `get`/`watch`/`dispatch` queries work; missing `get cursorpos`, `keymode`, `keyboardlayout`, `last_open_surface`, `all-devices`, `all-layers`, event-driven parity for remaining `watch` streams & IPC window metadata fields (`mmsg` man page kept unchanged). |
| `mangonag/mangonag.c`, `mangonag/mangonag.1.in` | Layer-shell top/bottom notification bar with buttons, colors, border, font, Pango/Cairo rendering | `rust/mangonag.rs` (6-line placeholder), `mangonag/mangonag.1.in` | Compiles via `cargo build --locked`; prints `mangonag: not yet initialized` and exits `1` | **Stub**: Requires `wlr-layer-shell` + Pango/Cairo/Wayland-client implementation. |

---

## 8. Shipped Assets, Build Definitions & NixOS Packaging

| Upstream Path | Upstream Role | Rust Repo Status & Build Path | Verification Evidence | Status & Gaps |
| :--- | :--- | :--- | :--- | :--- |
| `meson.build`, `meson_options.txt`, `protocols/meson.build` | Upstream C Meson build & `wayland-scanner` rules (must NOT run in Rust build) | Replaced by `Cargo.toml`, `Cargo.lock`, `.github/workflows/rust.yml`, `nix/default.nix` (`buildRustPackage`) | `cargo build --locked`, `.github/workflows/rust.yml` | **Verified**: Pure Rust Cargo + Nix build; zero Meson/C compilation in the build graph. |
| `assets/config.conf`, `assets/config.toml` | Default shipped configurations installed to `$out/etc/mango/` | Installed by `nix/default.nix` (`postInstall`) | Nix package layout check (`etc/mango/config.{conf,toml}`) | **Partial**: Installed into `$out/etc/mango/`; runtime loading/validation wired in the next commit. |
| `assets/mango.desktop`, `assets/mango-portals.conf`, `assets/mango-session.target`, `assets/mango.svg`, `assets/crypto_sponserme_qrcode.png` | Wayland session entry, portal config, systemd user target, icon | Installed by `nix/default.nix` (`postInstall`) | Nix package build & desktop file checks | **Partial**: Files packaged in `$out/share` / `$out/lib/systemd/user`; end-to-end display-manager login session awaits native parity & hardware test. |
| `nix/default.nix`, `nix/hm-modules.nix`, `nix/nixos-modules.nix`, `nix/lib.nix`, `nix/generate-options.nix`, `flake.nix`, `rust/shell.nix` | Flake outputs (`packages.default`, `packages.mango`, `packages.*-options-json`, `devShells.default`, HM/NixOS modules) | Preserved; `nix/default.nix` builds Rust workspace (`mango`, `mango-rust`, `mmsg`, `mangonag`), wraps runtime libs/`xwayland` | Pending post-edit run of `nix build .#default .#hm-options-json .#nixos-options-json` and `nix flake check --no-build` | **Partial**: `nix/hm-modules.nix` validates configs with `${cfg.package}/bin/mango -c "$out" -p`, which requires the `-c`/`-p` CLI wiring; systemd activation/portal testing on live NixOS pending. |
| `rust/smoke-test.sh` | Live nested Wayland + `mmsg` smoke harness under `Xvfb` + software GL | `rust/smoke-test.sh` | `.github/workflows/rust.yml` + local `xvfb-run` execution | **Verified**: Covers `wayland-info` globals, 3 Wayland SHM clients, multi-tag view/toggle, and 11 layout geometries via `mmsg`. |

---

## 9. Binary & Build-Path Check Matrix

At commit `673ff42`:
- `mango-rust` (`rust/main.rs`) and `mango` (`rust/bin/mango.rs`): both delegate directly to `mango_core::cli::main_entry()`; real Smithay Wayland compositors with nested Winit (`cargo`/`smoke-test.sh` verified) and native DRM/KMS/libseat/libinput (`cargo test` verified; live scanout hardware-blocked by active `niri` session).
- `mmsg` (`rust/mmsg.rs`): real Unix-socket JSON client tested against `mango-rust` in `rust/smoke-test.sh` and unit-tested (`3` tests).
- `mangonag` (`rust/mangonag.rs`): **stub only** (`exits 1` with `"mangonag: not yet initialized"`).
- `Cargo.toml` / `nix/default.nix`: **zero C compilation** (`meson.build` and `src/` are absent from `antigravity/full-rust-port`, retained only in `main` / `mango-c-ref`).

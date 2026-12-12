# Mango Rust

Mango Rust is an early port of the [Mango Wayland compositor](https://mangowm.github.io/docs/wm/). It can run nested inside an existing Linux graphical session and has a native DRM/KMS backend. The port uses Rust and [Smithay](https://github.com/Smithay/smithay), with system libraries for graphics and keyboard support.

The compositor supports native Wayland application windows, keyboard and pointer input, per-output state isolation, up to 31 numbered tags (nine by default), and all fourteen per-tag layouts (`tile`, `scroller`, `grid`, `monocle`, `deck`, `center_tile`, `right_tile`, `vertical_scroller`, `vertical_tile`, `vertical_grid`, `vertical_deck`, `dwindle`, `fair`, and `vertical_fair`). It also loads `.conf` and `.toml` configuration files (`-c FILE`, `-p` validation, `XDG_CONFIG_HOME`, `HOME`, `/etc/mango`) for layout/gap/`scroller_*`/`dwindle_*`/`tag_rule` settings.

These layouts follow Mango 0.19.13 geometry with custom outer/inner gaps, `smart_gaps`, `monocle_no_gap`, `default_master_*`, `tag_rule`, per-(output, tag) persistent `dwindle` split trees, and per-(output, tag) `scroller` / `vertical_scroller` strip and stack state. Floating, fullscreen, and maximize are available. Config files can define keyboard bindings, key modes, and window rules for app ID, title, floating state, and tag assignment. Mouse buttons, wheel events, swipe gestures and lid switches support key modes. The renderer draws borders, dim overlays and layered shadows. Tab bars, blur and animations remain incomplete. A view and a window can each span multiple tags. A combined view uses the active tag's layout.

## Build and try it

On NixOS, follow the [build, test, and installation guide](docs/installation.md#nixos). Start nested inside your current desktop, then verify native operation from a spare virtual terminal before adding a secondary login session.

For development, the flake supplies the Rust toolchain and dependencies. On other Linux systems you can install Rust 1.90 or newer, a C linker, `pkg-config`, and the development packages for Wayland, EGL, GBM, DRM, udev, libinput, libseat, and xkbcommon.

```sh
nix develop
cargo build --locked
cargo run --locked -- --nested -c assets/config.conf -- foot
```

Replace `foot` with an installed native Wayland application. Omit `-- foot` to start with an empty desktop. The program prints the nested `WAYLAND_DISPLAY` socket name, which you can set for additional clients started from another terminal. For example, if it prints `WAYLAND_DISPLAY=wayland-2`, run `WAYLAND_DISPLAY=wayland-2 foot`.

With the default `xwayland` feature and the `Xwayland` executable installed, Mango also prints the display for X11 applications. Start an installed X11 application with `mango -- xterm`, or set `DISPLAY` to the value Mango prints when launching it from another terminal.

| Shortcut in `assets/config.conf` | Action |
| --- | --- |
| Ctrl + 1–9 | Show a tag |
| Alt + Enter | Launch foot, if installed |
| Super + left drag | Move a window |
| Super + right drag | Resize from the nearest corner |
| Super + wheel up or down | Visit the previous or next occupied tag |
| Alt + Q | Close the focused window |
| Super + M | Quit Mango |

Run `cargo test --locked` to check layout geometry and tag selection. GitHub Actions also runs Clippy and starts a native Wayland client in the nested compositor using Xvfb and Mesa software rendering.

## Dux Shell (Dank Material Shell)

Mango Rust provides Wayland layer shell for desktop panels and both `ext-data-control-v1` and `wlr-data-control-unstable-v1` for clipboard managers connecting as the compositor's user. You can reuse your installed Dux Shell package and preferences across separate niri and Mango sessions.

Use Mango's own config to map your preferred shortcuts. The [NixOS guide](docs/installation.md#dux-shell-in-a-mango-session) explains session startup and how to validate a Mango config. Secure locking, screenshots, and niri-specific desktop controls still need compositor support.

## Control the nested compositor

The Rust build includes `mmsg`. It uses the same socket variable and line protocol as Mango's original command client. For clients launched via `mango-rust -- PROGRAM`, the compositor sets `MANGO_INSTANCE_SIGNATURE`. From another terminal, export the socket path printed at startup before invoking `mmsg`.

```sh
target/debug/mmsg get all-monitors
target/debug/mmsg get all-clients
target/debug/mmsg get all-layers
target/debug/mmsg watch tags MANGO-NESTED-1
target/debug/mmsg dispatch view,2
target/debug/mmsg dispatch setlayout,monocle
```

The server implements version, pointer (`cursorpos`), keymode, keyboard layout (`keyboardlayout`), last opened surface (`last_open_surface`), monitor, tag, layout, layer-surface, and window queries and their supported watches. Dispatch supports `view`, `toggleview`, `comboview`, `viewtoleft*`, `viewtoright*`, `view_insert`, `tag`, `toggletag`, `tagsilent`, `tagtoleft`, `tagtoright`, `viewcrossmon`, `tagcrossmon`, `setlayout`, `switch_layout`, `zoom`, `exchange_client`, `exchange_stack_client`, `move_client`, `centerwin`, `focusid`, `focuslast`, `focusstack`, `focusdir`, `focusmon`, `tagmon`, `movewin`, `resizewin`, `togglefloating`, `toggle_all_floating`, `minimized`, `restore_minimized`, `toggle_scratchpad`, `incnmaster`, `setmfact`, `set_proportion`, `switch_proportion_preset`, `scroller_stack`, `dwindle_toggle_split_direction`, `dwindle_split_horizontal`, `dwindle_split_vertical`, `dwindle_toggle_current_split`, `killclient`, `smartkillclient`, `togglefullscreen`, `togglemaximizescreen`, runtime gap adjustments (`incgaps`, `incigaps`, `incogaps`, `incihgaps`, `incivgaps`, `incohgaps`, `incovgaps`, `togglegaps`, `reset_gaps`), `reload_config`, `load_config_file`, `setoption`, `spawn`, `spawn_shell`, `spawn_on_empty`, `quit`, and optional `client,<id>` targeting.

The native backend reports libinput devices through `mmsg get all-devices`. A nested session can return an empty list.

The compositor advertises `zwlr_layer_shell_v1` for native Wayland panels and launchers. A mapped panel with an exclusive zone reserves space on its output. `mmsg get all-layers` lists mapped surfaces by output, layer, and namespace.

Run `mangonag --message 'Mango is running' --type info --timeout 2500` inside a Mango session to display a notification.

## Port status

Native DRM/KMS scanout, physical input, hotplug, and virtual terminal switching require on-machine verification. Secure session locking and compositor screenshot and screencast protocols are still pending. See the [port inventory](docs/port-inventory.md) for feature status and verification.

The `main` branch contains the Rust implementation, its configuration and documentation, and the build and test tooling. Read the original Mango 0.19.13 implementation at [`da23e6c`](https://github.com/B-Shinchan/mangowm-rust/tree/da23e6ce9eb0a3f13ceb0c609824fe19c815d638) when comparing behavior. The project carries Mango's GPL-3.0-or-later license. The nested server draws on Smithay's Smallvil example, whose [MIT notice](rust/LICENSE-SMALLVIL) is included.

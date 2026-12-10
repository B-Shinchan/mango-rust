# Mango Rust

Mango Rust is an early port of the [Mango Wayland compositor](https://mangowm.github.io/docs/wm/). It runs as a window inside an existing Linux graphical session. The port uses Rust and [Smithay](https://github.com/Smithay/smithay), with system libraries for graphics and keyboard support.

The nested compositor supports native Wayland application windows, keyboard and pointer input, nine tags, and eleven per-tag layouts. Use `tile`, `right_tile`, or `vertical_tile` to split the master and stack areas. Use `center_tile` to keep the master centered and alternate stack windows on either side. Use `deck` or `vertical_deck` to overlap windows in the stack area, or `monocle` to overlap all windows. The `grid` and `vertical_grid` layouts center incomplete rows or columns. The `fair` and `vertical_fair` layouts distribute extra windows across the final columns or rows.

These layouts use Mango 0.19.13's default geometry. Tab bars, per-tag sizing options, and saved window ratios are pending. A view and a window can each span multiple tags. A combined view uses the layout of its lowest-numbered tag.

## Build and try it

Install Rust 1.90 or newer, a C linker, `pkg-config`, and the development packages for Wayland, EGL, and xkbcommon. On NixOS, use the included development shell.

```sh
nix-shell rust/shell.nix
cargo build --locked
cargo run --locked -- -- foot
```

Replace `foot` with an installed native Wayland application. Omit `-- foot` to start with an empty desktop. The program prints the nested `WAYLAND_DISPLAY` socket name, which you can set for additional clients started from another terminal. For example, if it prints `WAYLAND_DISPLAY=wayland-2`, run `WAYLAND_DISPLAY=wayland-2 foot`.

| Shortcut | Action |
| --- | --- |
| Alt + 1–9 | Show a tag |
| Alt + Shift + 1–9 | Move the focused window to a tag and follow it |
| Alt + Ctrl + 1–9 | Add or remove a tag from the current view |
| Alt + Ctrl + Shift + 1–9 | Add or remove a tag from the focused window |
| Alt + J | Focus the next window |
| Alt + T | Use the master-stack layout |
| Alt + M | Use the monocle layout |
| Alt + Shift + Q | Close the focused window |

Run `cargo test --locked` to check layout geometry and tag selection. GitHub Actions also runs Clippy and starts a native Wayland client in the nested compositor using Xvfb and Mesa software rendering.

## Control the nested compositor

The Rust build includes `mmsg`. It uses the same socket variable and line protocol as Mango's original command client. For clients launched via `mango-rust -- PROGRAM`, the compositor sets `MANGO_INSTANCE_SIGNATURE`. From another terminal, export the socket path printed at startup before invoking `mmsg`.

```sh
target/debug/mmsg get all-monitors
target/debug/mmsg get all-clients
target/debug/mmsg watch tags MANGO-NESTED-1
target/debug/mmsg dispatch view,2
target/debug/mmsg dispatch setlayout,monocle
```

The nested server implements version, pointer, monitor, tag, and window queries and their supported watches. Dispatch supports `view`, `toggleview`, `tag`, `toggletag`, `setlayout`, `focusstack`, and `killclient`. Window queries report the nested compositor's client fields, and the full upstream IPC schema and dispatcher still need to be ported.

## Port status

The next desktop-session work includes DRM/KMS and libinput, multiple outputs, XWayland, and layer shell for panels. Mango configuration and reload, the remaining IPC commands, `mangonag`, scratchpads, additional layouts, and visual effects still need to be ported. Hardware and desktop-login testing are required before this can serve as a NixOS session.

The C implementation is available on [Mango's original branch](https://github.com/B-Shinchan/mango-rust/tree/main). The project carries Mango's GPL-3.0-or-later license. The nested server draws on Smithay's Smallvil example, whose [MIT notice](rust/LICENSE-SMALLVIL) is included.

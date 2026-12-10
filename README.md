# Mango Rust

Mango Rust is an early port of the [Mango Wayland compositor](https://mangowm.github.io/docs/wm/). It runs as a window inside an existing Linux graphical session. The port uses Rust and [Smithay](https://github.com/Smithay/smithay), with system libraries for graphics and keyboard support.

The nested compositor supports native Wayland application windows, keyboard and pointer input, nine tags, and per-tag master-stack and monocle layouts. Each window belongs to one tag. Choose a tag independently of your host compositor's workspace.

## Build and try it

Install Rust 1.90 or newer, a C linker, `pkg-config`, and the development packages for Wayland, EGL, and xkbcommon. On NixOS, use the included development shell.

```sh
nix-shell rust/shell.nix
cargo build
cargo run -- -- foot
```

Replace `foot` with an installed native Wayland application. Omit `-- foot` to start with an empty desktop. The program prints the nested `WAYLAND_DISPLAY` socket name, which you can set for additional clients started from another terminal. For example, if it prints `WAYLAND_DISPLAY=wayland-2`, run `WAYLAND_DISPLAY=wayland-2 foot`.

| Shortcut | Action |
| --- | --- |
| Alt + 1–9 | Show a tag |
| Alt + Shift + 1–9 | Move the focused window to a tag |
| Alt + J | Focus the next window |
| Alt + T | Use the master-stack layout |
| Alt + M | Use the monocle layout |
| Alt + Shift + Q | Close the focused window |

Run `cargo test` to check layout geometry and `cargo clippy --all-targets -- -D warnings` to lint the port.

## Port status

The next desktop-session work includes DRM/KMS and libinput, multiple outputs, XWayland, and layer shell for panels. Mango configuration, IPC and its companion tools, multi-tag views, the remaining layouts, and visual effects still need to be ported. Hardware and desktop-login testing are required before this can serve as a NixOS session.

The C implementation is available on [Mango's original branch](https://github.com/B-Shinchan/mango-rust/tree/main). The project carries Mango's GPL-3.0-or-later license. The nested server draws on Smithay's Smallvil example, whose [MIT notice](rust/LICENSE-SMALLVIL) is included.

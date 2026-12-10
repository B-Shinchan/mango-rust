# Mango — Wayland Tiling Compositor Workbench

This project is a web-based TypeScript + React port of the [Mango Rust](https://github.com/B-Shinchan/mango-rust) Wayland tiling compositor engine, adapted to run directly in a Node.js / Vite environment on port `3000`.

## Ported Features

- **All 14 Mango 0.19.13 Layouts**: `tile`, `scroller`, `grid`, `monocle`, `deck`, `center_tile`, `right_tile`, `vertical_scroller`, `vertical_tile`, `vertical_grid`, `vertical_deck`, `dwindle`, `fair`, and `vertical_fair`, including persistent per-(output, tag) `DwindleTree` binary split trees and `ScrollerState` strip/stack management.
- **Multi-Monitor & Multi-Tag Isolation**: 31-bit `TagSet` bitmask views (including combined views like `1|3`), independent layouts and views across `MANGO-NESTED-1` and `MANGO-NESTED-2`, plus floating, maximized, fullscreen, minimized, and scratchpad states.
- **Live `mmsg` IPC Console**: Interactive query (`get ...`) and action (`dispatch ...`) runner matching Mango's line protocol, plus `mangonag` notifications.
- **`.toml` & `.conf` Config Editor & Validator**: Schema validation (mirroring `mango -p`) with applied, deferred, and error diagnostics that apply live to the simulated compositor.

## Omitted Native Subsystems

Native Linux kernel/display subsystems (`smithay`, DRM/KMS scanout, libinput, libseat, XWayland socket hosting, and GPU shader blur/shadows) cannot run inside a browser sandbox and are simulated visually.

## Development

```sh
npm install
npm run dev
npm test
npm run build
```

# Project state · 12 December 2026

**Pre-release.** Work only on `main` in B-Shinchan/mangowm-rust. The five other GitHub branches were merged and retired. Read the exact isolated host candidate pin from the workspace candidate flake.lock. See [handoff](HANDOFF.md) and [engineering log](ENGINEERING-LOG.md).

| Scope | Evidence | Limit |
|---|---|---|
| Baseline 6f8e26c | Host ran 116 passing tests per feature set, login helper, three flake outputs, landscape and portrait Xvfb with XWayland | Live Niri timed out |
| Isolated behavior at baseline | Pixel checks, primary selection, confinement, idle inhibition, decorations, single-output test lock, mouse bindings and 10 wheel iterations passed in separate probes | Original combined wheel test failed. DMS registered a layer but reported missing gamma control and an empty output list |
| NixOS candidates at baseline | Host built managed sessions with and without a greeter entry, preserving Niri | Neither activated. No proof of login, GPU scanout, physical hotplug or VT recovery |
| Merged main at aff4d3c | [Rust CI passed](https://github.com/B-Shinchan/mangowm-rust/actions/runs/48989585189) for both feature suites, Clippy, formatting and nested XWayland in both orientations. Local run passed 118 of 122 per suite | Four local socket failures per suite. Native display and live Niri require host tests |
| Managed login at f0b1c0d | Login mock covers replacement session and failed ownership lookup. Isolated module evaluation lists Niri for the base and Mango alongside Niri for the secondary entry | Full host build, activation, login and logout pending |
| Native startup | Both delayed-seat regressions passed in both builds. Local builds passed 120 of 124 tests per feature set. The extracted candidate Home Manager profile parsed without warnings | Four socket tests blocked per suite locally. Physical seat and GPU access require a real VT |

The [inventory](port-inventory.md) is a historical subsystem map. Later evidence above supersedes older test status. Still open are hardware and multi-output validation, shell integration, production locking, screenshot and portal recording workflows, remaining configuration, window management, X11 and protocol differences, and visual effects. DMS and Dux Shell require separate acceptance.

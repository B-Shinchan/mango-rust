# Project state · 12 December 2026

**Pre-release. Installed desktop acceptance remains open.** The active branch is antigravity/complete-c-parity. Local 50ca9ad and GitHub 7441834 have source tree b615e492c6ece6e6951f6857276acafd0115b724. Later documentation commits can change the tree. See [handoff](HANDOFF.md) and [engineering log](ENGINEERING-LOG.md).

| Scope | Evidence | Limit |
|---|---|---|
| Baseline 6f8e26c | Host ran 116 passing tests per feature set, login helper, three flake outputs, landscape and portrait Xvfb with XWayland | Live Niri timed out |
| Isolated behavior at baseline | Pixel checks, primary selection, confinement, idle inhibition, decorations, single-output test lock, mouse bindings and 10 wheel iterations passed in separate probes | Original combined wheel test failed. DMS registered a layer but reported missing gamma control and an empty output list |
| NixOS candidates at baseline | Host built managed sessions with and without a greeter entry, preserving Niri | Neither activated. No proof of login, GPU scanout, physical hotplug or VT recovery |
| Current Rust changes | Host callback pacing regression passed, 113 of 117 tests passed per feature set in restricted environment, build and login helper passed | Four socket failures per suite. No new host result yet |

The [inventory](port-inventory.md) is a historical subsystem map. Later evidence above supersedes older test status. Still open are hardware and multi-output validation, shell integration, production locking, screenshot and portal recording workflows, remaining configuration, window management, X11 and protocol differences, and visual effects. DMS and Dux Shell require separate acceptance.

# MangoWM Rust engineering

Read docs/PROJECT-STATE.md, docs/HANDOFF.md, the latest docs/ENGINEERING-LOG.md entries and the relevant rows of docs/port-inventory.md before editing. Check Git status, worktrees, remote branch and tree IDs. Update these records at each milestone and before handoff. Keep instructions here stable.

## Priorities

1. Deliver a working installed NixOS session with a recoverable login, native DRM/KMS scanout, input, terminal, shell, reload, logout and VT recovery. Investigate startup failures before cosmetic work.
2. Match Mango 0.19.13 (da23e6c plus b9406ce and 24fbf2e). Compare C behavior, defaults, state transitions and failure paths with Rust. Preserve layouts, tags, bindings, IPC, configuration, utilities, XWayland, Wayland clients, desktop services, capture and effects. Track gaps with concrete tests.
3. Maintain portable native Rust, forbid unsafe first-party Rust, keep necessary packaging and scripts. Avoid web substitutes, stubs, unimplemented globals and silent fallbacks. Review permissions, input isolation, lifetime, cleanup and performance.

## Ownership and safety

Codex owns architecture, GPU and protocol correctness, concurrency, security, integration and final review. Give Antigravity bounded independent tests or scoped changes with revision, isolation requirements, acceptance criteria and log paths. Use docs/host-verification.md. Review evidence before merging. Record whether assignments were actually delivered.

Keep the C reference read-only. Protect the working Niri session, user data, host configuration and fallback login. Use disposable HOME and XDG directories, explicit configs and private buses. Synthetic input and experimental locking belong only in isolated displays. Require the user's participation for live session transitions and system activation.

Run formatting, strict Clippy, both locked feature suites, login helper, Nix checks, packaged smoke and relevant behavioral tests. Record failures and blocked hardware separately. Preserve assertions. Commit coherent changes to B-Shinchan/mangowm-rust directly on main. Do not create branches. Use detached checkouts for independent verification. Verify remote tree and ancestry, preserve independent work and never force-push. Compilation alone cannot establish readiness.

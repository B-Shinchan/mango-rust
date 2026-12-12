# Continuation

Read AGENTS.md and PROJECT-STATE.md. Compare local HEAD and GitHub branch trees before integrating. Use main only. Both local checkouts were synchronized with GitHub. Use a clean detached checkout of the current remote for independent testing. Preserve the existing reference, candidate and previous logs.

The previous desktop conversation ended at 6f8e26c. Its Antigravity report has already been reconciled in PROJECT-STATE.md. See the desktop recovery entry in ENGINEERING-LOG.md for the historical DRM failure. Use these records first, since desktop cache entries can expire.

## Next Antigravity assignment · ready for delivery

1. Record SHA and tree, then follow host-verification.md. Run locked tests with and without default features (124 expected each), strict Clippy, login helper and flake checks. Build the package and both options outputs. Save logs outside Git under logs/verify-<sha>.
2. From the detached checkout run the updated workspace acceptance-tests/run-isolated-regression.sh under nix develop with MANGO_PKG set to the new package. Check the private bus, Xtst loading and wheel sequence 1→2→2→1 with client axis delivery. Repeat both packaged Xvfb orientations.
3. On Niri use the original nested smoke command with packaged mango and mmsg, private config and no host input injection. Exercise visible, obscured and restored windows. Time all-clients calls during animation. Require the existing two-second IPC and 15-second resizor limits, all four geometry cases and resumed rendering. If stalled, timestamp bind, render, submit and host redraw separately. Return sanitized logs and failures.
4. Check the external candidate pin against main before running. Run `bash ../verify-mango-candidate.sh` from the active checkout to build the base and nixos-mango variants without activation. Record the exact input. If later code changes require a different revision, refresh the pin and lock together. Check the selected executable, GPU library paths, shell units and Niri fallback. Return exact store paths. Avoid reusing stale result links.

## Native milestone

After host checks arrange a user-attended spare VT test following installation.md. Record the actual fallback VT. Use the verified host package and isolated profile. Confirm first frame, keyboard, pointer, kitty, bindings, output changes, VT return and clean exit. Diagnose the first failing stage from native logs. Only then arrange controlled greeter testing with rollback. Keep experimental lock disabled. Continue the behavioral inventory with evidence after each fix.

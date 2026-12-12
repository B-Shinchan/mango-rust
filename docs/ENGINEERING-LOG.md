# Engineering log

## 12 December 2026 · Recovery

No matching local rollout or indexed thread was available. Recovered the original assignment from the saved project brief, relevant conversation excerpts, workspace handoff and Antigravity report. Verified local 08b73cb and GitHub/detached 6f8e26c share tree 36c496886c75879e4166d8293ca477cf79263fa5. Local origin tracking at ff95995 was stale. No replay or reset required.

The parent workspace holds ANTIGRAVITY-TEST-REPORT.md and logs/verify-6f8e26c/. The build log records passing host tests. The followup3 runner records five passes. Live Niri timed out in weston-resizor (exit 124) and the separate configured-geometry log shows a two-second all-clients timeout. Configure gaps correlate with throttling. No direct swap timing established causality.

## 12 December 2026 · Nested rendering and test environment

Smithay 0.7 calls pre_present_notify on submit. Winit delays requested Wayland redraws while a frame callback is outstanding. Disarm the frame deadline after a Wayland submit and request redraw. Continue polling IPC, input, repeats and idle deadlines. X11 and no-submit frames retain timed scheduling. This limits queued swaps but cannot guarantee a driver call never blocks.

Added D-Bus and libXtst to development shells. In the external workspace runner, remove LD_LIBRARY_PATH for Xvfb and D-Bus, specify the private bus config and restore libraries for Python. Corrected two tag moves to view changes in verify_assignments_2_3.py. These two external files are outside Git.

Cached Rust 1.95 with local linker paths was used because the Nix daemon socket was denied. Cargo fmt, locked offline build, Clippy with warnings denied, login wrapper, Nix parsing and formatting, external shell syntax and Python compilation passed. Both local VT profiles passed mango -p. Each locked suite passed 109 core, one mangonag and three mmsg tests. XDG, panel, clipboard and mmsg watch tests failed with EPERM. The frame clock regression passed in both suites. Clean Xvfb and D-Bus attempts failed at socket binding. No test assertions were relaxed.

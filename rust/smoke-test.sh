#!/usr/bin/env bash
set -euo pipefail

compositor_bin="${1:?path to mango-rust required}"
runtime_dir="$(mktemp -d)"
export XDG_RUNTIME_DIR="$runtime_dir"
compositor_pid=""
client_pid=""

cleanup() {
    local status=$?
    if [ -n "$client_pid" ]; then
        kill "$client_pid" 2>/dev/null || true
        wait "$client_pid" 2>/dev/null || true
    fi
    if [ -n "$compositor_pid" ]; then
        kill "$compositor_pid" 2>/dev/null || true
        wait "$compositor_pid" 2>/dev/null || true
    fi
    if [ "$status" -ne 0 ]; then
        cat "$runtime_dir/compositor.log" "$runtime_dir/client.log" 2>/dev/null || true
    fi
    rm -r "$runtime_dir"
}
trap cleanup EXIT

"$compositor_bin" >"$runtime_dir/compositor.log" 2>&1 &
compositor_pid=$!
socket_name=""
for _ in {1..80}; do
    socket_name="$(sed -n 's/^WAYLAND_DISPLAY=//p' "$runtime_dir/compositor.log")"
    if [ -n "$socket_name" ] && [ -S "$runtime_dir/$socket_name" ]; then
        break
    fi
    kill -0 "$compositor_pid"
    sleep 0.1
done
[ -n "$socket_name" ]
export WAYLAND_DISPLAY="$socket_name"
timeout 10 wayland-info >"$runtime_dir/globals"
for global in wl_compositor wl_shm wl_seat wl_output xdg_wm_base; do
    grep -F "'$global'" "$runtime_dir/globals"
done

WAYLAND_DEBUG=client weston-simple-shm >"$runtime_dir/client.log" 2>&1 &
client_pid=$!
for _ in {1..80}; do
    if grep -Eq 'wl_callback@[0-9]+\.done\(' "$runtime_dir/client.log" &&
        grep -Eq 'xdg_surface@[0-9]+\.ack_configure\(' "$runtime_dir/client.log" &&
        grep -Eq 'wl_buffer@[0-9]+\.release\(' "$runtime_dir/client.log"; then
        kill -0 "$compositor_pid"
        kill -0 "$client_pid"
        exit 0
    fi
    kill -0 "$compositor_pid"
    kill -0 "$client_pid"
    sleep 0.1
done
exit 1

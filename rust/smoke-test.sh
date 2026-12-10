#!/usr/bin/env bash
set -euo pipefail

compositor_bin="${1:?path to mango-rust required}"
mmsg_bin="${2:?path to mmsg required}"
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
MANGO_INSTANCE_SIGNATURE="$(sed -n 's/^MANGO_INSTANCE_SIGNATURE=//p' "$runtime_dir/compositor.log")"
export MANGO_INSTANCE_SIGNATURE
[ -S "$MANGO_INSTANCE_SIGNATURE" ]
timeout 10 wayland-info >"$runtime_dir/globals"
for global in wl_compositor wl_shm wl_seat wl_output xdg_wm_base; do
    grep -F "'$global'" "$runtime_dir/globals"
done

client_bin="weston-simple-shm"
if ! command -v "$client_bin" >/dev/null 2>&1; then
    for candidate in weston-presentation-shm weston-flower; do
        if command -v "$candidate" >/dev/null 2>&1; then
            client_bin="$candidate"
            break
        fi
    done
fi

WAYLAND_DEBUG=client "$client_bin" >"$runtime_dir/client.log" 2>&1 &
client_pid=$!
client_ready=no
for _ in {1..80}; do
    if grep -Eq 'wl_callback[@#][0-9]+\.done\(' "$runtime_dir/client.log" &&
        grep -Eq 'xdg_surface[@#][0-9]+\.ack_configure\(' "$runtime_dir/client.log" &&
        grep -Eq 'wl_buffer[@#][0-9]+\.release\(' "$runtime_dir/client.log"; then
        kill -0 "$compositor_pid"
        kill -0 "$client_pid"
        client_ready=yes
        break
    fi
    kill -0 "$compositor_pid"
    kill -0 "$client_pid"
    sleep 0.1
done
[ "$client_ready" = yes ]

timeout 15 python3 - "$mmsg_bin" "$client_bin" <<'PY'
import json
import os
import socket
import subprocess
import sys
import time

mmsg, client_bin = sys.argv[1:]


def call(*args):
    return json.loads(subprocess.check_output([mmsg, *args], timeout=2))


def active_tags():
    return call("get", "tags", monitor)["active_tags"]


assert call("get", "version")["version"]
state = call("get", "all-monitors")["monitors"]
assert len(state) == 1 and state[0]["width"] > 0
monitor = state[0]["name"]
client = call("get", "focusing-client")
assert client["tags"] == [1] and client["is_visible"]
assert call("get", "client", str(client["id"]))["is_focused"]
assert call("get", "tag", monitor, "1")["client_count"] == 1

with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
    sock.connect(os.environ["MANGO_INSTANCE_SIGNATURE"])
    sock.sendall(b"get ver")
    sock.sendall(b"sion\n")
    with sock.makefile("rb") as reply:
        assert json.loads(reply.readline()) == call("get", "version")
        assert reply.readline() == b""

with subprocess.Popen(
    [mmsg, "watch", "tags", monitor], stdout=subprocess.PIPE
) as watch:
    try:
        initial = json.loads(watch.stdout.readline())
        assert initial["active_tags"] == [1]
        assert call("dispatch", "view,2") == {"success": True}
        assert json.loads(watch.stdout.readline())["active_tags"] == [2]
        assert active_tags() == [2]
        assert not call("get", "client", str(client["id"]))["is_visible"]
        assert call("dispatch", "toggleview,1") == {"success": True}
        assert json.loads(watch.stdout.readline())["active_tags"] == [1, 2]
        assert call("dispatch", "setlayout,monocle") == {"success": True}
        updated = json.loads(watch.stdout.readline())
        assert updated["tags"][0]["layout"] == "M"
        assert call("get", "monitor", monitor)["layout_index"] == 3
    finally:
        watch.terminate()

assert call("dispatch", "not_a_mango_command") == {"error": "unknown function"}
assert call("get", "version")["version"]

extra_clients = []
try:
    for _ in range(2):
        extra_clients.append(subprocess.Popen([client_bin], stdout=subprocess.DEVNULL))
    for _ in range(50):
        if len(call("get", "all-clients")["clients"]) == 3:
            break
        if any(process.poll() is not None for process in extra_clients):
            raise AssertionError("A Wayland test client exited before mapping its window")
        time.sleep(0.1)
    else:
        raise AssertionError("Expected three mapped Wayland windows")

    layouts = {
        "grid": 2, "deck": 4, "center_tile": 5, "right_tile": 6, "vertical_tile": 8,
        "vertical_grid": 9, "vertical_deck": 10, "fair": 12, "vertical_fair": 13,
    }
    listed = {layout["name"] for layout in call("get", "layouts")["layouts"]}
    assert layouts.keys() <= listed
    for name, index in layouts.items():
        assert call("dispatch", f"setlayout,{name}") == {"success": True}
        assert call("get", "monitor", monitor)["layout_index"] == index
        clients = call("get", "all-clients")["clients"]
        master, first, second = [
            tuple(client[key] for key in ("x", "y", "width", "height"))
            for client in clients
        ]
        match name:
            case "grid":
                assert master[1] == first[1] < second[1]
                assert master[0] < second[0] < first[0]
            case "vertical_grid":
                assert master[0] == first[0] < second[0]
                assert master[1] < second[1] < first[1]
            case "fair":
                assert master[0] < first[0] == second[0]
                assert master[1] == first[1] < second[1]
                assert master[3] > first[3]
            case "vertical_fair":
                assert master[1] < first[1] == second[1]
                assert master[0] == first[0] < second[0]
                assert master[2] > first[2]
            case "right_tile":
                assert master[0] > first[0] == second[0]
                assert first[1] < second[1]
            case "center_tile":
                assert first[0] < master[0] < second[0]
                assert master[1] == first[1] == second[1]
                assert first[2:] == second[2:]
            case "vertical_tile":
                assert master[1] < first[1] == second[1]
                assert first[0] < second[0]
            case "deck":
                assert first == second and master[0] < first[0]
            case "vertical_deck":
                assert first == second and master[1] < first[1]
finally:
    for process in extra_clients:
        if process.poll() is None:
            process.terminate()
        process.wait(timeout=2)
PY

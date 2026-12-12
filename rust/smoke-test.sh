#!/usr/bin/env bash
set -euo pipefail

compositor_bin="${1:?path to mango-rust required}"
mmsg_bin="${2:?path to mmsg required}"
host_wayland_display="${WAYLAND_DISPLAY:-}"
if [[ -n "$host_wayland_display" && "$host_wayland_display" != /* ]]; then
    host_wayland_display="${XDG_RUNTIME_DIR:?relative WAYLAND_DISPLAY requires XDG_RUNTIME_DIR}/$host_wayland_display"
fi
if [ -n "$host_wayland_display" ]; then
    export WAYLAND_DISPLAY="$host_wayland_display"
fi
runtime_dir="$(mktemp -d)"
export XDG_RUNTIME_DIR="$runtime_dir"
empty_xdg_config="$(mktemp -d)"
export XDG_CONFIG_HOME="$empty_xdg_config"
compositor_pid=""
client_pid=""
cfg_runtime_dirs=()
extra_pids=()

cleanup() {
    local status=$?
    for pid in "${extra_pids[@]}"; do
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    done
    if [ -n "$client_pid" ]; then
        kill "$client_pid" 2>/dev/null || true
        wait "$client_pid" 2>/dev/null || true
    fi
    if [ -n "$compositor_pid" ]; then
        kill "$compositor_pid" 2>/dev/null || true
        wait "$compositor_pid" 2>/dev/null || true
    fi
    if [ "$status" -ne 0 ]; then
        cat "$runtime_dir/compositor.log" "$runtime_dir/client.log" "$runtime_dir/x11.log" 2>/dev/null || true
        for dir in "${cfg_runtime_dirs[@]}"; do
            cat "$dir/compositor.log" 2>/dev/null || true
        done
    fi
    for dir in "${cfg_runtime_dirs[@]}"; do
        rm -rf "$dir" 2>/dev/null || true
    done
    rm -rf "$empty_xdg_config"
    rm -r "$runtime_dir"
}
trap cleanup EXIT

printf '%s\n' 'window_rule=title:^Mango X11 smoke test$,is_floating:1' >"$runtime_dir/smoke.conf"
"$compositor_bin" -c "$runtime_dir/smoke.conf" >"$runtime_dir/compositor.log" 2>&1 &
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
for global in wl_compositor wl_shm wl_seat wl_output xdg_wm_base zwlr_layer_shell_v1 wp_viewporter zwp_relative_pointer_manager_v1 ext_foreign_toplevel_list_v1 zwlr_foreign_toplevel_manager_v1 ext_data_control_manager_v1 zwlr_data_control_manager_v1 zwp_primary_selection_device_manager_v1 zxdg_decoration_manager_v1 wp_fractional_scale_manager_v1 zwp_text_input_manager_v3 zwp_idle_inhibit_manager_v1 ext_idle_notifier_v1 zwp_pointer_constraints_v1; do
    grep -F "'$global'" "$runtime_dir/globals"
done

mangonag_bin="$(dirname -- "$compositor_bin")/mangonag"
if [ -x "$mangonag_bin" ]; then
    "$mangonag_bin" --message 'Mango Rust smoke test' --timeout 2500 &
    mangonag_pid=$!
    extra_pids+=("$mangonag_pid")
    panel_seen=no
    for _ in {1..45}; do
        if "$mmsg_bin" get all-layers | grep -qE '"name"[[:space:]]*:[[:space:]]*"mangonag"'; then
            panel_seen=yes
            break
        fi
        kill -0 "$mangonag_pid"
        sleep 0.05
    done
    [ "$panel_seen" = yes ]
    wait "$mangonag_pid"
fi

if [ "${MANGO_EXPECT_XWAYLAND:-0}" = 1 ] && ! command -v xterm >/dev/null 2>&1; then
    echo "XWayland smoke testing requires xterm" >&2
    exit 1
fi
if command -v xterm >/dev/null 2>&1; then
    x11_display="$(sed -n 's/^DISPLAY=//p' "$runtime_dir/compositor.log")"
    if [ -n "$x11_display" ]; then
        DISPLAY="$x11_display" xterm -T 'Mango X11 smoke test' -e sleep 20 >"$runtime_dir/x11.log" 2>&1 &
        xterm_pid=$!
        extra_pids+=("$xterm_pid")
        x11_mapped=no
        for _ in {1..60}; do
            if "$mmsg_bin" get all-clients | grep -qE '"is_xwayland"[[:space:]]*:[[:space:]]*true'; then
                x11_mapped=yes
                break
            fi
            if ! kill -0 "$xterm_pid"; then
                cat "$runtime_dir/x11.log"
                exit 1
            fi
            sleep 0.1
        done
        [ "$x11_mapped" = yes ]
        "$mmsg_bin" get all-clients | python3 -c '
import json
import sys

clients = json.load(sys.stdin)["clients"]
assert any(client["is_xwayland"] and client["is_floating"]
           and client["foreign_toplevel_id"]
           and client["title"] == "Mango X11 smoke test" for client in clients), clients
'
        kill "$xterm_pid"
        wait "$xterm_pid" || true
        for _ in {1..40}; do
            if ! "$mmsg_bin" get all-clients | grep -qE '"is_xwayland"[[:space:]]*:[[:space:]]*true'; then
                break
            fi
            sleep 0.1
        done
        ! "$mmsg_bin" get all-clients | grep -qE '"is_xwayland"[[:space:]]*:[[:space:]]*true'
    elif [ "${MANGO_EXPECT_XWAYLAND:-0}" = 1 ]; then
        cat "$runtime_dir/compositor.log"
        exit 1
    fi
fi

if command -v weston-resizor >/dev/null 2>&1; then
    client_bin=weston-resizor
elif command -v weston-simple-shm >/dev/null 2>&1; then
    client_bin=weston-simple-shm
else
    echo "Smoke testing requires weston-simple-shm or weston-resizor" >&2
    exit 1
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
import select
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
assert call("get", "keymode") == {"keymode": "default"}
assert call("dispatch", "setkeymode,smoke") == {"success": True}
assert call("get", "keymode") == {"keymode": "smoke"}
assert call("dispatch", "setkeymode,default") == {"success": True}
state = call("get", "all-monitors")["monitors"]
assert len(state) == 1 and state[0]["width"] > 0
monitor = state[0]["name"]
client = call("get", "focusing-client")
assert client["tags"] == [1] and client["is_visible"]
assert call("get", "client", str(client["id"]))["is_focused"]
assert call("get", "tag", monitor, "1")["client_count"] == 1
assert call("dispatch", "setoption,tag_num,31") == {"success": True}
assert call("dispatch", "tag,31") == {"success": True}
assert active_tags() == [31]
assert call("dispatch", "setoption,tag_num,3") == {"success": True}
assert active_tags() == [3]
assert call("get", "client", str(client["id"]))["tags"] == [3]
assert call("dispatch", "tag,1") == {"success": True}
assert call("dispatch", "setoption,tag_num,9") == {"success": True}

geometry_keys = ("x", "y", "width", "height")
geometry = lambda window: tuple(window[key] for key in geometry_keys)
original = geometry(client)
output_rect = geometry(state[0])
assert call("dispatch", "togglefullscreen") == {"success": True}
full = call("get", "focusing-client")
assert full["id"] == client["id"] and full["is_fullscreen"]
assert not full["is_maximized"] and geometry(full) == output_rect
assert call("dispatch", "togglemaximizescreen") == {"success": True}
maximized = call("get", "focusing-client")
assert maximized["is_maximized"] and not maximized["is_fullscreen"]
x, y, width, height = output_rect
assert geometry(maximized) == (x + 10, y + 10, width - 20, height - 20)
assert call("dispatch", "togglemaximizescreen") == {"success": True}
restored = call("get", "focusing-client")
assert not restored["is_fullscreen"] and not restored["is_maximized"]
assert geometry(restored) == original
assert call("dispatch", "togglefloating") == {"success": True}
assert call("get", "focusing-client")["is_floating"]
assert call("dispatch", "resizewin,300,230") == {"success": True}
assert call("dispatch", "movewin,40,50") == {"success": True}
assert geometry(call("get", "focusing-client")) == (40, 50, 300, 230)
assert call("dispatch", "movewin,+20,-10") == {"success": True}
assert geometry(call("get", "focusing-client")) == (60, 40, 300, 230)
assert call("dispatch", "togglefloating") == {"success": True}
assert geometry(call("get", "focusing-client")) == original
assert call("dispatch", "togglefloating") == {"success": True}
assert geometry(call("get", "focusing-client")) == (60, 40, 300, 230)
assert call("dispatch", "togglefloating") == {"success": True}
assert call("dispatch", "minimized") == {"success": True}
hidden = call("get", "client", str(client["id"]))
assert hidden["is_minimized"] and hidden["is_scratchpad"]
assert not hidden["is_visible"] and hidden["tags"] == []
assert call("get", "tag", monitor, "1")["client_count"] == 0
assert call("dispatch", "toggle_scratchpad") == {"success": True}
shown = call("get", "focusing-client")
assert shown["id"] == client["id"] and shown["is_floating"] and shown["is_visible"]
assert shown["is_scratchpad"] and not shown["is_minimized"]
assert call("dispatch", "toggle_scratchpad") == {"success": True}
assert call("get", "client", str(client["id"]))["is_minimized"]
assert call("dispatch", "restore_minimized") == {"success": True}
restored = call("get", "focusing-client")
assert restored["id"] == client["id"] and restored["is_visible"]
assert not restored["is_minimized"] and not restored["is_scratchpad"]
assert geometry(restored) == original

with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
    sock.connect(os.environ["MANGO_INSTANCE_SIGNATURE"])
    sock.sendall(b"get ver")
    sock.sendall(b"sion\n")
    with sock.makefile("rb") as reply:
        assert json.loads(reply.readline()) == call("get", "version")
        assert reply.readline() == b""

for topic in ("monitor", "tags", "last_open_surface"):
    name = "MangoSmokeMissingOutput"
    assert call("get", topic, name) == {"error": "monitor not found"}
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as subscriber:
        subscriber.connect(os.environ["MANGO_INSTANCE_SIGNATURE"])
        subscriber.sendall(f"watch {topic} {name}\n".encode())
        assert call("dispatch", "view,1") == {"success": True}
        assert not select.select([subscriber], [], [], 0.15)[0], topic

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

    assert call("dispatch", "setlayout,tile") == {"success": True}
    base_master = call("get", "all-clients")["clients"][0]
    assert call("dispatch", "setmfact,1.65") == {"success": True}
    assert call("get", "all-clients")["clients"][0]["width"] > base_master["width"]
    assert call("dispatch", "setmfact,1.55") == {"success": True}
    assert call("dispatch", "incnmaster,-1") == {"success": True}
    stacked = call("get", "all-clients")["clients"]
    assert len({(window["x"], window["width"]) for window in stacked}) == 1
    assert call("dispatch", "incnmaster,1") == {"success": True}
    assert call("dispatch", "focusdir,right") == {"success": True}
    assert call("get", "focusing-client")["x"] > base_master["x"]
    assert call("dispatch", "focusdir,left") == {"success": True}
    assert call("get", "focusing-client")["id"] == base_master["id"]

    layouts = {
        "scroller": 1, "grid": 2, "deck": 4, "center_tile": 5, "right_tile": 6,
        "vertical_scroller": 7, "vertical_tile": 8, "vertical_grid": 9,
        "vertical_deck": 10, "dwindle": 11, "fair": 12, "vertical_fair": 13,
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
            case "scroller":
                assert master[0] < first[0] < second[0]
                assert master[1] == first[1] == second[1]
            case "vertical_scroller":
                assert master[1] < first[1] < second[1]
                assert master[0] == first[0] == second[0]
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
            case "dwindle":
                # C dwindle_assign splits the longer axis, preferring X on ties.
                # Both insertions target master. Check the outer and inner split.
                axis = 0 if output_rect[2] >= output_rect[3] else 1
                cross = 1 - axis
                assert master[axis] < first[axis] and second[axis] < first[axis]
                assert master[cross] == first[cross]
                span = [output_rect[2] - 20, output_rect[3] - 20]
                assert first[cross + 2] == span[cross]
                span[axis] -= first[axis] - master[axis]
                inner = 0 if span[0] >= span[1] else 1
                assert master[inner] < second[inner]
                assert master[1-inner] == second[1-inner]
                assert master[3-inner] == second[3-inner]
finally:
    for process in extra_clients:
        if process.poll() is None:
            process.terminate()
        process.wait(timeout=2)
PY

# Stop baseline nested compositor before testing configured .conf and .toml geometry.
kill "$client_pid" 2>/dev/null || true
wait "$client_pid" 2>/dev/null || true
client_pid=""
kill "$compositor_pid" 2>/dev/null || true
wait "$compositor_pid" 2>/dev/null || true
compositor_pid=""

# Validate shipped examples & invalid-value reporting via -c / -p.
repo_root="$(cd "$(dirname "$0")/.." && pwd)"
if [ -f "$repo_root/assets/config.conf" ] && [ -f "$repo_root/assets/config.toml" ]; then
    "$compositor_bin" -c "$repo_root/assets/config.conf" -p 2>"$runtime_dir/check_conf.log"
    grep -F "not applied" "$runtime_dir/check_conf.log" >/dev/null
    "$compositor_bin" -c "$repo_root/assets/config.toml" -p 2>"$runtime_dir/check_toml.log"
    grep -F "not applied" "$runtime_dir/check_toml.log" >/dev/null
fi

bad_conf="$runtime_dir/bad.conf"
printf 'gap_inner_horizontal=bad_int\n' >"$bad_conf"
if "$compositor_bin" -c "$bad_conf" -p 2>"$runtime_dir/bad_conf.log"; then
    echo "expected invalid .conf to fail -p check" >&2
    exit 1
fi
grep -F "$bad_conf:1" "$runtime_dir/bad_conf.log" >/dev/null
grep -F "gap_inner_horizontal" "$runtime_dir/bad_conf.log" >/dev/null

# Verify custom gap/master/tag_rule settings in BOTH .conf (-c) and .toml (XDG_CONFIG_HOME)
# alter actual live Wayland client window geometry identically.

verify_configured_geometry() {
    local mode="$1"
    local cfg_dir
    cfg_dir="$(mktemp -d)"
    cfg_runtime_dirs+=("$cfg_dir")
    local comp_log="$cfg_dir/compositor.log"
    local cfg_rt="$cfg_dir/rt"
    mkdir -p "$cfg_rt" "$cfg_dir/xdg/mango"
    local cfg_file="$cfg_dir/custom.conf"
    local host_env=(-u WAYLAND_DISPLAY -u MANGO_INSTANCE_SIGNATURE)
    if [ -n "$host_wayland_display" ]; then
        host_env=(-u MANGO_INSTANCE_SIGNATURE WAYLAND_DISPLAY="$host_wayland_display")
    fi

    if [ "$mode" = "conf" ]; then
        cat >"$cfg_file" <<'EOF'
gap_inner_horizontal=20
gap_inner_vertical=12
gap_outer_horizontal=40
gap_outer_vertical=30
default_master_factor=0.6
default_master_count=1
tag_rule=id:1,layout_name:tile
tag_rule=id:2,layout_name:right_tile
EOF
        "$compositor_bin" -c "$cfg_file" -p 2>"$cfg_dir/check.log"
        env "${host_env[@]}" XDG_RUNTIME_DIR="$cfg_rt" "$compositor_bin" -c "$cfg_file" >"$comp_log" 2>&1 &
    elif [ "$mode" = "toml_root" ]; then
        cfg_file="$cfg_dir/root.toml"
        cat >"$cfg_file" <<'EOF'
gap_outer_horizontal = 40

[global]
gap_inner_horizontal = 20
gap_inner_vertical = 12
gap_outer_vertical = 30
default_master_factor = 0.6
default_master_count = 1

[[rule.tag_rule]]
id = 1
layout_name = "tile"

[[rule.tag_rule]]
id = 2
layout_name = "right_tile"
EOF
        "$compositor_bin" -c "$cfg_file" -p 2>"$cfg_dir/check.log"
        env "${host_env[@]}" XDG_RUNTIME_DIR="$cfg_rt" "$compositor_bin" -c "$cfg_file" >"$comp_log" 2>&1 &
    elif [ "$mode" = "extensionless_commented_toml" ]; then
        cfg_file="$cfg_dir/custom-config"
        cat >"$cfg_file" <<'EOF'
# Leading comment before TOML section
# Second comment line

[global]
gap_outer_horizontal = 40
gap_inner_horizontal = 20
gap_inner_vertical = 12
gap_outer_vertical = 30
default_master_factor = 0.6
default_master_count = 1

[[rule.tag_rule]]
id = 1
layout_name = "tile"

[[rule.tag_rule]]
id = 2
layout_name = "right_tile"
EOF
        "$compositor_bin" -c "$cfg_file" -p 2>"$cfg_dir/check.log"
        env "${host_env[@]}" XDG_RUNTIME_DIR="$cfg_rt" "$compositor_bin" -c "$cfg_file" >"$comp_log" 2>&1 &
    else
        cat >"$cfg_dir/xdg/mango/config.toml" <<'EOF'
[global]
gap_inner_horizontal = 20
gap_inner_vertical = 12
gap_outer_horizontal = 40
gap_outer_vertical = 30
default_master_factor = 0.6
default_master_count = 1

[[rule.tag_rule]]
id = 1
layout_name = "tile"

[[rule.tag_rule]]
id = 2
layout_name = "right_tile"
EOF
        env "${host_env[@]}" XDG_RUNTIME_DIR="$cfg_rt" XDG_CONFIG_HOME="$cfg_dir/xdg" "$compositor_bin" -p 2>"$cfg_dir/check.log"
        env "${host_env[@]}" XDG_RUNTIME_DIR="$cfg_rt" XDG_CONFIG_HOME="$cfg_dir/xdg" "$compositor_bin" >"$comp_log" 2>&1 &
    fi
    local sub_pid=$!
    extra_pids+=("$sub_pid")

    local sub_sock=""
    for _ in {1..80}; do
        sub_sock="$(sed -n 's/^WAYLAND_DISPLAY=//p' "$comp_log")"
        if [ -n "$sub_sock" ] && [ -S "$cfg_rt/$sub_sock" ]; then
            break
        fi
        kill -0 "$sub_pid"
        sleep 0.1
    done
    [ -n "$sub_sock" ]
    local sub_ipc
    sub_ipc="$(sed -n 's/^MANGO_INSTANCE_SIGNATURE=//p' "$comp_log")"
    [ -S "$sub_ipc" ]

    env -u WAYLAND_DISPLAY XDG_RUNTIME_DIR="$cfg_rt" WAYLAND_DISPLAY="$sub_sock" "$client_bin" >/dev/null 2>&1 &
    local c1=$!
    env -u WAYLAND_DISPLAY XDG_RUNTIME_DIR="$cfg_rt" WAYLAND_DISPLAY="$sub_sock" "$client_bin" >/dev/null 2>&1 &
    local c2=$!
    extra_pids+=("$c1" "$c2")

    timeout 15 python3 - "$mmsg_bin" "$sub_ipc" <<'PY'
import json
import os
import subprocess
import sys
import time

mmsg, ipc_path = sys.argv[1:]
env = {**os.environ, "MANGO_INSTANCE_SIGNATURE": ipc_path}

clients = []
for _ in range(80):
    data = json.loads(subprocess.check_output([mmsg, "get", "all-clients"], env=env, timeout=2))
    clients = data["clients"]
    if len(clients) == 2 and all(c["width"] > 0 and c["height"] > 0 for c in clients):
        break
    time.sleep(0.1)
else:
    raise AssertionError(f"Expected 2 mapped clients, got {clients}")

mon = json.loads(subprocess.check_output([mmsg, "get", "all-monitors"], env=env, timeout=2))["monitors"][0]
master, stack = sorted(clients, key=lambda c: c["x"])
assert master["x"] == 40, f"expected outer_h=40, got {master}"
assert master["y"] == 30, f"expected outer_v=30, got {master}"
assert stack["x"] - (master["x"] + master["width"]) == 20, (master, stack)
assert master["height"] == mon["height"] - 60, (master, mon)
assert stack["y"] == 30 and stack["height"] == mon["height"] - 60, (stack, mon)
expected_master_w = int((mon["width"] + 20) * 0.6) - 20
assert master["width"] == expected_master_w, (master["width"], expected_master_w)
tags = json.loads(subprocess.check_output([mmsg, "get", "tags", mon["name"]], env=env, timeout=2))["tags"]
assert tags[0]["layout"] == "T" and tags[1]["layout"] == "RT", tags
PY

    kill "$c1" "$c2" "$sub_pid" 2>/dev/null || true
    wait "$c1" "$c2" "$sub_pid" 2>/dev/null || true
}

verify_configured_geometry conf
verify_configured_geometry toml
verify_configured_geometry toml_root
verify_configured_geometry extensionless_commented_toml

verify_dwindle_transitions() {
    local cfg_dir
    cfg_dir="$(mktemp -d)"
    cfg_runtime_dirs+=("$cfg_dir")
    local comp_log="$cfg_dir/compositor.log"
    local cfg_rt="$cfg_dir/rt"
    mkdir -p "$cfg_rt"
    local cfg_file="$cfg_dir/dwindle.toml"
    cat >"$cfg_file" <<'EOF'
[global]
gap_inner_horizontal = 10
gap_inner_vertical = 10
gap_outer_horizontal = 10
gap_outer_vertical = 10
dwindle_split_ratio = 0.6

[[rule.tag_rule]]
id = 1
layout_name = "dwindle"
EOF
    "$compositor_bin" -c "$cfg_file" -p 2>"$cfg_dir/check.log"
    local host_env=(-u WAYLAND_DISPLAY -u MANGO_INSTANCE_SIGNATURE)
    if [ -n "$host_wayland_display" ]; then
        host_env=(-u MANGO_INSTANCE_SIGNATURE WAYLAND_DISPLAY="$host_wayland_display")
    fi
    env "${host_env[@]}" XDG_RUNTIME_DIR="$cfg_rt" "$compositor_bin" -c "$cfg_file" >"$comp_log" 2>&1 &
    local sub_pid=$!
    extra_pids+=("$sub_pid")

    local sub_sock=""
    for _ in {1..80}; do
        sub_sock="$(sed -n 's/^WAYLAND_DISPLAY=//p' "$comp_log")"
        if [ -n "$sub_sock" ] && [ -S "$cfg_rt/$sub_sock" ]; then
            break
        fi
        kill -0 "$sub_pid"
        sleep 0.1
    done
    [ -n "$sub_sock" ]
    local sub_ipc
    sub_ipc="$(sed -n 's/^MANGO_INSTANCE_SIGNATURE=//p' "$comp_log")"
    [ -S "$sub_ipc" ]

    timeout 25 python3 - "$mmsg_bin" "$sub_ipc" "$cfg_rt" "$sub_sock" "$client_bin" <<'PY'
import json
import os
import subprocess
import sys
import time

mmsg, ipc_path, rt_dir, wl_sock, client_bin = sys.argv[1:]
env = {**os.environ, "MANGO_INSTANCE_SIGNATURE": ipc_path}
cenv = {**os.environ, "XDG_RUNTIME_DIR": rt_dir, "WAYLAND_DISPLAY": wl_sock}

def call(*args):
    return json.loads(subprocess.check_output([mmsg, *args], env=env, timeout=2))

def wait_clients(n):
    for _ in range(80):
        clients = call("get", "all-clients")["clients"]
        if len(clients) == n and all(c["width"] > 0 and c["height"] > 0 for c in clients):
            return {c["id"]: c for c in clients}
        time.sleep(0.1)
    raise AssertionError(f"Expected {n} mapped clients")

procs = []
try:
    mon = call("get", "all-monitors")["monitors"][0]
    tags = call("get", "tags", mon["name"])["tags"]
    assert tags[0]["layout"] == "DW", tags

    # 1. C1 opens alone.
    procs.append(subprocess.Popen([client_bin], env=cenv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    c1_map = wait_clients(1)
    id1 = next(iter(c1_map))
    assert c1_map[id1]["width"] == mon["width"] - 20, c1_map[id1]

    # Express both orientations in coordinates along/across the first split.
    landscape = mon["width"] >= mon["height"]
    along, across, size, extent = (
        ("x", "y", "width", "height") if landscape else ("y", "x", "height", "width")
    )
    procs.append(subprocess.Popen([client_bin], env=cenv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    c2_map = wait_clients(2)
    id2 = next(cid for cid in c2_map if cid != id1)
    area_length = mon[size] - 20
    expected_length = int(area_length * 0.6) - 5
    assert c2_map[id1][size] == expected_length, (c2_map[id1], expected_length)
    assert c2_map[id2][along] > c2_map[id1][along] and c2_map[id2][extent] == mon[extent] - 20

    # 3. C3 opens while C2 is focused -> splits C2 across the shorter monitor axis.
    assert call("get", "focusing-client")["id"] == id2
    procs.append(subprocess.Popen([client_bin], env=cenv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    c3_map = wait_clients(3)
    id3 = next(cid for cid in c3_map if cid not in (id1, id2))
    assert c3_map[id1][size] == expected_length
    assert c3_map[id2][along] == c3_map[id3][along] and c3_map[id2][across] < c3_map[id3][across]

    # Grow the first split and shrink the nested split.
    for _ in range(4):
        if call("get", "focusing-client")["id"] == id2:
            break
        assert call("dispatch", "focusstack,next") == {"success": True}
    else:
        raise AssertionError(f"focusstack never reached client {id2}")
    before2 = wait_clients(3)[id2]
    before1 = wait_clients(3)[id1]
    delta = "+100,-50" if landscape else "-50,+100"
    assert call("dispatch", f"resizewin,{delta}") == {"success": True}
    after_resize = wait_clients(3)
    assert after_resize[id1][size] > before1[size], (before1, after_resize[id1])
    assert after_resize[id2][extent] < before2[extent], (before2, after_resize[id2])

    # 5. Toggle current split flips (id2, id3) to the original axis.
    assert call("dispatch", "dwindle_toggle_current_split") == {"success": True}
    toggled = wait_clients(3)
    assert toggled[id2][across] == toggled[id3][across] and toggled[id2][along] < toggled[id3][along]

    # 6. Close C3 -> C2 promotes back to its original extent.
    procs[2].terminate()
    procs[2].wait(timeout=2)
    after_close = wait_clients(2)
    assert after_close[id2][extent] == mon[extent] - 20

    # 7. Move focused C2 to tag 2 -> tag 2 shows C2 full area, tag 1 shows C1 full area.
    for _ in range(4):
        if call("get", "focusing-client")["id"] == id2:
            break
        assert call("dispatch", "focusstack,next") == {"success": True}
    else:
        raise AssertionError(f"focusstack never reached client {id2}")
    assert call("dispatch", "tag,2") == {"success": True}
    on_tag2 = wait_clients(2)
    assert on_tag2[id2]["width"] == mon["width"] - 20
    assert call("dispatch", "view,1") == {"success": True}
    on_tag1 = wait_clients(2)
    assert on_tag1[id1]["width"] == mon["width"] - 20
finally:
    for p in procs:
        if p.poll() is None:
            p.terminate()
            p.wait(timeout=2)
PY

    kill "$sub_pid" 2>/dev/null || true
    wait "$sub_pid" 2>/dev/null || true
}

verify_dwindle_transitions

verify_scroller_transitions() {
    local orient="$1"
    local cfg_dir
    cfg_dir="$(mktemp -d)"
    cfg_runtime_dirs+=("$cfg_dir")
    local comp_log="$cfg_dir/compositor.log"
    local cfg_rt="$cfg_dir/rt"
    mkdir -p "$cfg_rt"
    local cfg_file="$cfg_dir/scroller.toml"

    if [ "$orient" = "scroller" ]; then
        cat >"$cfg_file" <<'EOF'
[global]
gap_inner_horizontal = 10
gap_inner_vertical = 10
gap_outer_horizontal = 10
gap_outer_vertical = 10
scroller_structs = 24
scroller_default_proportion = 0.6
scroller_default_proportion_single = 0.8
scroller_ignore_proportion_single = 0
scroller_prefer_overspread = 1
scroller_proportion_preset = [0.5, 0.8]

[[rule.tag_rule]]
id = 1
layout_name = "scroller"
EOF
    else
        cfg_file="$cfg_dir/vertical-scroller.conf"
        cat >"$cfg_file" <<'EOF'
gap_inner_horizontal=10
gap_inner_vertical=10
gap_outer_horizontal=10
gap_outer_vertical=10
scroller_structs=24
scroller_default_proportion=0.55
scroller_default_proportion_single=0.85
scroller_ignore_proportion_single=0
scroller_prefer_overspread=1
scroller_proportion_preset=0.5,0.85
tag_rule=id:1,layout_name:vertical_scroller
EOF
    fi

    "$compositor_bin" -c "$cfg_file" -p 2>"$cfg_dir/check.log"
    local host_env=(-u WAYLAND_DISPLAY -u MANGO_INSTANCE_SIGNATURE)
    if [ -n "$host_wayland_display" ]; then
        host_env=(-u MANGO_INSTANCE_SIGNATURE WAYLAND_DISPLAY="$host_wayland_display")
    fi
    env "${host_env[@]}" XDG_RUNTIME_DIR="$cfg_rt" "$compositor_bin" -c "$cfg_file" >"$comp_log" 2>&1 &
    local sub_pid=$!
    extra_pids+=("$sub_pid")

    local sub_sock=""
    for _ in {1..80}; do
        sub_sock="$(sed -n 's/^WAYLAND_DISPLAY=//p' "$comp_log")"
        if [ -n "$sub_sock" ] && [ -S "$cfg_rt/$sub_sock" ]; then
            break
        fi
        kill -0 "$sub_pid"
        sleep 0.1
    done
    [ -n "$sub_sock" ]
    local sub_ipc
    sub_ipc="$(sed -n 's/^MANGO_INSTANCE_SIGNATURE=//p' "$comp_log")"
    [ -S "$sub_ipc" ]

    timeout 25 python3 - "$mmsg_bin" "$sub_ipc" "$cfg_rt" "$sub_sock" "$client_bin" "$orient" <<'PY'
import json
import os
import subprocess
import sys
import time

mmsg, ipc_path, rt_dir, wl_sock, client_bin, orient = sys.argv[1:]
env = {**os.environ, "MANGO_INSTANCE_SIGNATURE": ipc_path}
cenv = {**os.environ, "XDG_RUNTIME_DIR": rt_dir, "WAYLAND_DISPLAY": wl_sock}

def call(*args):
    return json.loads(subprocess.check_output([mmsg, *args], env=env, timeout=2))

def wait_clients(n):
    for _ in range(80):
        clients = call("get", "all-clients")["clients"]
        if len(clients) == n and all(c["width"] > 0 and c["height"] > 0 for c in clients):
            return {c["id"]: c for c in clients}
        time.sleep(0.1)
    raise AssertionError(f"Expected {n} mapped clients")

procs = []
try:
    mon = call("get", "all-monitors")["monitors"][0]
    tags = call("get", "tags", mon["name"])["tags"]
    expected_sym = "S" if orient == "scroller" else "VS"
    assert tags[0]["layout"] == expected_sym, tags

    # 1. C1 opens -> uses scroller_default_proportion_single centered!
    procs.append(subprocess.Popen([client_bin], env=cenv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    c1_map = wait_clients(1)
    id1 = next(iter(c1_map))
    if orient == "scroller":
        exp_single = int((mon["width"] - 20) * 0.8)
        assert c1_map[id1]["width"] == exp_single, (c1_map[id1], exp_single)
        assert c1_map[id1]["x"] == (mon["width"] - exp_single) // 2
    else:
        exp_single = int((mon["height"] - 20) * 0.85)
        assert c1_map[id1]["height"] == exp_single, (c1_map[id1], exp_single)
        assert c1_map[id1]["y"] == (mon["height"] - exp_single) // 2

    # 2. C2 opens -> inserted AFTER C1, uses scroller_default_proportion, scrolls viewport!
    procs.append(subprocess.Popen([client_bin], env=cenv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
    c2_map = wait_clients(2)
    id2 = next(cid for cid in c2_map if cid != id1)
    if orient == "scroller":
        max_main = mon["width"] - 48 - 10
        assert c2_map[id2]["width"] == int(max_main * 0.6)
        assert c2_map[id1]["x"] < c2_map[id2]["x"]
        assert c2_map[id2]["x"] >= 24 and c2_map[id2]["x"] + c2_map[id2]["width"] <= mon["width"] - 24
    else:
        max_main = mon["height"] - 48 - 10
        assert c2_map[id2]["height"] == int(max_main * 0.55)
        assert c2_map[id1]["y"] < c2_map[id2]["y"]
        assert c2_map[id2]["y"] >= 24 and c2_map[id2]["y"] + c2_map[id2]["height"] <= mon["height"] - 24

    # 3. Verify set_proportion + switch_proportion_preset on multi-stack strip, then stack/unstack & resize!
    assert call("dispatch", "set_proportion,0.4") == {"success": True}
    after_prop = wait_clients(2)
    if orient == "scroller":
        assert after_prop[id2]["width"] == int(max_main * 0.4), (after_prop[id2], max_main)
    else:
        assert after_prop[id2]["height"] == int(max_main * 0.4), (after_prop[id2], max_main)

    assert call("dispatch", "switch_proportion_preset") == {"success": True}
    after_preset = wait_clients(2)
    if orient == "scroller":
        assert after_preset[id2]["width"] == int(max_main * 0.5), (after_preset[id2], max_main)
    else:
        assert after_preset[id2]["height"] == int(max_main * 0.5), (after_preset[id2], max_main)

    stack_dir = "left" if orient == "scroller" else "up"
    unstack_dir = "right" if orient == "scroller" else "down"
    assert call("dispatch", f"scroller_stack,{stack_dir}") == {"success": True}
    stacked = wait_clients(2)
    if orient == "scroller":
        assert stacked[id1]["x"] == stacked[id2]["x"] and stacked[id1]["y"] < stacked[id2]["y"]
        assert call("dispatch", "resizewin,+0,+40") == {"success": True}
        resized_stack = wait_clients(2)
        assert resized_stack[id2]["height"] < stacked[id2]["height"], (stacked[id2], resized_stack[id2])
    else:
        assert stacked[id1]["y"] == stacked[id2]["y"] and stacked[id1]["x"] < stacked[id2]["x"]
        assert call("dispatch", "resizewin,+40,+0") == {"success": True}
        resized_stack = wait_clients(2)
        assert resized_stack[id2]["width"] < stacked[id2]["width"], (stacked[id2], resized_stack[id2])

    assert call("dispatch", f"scroller_stack,{unstack_dir}") == {"success": True}
    unstacked = wait_clients(2)
    if orient == "scroller":
        assert unstacked[id1]["x"] < unstacked[id2]["x"]
    else:
        assert unstacked[id1]["y"] < unstacked[id2]["y"]

    # 4. Focus move brings previously offscreen C1 back inside viewport margins.
    assert call("dispatch", "focusstack,prev") == {"success": True}
    focused = wait_clients(2)
    assert call("get", "focusing-client")["id"] == id1
    if orient == "scroller":
        assert focused[id1]["x"] >= 24
    else:
        assert focused[id1]["y"] >= 24

    # 5. Close C2 -> C1 returns cleanly to single_proportion centered!
    procs[1].terminate()
    procs[1].wait(timeout=2)
    after_close = wait_clients(1)
    if orient == "scroller":
        assert after_close[id1]["width"] == int((mon["width"] - 20) * 0.8)
    else:
        assert after_close[id1]["height"] == int((mon["height"] - 20) * 0.85)

    # 6. Retag C1 to tag 2 and verify clean switch back to tag 1.
    assert call("dispatch", "tag,2") == {"success": True}
    assert call("dispatch", "view,1") == {"success": True}
    assert wait_clients(1)[id1]["is_visible"] is False
finally:
    for p in procs:
        if p.poll() is None:
            p.terminate()
            p.wait(timeout=2)
PY

    kill "$sub_pid" 2>/dev/null || true
    wait "$sub_pid" 2>/dev/null || true
}

verify_scroller_transitions scroller
verify_scroller_transitions vertical_scroller

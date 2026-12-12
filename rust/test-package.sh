#!/usr/bin/env bash
# Verify the installed package independently of the development shell.
set -euo pipefail
package=${1:?pass the absolute path to the installed Mango package}
[[ "$package" == /* ]]
for binary in mango mango-rust mmsg mangonag; do
    test -x "$package/bin/$binary" || { echo "Missing executable $binary" >&2; exit 1; }
done
entry="$package/share/wayland-sessions/mango.desktop"
grep -Fxq 'Exec=mango --native' "$entry"
grep -Fxq 'TryExec=mango' "$entry"
test -s "$package/share/xdg-desktop-portal/mango-portals.conf"
test -s "$package/lib/systemd/user/mango-session.target"
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
for format in conf toml; do
    file="$package/etc/mango/config.$format"
    test -s "$file"
    env -i HOME="$sandbox" XDG_CONFIG_HOME="$sandbox/config" PATH="$package/bin:$PATH" \
        "$package/bin/mango" -p -c "$file"
done
echo "Installed Mango binaries, session files and both configuration formats passed"

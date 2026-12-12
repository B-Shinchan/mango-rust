#!/usr/bin/env bash
# Exercise the exact Nix-generated login scripts without a desktop or user bus.
set -euo pipefail
cd "$(dirname "$0")/.."
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
export sandbox
mkdir "$sandbox/bin"
NIX_REMOTE=dummy:// nix-instantiate --eval --strict --json --expr '
let
  dir = builtins.getEnv "sandbox";
  pkgs = {
    systemd = dir;
    dbus = dir;
    writeShellScript = name: text: "<" + name + ">" + text + "</" + name + ">";
    runCommand = name: attrs: text: text;
  };
in import ./nix/login-session.nix { inherit pkgs; package = dir; }
' > "$sandbox/generated.json"
python3 - <<'PY'
import json,os,pathlib,shutil
d=pathlib.Path(os.environ['sandbox'])
scripts=json.loads((d/'generated.json').read_text())
for name in ['mango-activate','mango-session']:
    start,end=f'<{name}>',f'</{name}>'
    body=scripts.split(start,1)[1].split(end,1)[0]
    path=d/'bin'/name
    path.write_text('#!'+shutil.which('bash')+'\n'+body)
    scripts=scripts.replace(start+body+end,str(path))
PY
cat >"$sandbox/bin/mango" <<'SH'
#!/usr/bin/env bash
set -eu
[[ $1 == --native && $2 == -- && $XDG_SESSION_DESKTOP == mango && $MANGO_MANAGED_SESSION == 1 ]]
[[ -z ${NIRI_SOCKET+x} && -z ${DISPLAY+x} && -z ${WAYLAND_DISPLAY+x} ]]
export WAYLAND_DISPLAY=wayland-test MANGO_INSTANCE_SIGNATURE=test-ipc
"$3"
exit 23
SH
cat >"$sandbox/bin/systemctl" <<'SH'
#!/usr/bin/env bash
echo "$*" >>"$sandbox/events"
if [[ $2 == is-active ]]; then
    if [[ $# == 4 ]]; then exit "${replacement:-3}"; fi
    [[ $* == *"graphical-session.target" ]] || exit 1
    exit "$already_active"
fi
SH
cat >"$sandbox/bin/dbus-update-activation-environment" <<'SH'
#!/usr/bin/env bash
echo "import ${WAYLAND_DISPLAY-} ${MANGO_INSTANCE_SIGNATURE-} $*" >>"$sandbox/events"
SH
chmod +x "$sandbox/bin/"*
export NIRI_SOCKET=host DISPLAY=:99 WAYLAND_DISPLAY=host
export already_active=0
if "$sandbox/bin/mango-session"; then exit 1; fi
[[ $(wc -l <"$sandbox/events") == 1 ]]
export already_active=1
if "$sandbox/bin/mango-session"; then exit 1; fi
[[ $(wc -l <"$sandbox/events") == 2 ]]
: >"$sandbox/events"
export already_active=3
status=0
"$sandbox/bin/mango-session" || status=$?
[[ $status == 23 ]]
mapfile -t events < "$sandbox/events"
[[ ${events[1]} == "import wayland-test test-ipc --systemd "* ]]
[[ ${events[2]} == "--user start mango-session.target" ]]
[[ ${events[4]} == "--user stop mango-session.target" ]]
[[ ${events[5]} == *"WAYLAND_DISPLAY= DISPLAY= MANGO_INSTANCE_SIGNATURE="* ]]
for replacement in 0 1; do
    export replacement
    : >"$sandbox/events"
    status=0
    "$sandbox/bin/mango-session" || status=$?
    [[ $status == 23 && $(wc -l <"$sandbox/events") == 4 ]]
    [[ $(tail -1 "$sandbox/events") == "--user is-active --quiet niri.service" ]]
done
echo 'Login wrapper isolation, activation order, failure status and cleanup passed'

# Display-manager entry only. Direct and nested launches must never update
# the user's shared systemd activation environment.
{ pkgs, package }:
let
  systemctl = "${pkgs.systemd}/bin/systemctl";
  activate = pkgs.writeShellScript "mango-activate" ''
    set -eu
    : "''${WAYLAND_DISPLAY:?}" "''${MANGO_INSTANCE_SIGNATURE:?}"
    export DISPLAY="''${DISPLAY-}"
    ${pkgs.dbus}/bin/dbus-update-activation-environment --systemd \
      WAYLAND_DISPLAY DISPLAY MANGO_INSTANCE_SIGNATURE \
      XDG_CURRENT_DESKTOP XDG_SESSION_DESKTOP XDG_SESSION_TYPE
    ${systemctl} --user start mango-session.target
  '';
  login = pkgs.writeShellScript "mango-session" ''
    set -eu
    if ${systemctl} --user is-active --quiet niri.service mango-session.target; then
      echo 'Another session owns the user activation environment' >&2
      exit 1
    fi
    unset NIRI_SOCKET WAYLAND_DISPLAY WAYLAND_SOCKET DISPLAY MANGO_INSTANCE_SIGNATURE
    export MANGO_MANAGED_SESSION=1 XDG_CURRENT_DESKTOP=mango XDG_SESSION_DESKTOP=mango XDG_SESSION_TYPE=wayland
    cleanup() {
      ${systemctl} --user stop mango-session.target || true
      ${pkgs.dbus}/bin/dbus-update-activation-environment --systemd \
        WAYLAND_DISPLAY= DISPLAY= MANGO_INSTANCE_SIGNATURE= \
        XDG_CURRENT_DESKTOP= XDG_SESSION_DESKTOP= XDG_SESSION_TYPE= || true
    }
    trap cleanup EXIT
    ${package}/bin/mango --native -- ${activate}
  '';
in
pkgs.runCommand "mango-login" { passthru.providedSessions = [ "mango" ]; } ''
  install -Dm644 ${package}/share/wayland-sessions/mango.desktop "$out/share/wayland-sessions/mango.desktop"
  substituteInPlace "$out/share/wayland-sessions/mango.desktop" \
    --replace-fail 'Exec=mango --native' 'Exec=${login}' \
    --replace-fail 'TryExec=mango' 'TryExec=${login}'
''

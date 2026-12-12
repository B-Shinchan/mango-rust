{
  pkgs ? import <nixpkgs> { },
}:

pkgs.mkShell {
  nativeBuildInputs = with pkgs; [
    cargo
    clippy
    dbus
    pkg-config
    python3
    rustc
    rustfmt
    wayland-utils
    weston
    xauth
    xterm
    xvfb-run
    xwayland
  ];

  buildInputs = with pkgs; [
    cairo
    dbus
    glib
    libdrm
    libgbm
    libglvnd
    libinput
    libxkbcommon
    mesa
    pango
    pixman
    seatd
    udev
    wayland
    wayland-protocols
  ];

  __EGL_VENDOR_LIBRARY_DIRS = "${pkgs.mesa}/share/glvnd/egl_vendor.d";

  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (
    with pkgs;
    [
      cairo
      dbus
      glib
      libdrm
      libgbm
      libglvnd
      libinput
      libx11
      libxcb
      libxcursor
      libxi
      libxkbcommon
      libxrandr
      libxtst
      mesa
      pango
      pixman
      seatd
      udev
      wayland
    ]
  );
}

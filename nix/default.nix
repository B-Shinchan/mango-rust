{
  lib,
  rustPlatform,
  pkg-config,
  makeWrapper,
  cairo,
  dbus,
  glib,
  libdrm,
  libgbm,
  libglvnd,
  libinput,
  libx11,
  libxcb,
  libxcursor,
  libxi,
  libxkbcommon,
  libxrandr,
  mesa,
  pango,
  pixman,
  seatd,
  udev,
  wayland,
  wayland-protocols,
  xwayland,
  enableXWayland ? true,
}:
let
  manifest = (lib.importTOML ../Cargo.toml).package;

  runtimeLibs = [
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
    mesa
    pango
    pixman
    seatd
    udev
    wayland
  ];
in
rustPlatform.buildRustPackage {
  pname = "mango";
  version = manifest.version;

  src = lib.cleanSourceWith {
    src = ../.;
    filter =
      path: type:
      let
        base = baseNameOf (toString path);
      in
      (lib.cleanSourceFilter path type) && base != "build" && base != "result" && base != "target";
    name = "source";
  };

  cargoLock.lockFile = ../Cargo.lock;

  buildNoDefaultFeatures = !enableXWayland;
  buildFeatures = lib.optionals enableXWayland [ "xwayland" ];
  cargoBuildFlags = [ "--locked" ];
  cargoTestFlags = [ "--locked" ];

  preCheck = ''
    export LD_LIBRARY_PATH="${lib.makeLibraryPath [ wayland ]}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  '';

  nativeBuildInputs = [
    makeWrapper
    pkg-config
  ];

  buildInputs = [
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
  ]
  ++ lib.optionals enableXWayland [
    xwayland
  ];

  postInstall = ''
    install -Dm644 assets/mango.desktop $out/share/wayland-sessions/mango.desktop
    install -Dm644 assets/mango-portals.conf $out/share/xdg-desktop-portal/mango-portals.conf
    install -Dm644 assets/mango-session.target $out/lib/systemd/user/mango-session.target
    install -Dm644 assets/config.conf $out/etc/mango/config.conf
    install -Dm644 assets/config.toml $out/etc/mango/config.toml
    install -Dm644 assets/mango.svg $out/share/icons/hicolor/scalable/apps/mango.svg

    install -d $out/share/man/man1
    sed 's/@VERSION@/${manifest.version}/g' mmsg/mmsg.1.in > $out/share/man/man1/mmsg.1
    sed 's/@VERSION@/${manifest.version}/g' mangonag/mangonag.1.in > $out/share/man/man1/mangonag.1
  '';

  postFixup = ''
    patchelf --add-rpath "${lib.makeLibraryPath [ wayland ]}" "$out/bin/mangonag"
    for bin in mango mango-rust; do
      if [ -x "$out/bin/$bin" ]; then
        patchelf --add-rpath "${lib.makeLibraryPath runtimeLibs}" "$out/bin/$bin"
        wrapProgram "$out/bin/$bin" \
          --set-default __EGL_VENDOR_LIBRARY_DIRS "${mesa}/share/glvnd/egl_vendor.d" \
          ${lib.optionalString enableXWayland ''--prefix PATH : "${lib.makeBinPath [ xwayland ]}"''}
      fi
    done
  '';

  passthru = {
    providedSessions = [ "mango" ];
    inherit runtimeLibs;
  };

  meta = {
    mainProgram = "mango";
    description = manifest.description;
    homepage = manifest.repository;
    license = lib.licenses.gpl3Plus;
    maintainers = [ ];
    platforms = lib.platforms.linux;
  };
}

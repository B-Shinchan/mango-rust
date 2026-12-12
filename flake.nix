{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-parts.url = "github:hercules-ci/flake-parts";
  };

  outputs =
    {
      self,
      flake-parts,
      ...
    }@inputs:
    flake-parts.lib.mkFlake { inherit inputs; } {
      imports = [
        inputs.flake-parts.flakeModules.easyOverlay
      ];

      flake = {
        hmModules.mango = import ./nix/hm-modules.nix self;
        nixosModules.mango = import ./nix/nixos-modules.nix self;
      };

      perSystem =
        {
          config,
          pkgs,
          ...
        }:
        let
          inherit (pkgs) callPackage;
          mango = callPackage ./nix { };
          shellOverride = old: {
            nativeBuildInputs =
              (old.nativeBuildInputs or [ ])
              ++ (with pkgs; [
                clippy
                dbus
                python3
                rustfmt
                wayland-utils
                weston
                xauth
                xterm
                xvfb-run
                xwayland
              ]);
            shellHook = (old.shellHook or "") + ''
              export LD_LIBRARY_PATH="${
                pkgs.lib.makeLibraryPath (mango.runtimeLibs ++ [ pkgs.libxtst ])
              }''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
              export __EGL_VENDOR_LIBRARY_DIRS="''${__EGL_VENDOR_LIBRARY_DIRS:-${pkgs.mesa}/share/glvnd/egl_vendor.d}"
            '';
          };
        in
        {
          packages.default = mango;
          overlayAttrs = {
            inherit (config.packages) mango;
          };
          packages = {
            inherit mango;
            hm-options-json = pkgs.callPackage (import ./nix/generate-options.nix self) {
              module = ./nix/hm-modules.nix;
              optionPrefix = "wayland.windowManager.mango.";
            };
            nixos-options-json = pkgs.callPackage (import ./nix/generate-options.nix self) {
              module = ./nix/nixos-modules.nix;
              optionPrefix = "programs.mango.";
            };
          };
          devShells.default = mango.overrideAttrs shellOverride;
          formatter = pkgs.nixfmt;
        };
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
    };
}

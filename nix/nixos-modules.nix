self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.mango;
in
{
  disabledModules = [ "programs/wayland/mango.nix" ];

  options = {
    programs.mango = {
      enable = lib.mkEnableOption "mango, a wayland compositor based on dwl";
      addLoginEntry = lib.mkOption {
        type = lib.types.bool;
        default = true;
        description = "Whether to add a login entry to the display manager for mango. Only has effect if a display manager is configured (e.g. SDDM, GDM via `services.displayManager`).";
      };
      manageSession = lib.mkEnableOption "importing the Mango login environment and managing mango-session.target";
      package = lib.mkOption {
        type = lib.types.package;
        default = pkgs.callPackage ./. { };
        defaultText = lib.literalMD "Mango Rust built with the host package set";
        description = "The mango package to use";
      };
    };
  };

  config = lib.mkIf cfg.enable {
    environment.systemPackages = [
      cfg.package
    ];

    # The Rust resolver searches /etc/mango after per-user configuration.
    environment.etc."mango/config.conf".source = lib.mkDefault "${cfg.package}/etc/mango/config.conf";
    systemd.packages = lib.optional cfg.manageSession cfg.package;
    xdg.portal = {
      enable = lib.mkDefault true;

      config = {
        mango = {
          default = [
            "gtk"
          ];
          # except those
          "org.freedesktop.impl.portal.Secret" = [ "gnome-keyring" ];
          "org.freedesktop.impl.portal.ScreenCast" = [ "wlr" ];
          "org.freedesktop.impl.portal.Screenshot" = [ "wlr" ];

          # wlr does not have this interface
          "org.freedesktop.impl.portal.Inhibit" = [ ];
        };
      };
      extraPortals = with pkgs; [
        xdg-desktop-portal-wlr
        xdg-desktop-portal-gtk
      ];

      wlr.enable = lib.mkDefault true;

      configPackages = [ cfg.package ];
    };

    security.polkit.enable = lib.mkDefault true;

    programs.xwayland.enable = lib.mkDefault true;

    services = {
      displayManager.sessionPackages = lib.mkIf cfg.addLoginEntry [
        (
          if cfg.manageSession then
            import ./login-session.nix {
              inherit pkgs;
              package = cfg.package;
            }
          else
            cfg.package
        )
      ];

      graphical-desktop.enable = lib.mkDefault true;
    };
  };
}

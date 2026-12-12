---
title: Installation
description: Install mangowm on AerynOS, Arch, Fedora, Gentoo, Guix System, NixOS, PikaOS, or build from source.
---

For Mango Rust, use the [NixOS guide](#nixos) or the [Cargo instructions in the README](../README.md#build-and-try-it). The other distribution packages and the Meson instructions on this page describe upstream Mango.

## Package Installation

mangowm is available as a pre-built package on several distributions. Choose your distribution below.

---

### AerynOS

mangowm is available in the **AerynOS package repository**.

You can install it using the `moss` package manager:

```bash
sudo moss install mangowm
```
* The Default config will be located at `/usr/share/defaults/mango`.

---

### Arch Linux

mangowm is available in the **Arch Package repository** and the **Arch User Repository (AUR)**.

You can install it using the `pacman` package manager:

```bash
sudo pacman -S mangowm
```

You can also install it using an AUR helper like `yay` or `paru`:

```bash
yay -S mangowm-git
```

> **Tip:** This package pulls the latest git version, ensuring you have the newest features and fixes.

---

### Fedora

The package is in the third-party **Terra repository**. First, add the Terra Repository.

> **Warning:** Both commands require root privileges. Use `sudo` if needed.

```bash
dnf install --nogpgcheck --repofrompath 'terra,https://repos.fyralabs.com/terra$releasever' terra-release
```

Then, install the package:

```bash
dnf install mangowm
```

---

### Gentoo

The package is hosted in the community-maintained **GURU** repository.

1. **Add the GURU repository**

   ```bash
   emerge --ask --verbose eselect-repository
   eselect repository enable guru
   emerge --sync guru
   ```

2. **Unmask packages**
   Add the required packages to your `package.accept_keywords` file:
   - `gui-libs/scenefx`
   - `gui-wm/mangowm`

3. **Install mango**
   ```bash
   emerge --ask --verbose gui-wm/mangowm
   ```

---

### Guix System

The package definition is described in the source repository.

1. **Add mango channel**
   Add to `$HOME/.config/guix/channels.scm`:

   ```scheme
   (cons (channel
           (name 'mangowm)
           (url "https://github.com/mangowm/mango.git")
           (branch "main"))
         %default-channels)
   ```

2. **Install**
   After running `guix pull`, you can install mangowm:

   ```bash
   guix install mangowm
   ```

   Or add it to your system configuration using the mangowm module:

   ```scheme
   (use-modules (mangowm))

   (packages (cons*
               mangowm-git
               ... ;; Other packages
               %base-packages))
   ```

> **Tip:** For more information, see the [Guix System documentation](https://guix.gnu.org/manual/devel/en/html_node/Channels.html).

---

### NixOS

Mango Rust is experimental. Start with a nested window on your existing desktop. Native display, input, and session recovery need a separate hardware test. Secure locking, screenshots, and screencasting from Mango are pending. See the [port inventory](port-inventory.md) for the current status.

#### Build and run a nested test

From a checkout of the revision you want to test, run these commands in a Bash terminal inside your existing graphical session. The flake provides the package and development tools. This test uses an explicit config in a temporary directory.

```bash
mango_package=$(nix build --no-link --print-out-paths .#default) &&
  mango_test_dir=$(mktemp -d)
```

The example uses Kitty. If you use a different terminal, replace `kitty` in the binding and startup command. Check that the terminal resolves before launching.

```bash
cat >"${mango_test_dir:?Create the temporary directory first}/config.conf" <<'EOF'
bind=ALT,Return,spawn,kitty
bind=ALT,q,killclient
bind=ALT+SHIFT,q,quit
bind=CTRL,1,view,1
bind=CTRL,2,view,2
bind=ALT,f,togglefloating
bind=ALT,j,movewin,+10,+0
EOF

command -v kitty &&
  "$mango_package/bin/mango" -p -c "$mango_test_dir/config.conf" &&
  "$mango_package/bin/mango" --nested -c "$mango_test_dir/config.conf" -- kitty
```

Inside Mango, use **Alt+Enter** to open another terminal and **Alt+Shift+Q** to exit. Check that keyboard and pointer input work, both terminals can open, and the compositor exits cleanly. For development and the packaged smoke test, run:

```bash
bash rust/test-package.sh "$mango_package"
bash rust/test-login-session.sh
nix develop -c cargo test --locked
nix develop -c env -u WAYLAND_DISPLAY LIBGL_ALWAYS_SOFTWARE=1 \
  MANGO_EXPECT_XWAYLAND=1 xvfb-run -a bash rust/smoke-test.sh \
  "$mango_package/bin/mango" "$mango_package/bin/mmsg"
```

On a Wayland host, you can also exercise the same script with the real host display:

```bash
nix develop -c env MANGO_EXPECT_XWAYLAND=1 bash rust/smoke-test.sh \
  "$mango_package/bin/mango" "$mango_package/bin/mmsg"
```

#### Test native hardware from a spare virtual terminal

Record the current desktop's virtual terminal with `loginctl show-session "$XDG_SESSION_ID" -p VTNr`. Choose a separate, available virtual terminal and log in as your normal user. Keep the original session available so you can return to it with **Ctrl+Alt+F-number**, using its recorded terminal number.

Use the absolute paths from the nested test. The variables from your graphical terminal will need to be set again in your new login shell.

```bash
"$mango_package/bin/mango" -d --native -c "$mango_test_dir/config.conf" -- kitty \
  >"$mango_test_dir/native.log" 2>&1
```

Verify scanout, pointer and keyboard input, opening and reopening the terminal, connecting to the network from an app, and the quit shortcut. **Alt+F** floats the terminal and holding **Alt+J** moves it repeatedly. Switch back to the original desktop, release the keys, and return to Mango to check that the move has stopped. Check output reconnection if you have a display you can safely unplug. Keep the log with the revision you tested.

#### Add a secondary login session

Use a secondary session after the native test passes and you have verified the desktop features you need, including locking and capture if required. Keep the existing compositor installed and the existing default session and autologin settings in place.

Add the Rust flake to your existing system configuration. Substitute a verified published commit for `<verified-commit>`, and keep the corresponding `flake.lock` with the system configuration. Your host's `nixpkgs` input can stay on its existing pin.

```nix
inputs.mango-rust.url = "github:B-Shinchan/mangowm-rust/<verified-commit>";
```

For a local build-only candidate, use a reviewed commit on main. This input path is specific to the machine. [Nix flake references](https://nix.dev/manual/nix/2.35/command-ref/new-cli/nix3-flake.html)

```nix
inputs.mango-rust.url = "git+file:///absolute/path/to/mangowm-rust?ref=main&rev=<verified-commit>";
```

Both modules build Mango with the package set supplied by their host. Use Home Manager's `useGlobalPkgs` when sharing the NixOS package set. Overriding the package with a standalone flake output can mix an older glibc with newer Mesa drivers in `/run/opengl-driver`. Check EGL loader errors before assuming the GPU is missing. For build-only staging set `addLoginEntry = false;` and keep the current default session.

Add `inputs.mango-rust.nixosModules.mango` to your host's module list and enable its session entry:

```nix
programs.mango = {
  enable = true;
  addLoginEntry = true;
  manageSession = true;
};
```

With `manageSession = true`, the login wrapper exports the Mango socket and desktop variables to D-Bus and the user service manager, starts `mango-session.target` and stops it on exit. Attach desktop services with both `wantedBy` and `partOf` set to `[ "mango-session.target" ]`. Avoid ordering a wanted service after that same target. When using this wrapper, set Home Manager’s `wayland.windowManager.mango.systemd.enable = false` to give the wrapper sole responsibility for session activation.

The module supplies a fallback `/etc/mango/config.conf`. Install `foot` and `rofi` for its terminal and launcher bindings or configure the corresponding shortcuts for your own programs. The login wrapper alone does not install a shell. Verify your panel and terminal commands before selecting this session.

Keep one provider of the `mango.desktop` session entry. With Dux Greeter, the existing compositor can continue hosting the greeter. Select **Mango Rust** after logging out and returning to the login screen. The lock screen resumes your existing session. [Dux Greeter on NixOS](https://duxlabs.dev/docs/dms-greeter/nixos)

For Dux Shell startup and shortcut mappings, see [Dux Shell in a Mango session](#dux-shell-in-a-mango-session).

Build first, then test the generation from a terminal you can still reach if the greeter restarts. Replace `<host>` with your NixOS configuration name.

```bash
nixos-rebuild build --flake '/etc/nixos#<host>'
sudo nixos-rebuild test --flake '/etc/nixos#<host>'
```

The `test` activation leaves the previous boot default available. After logging in, unlocking, and logging out successfully, use `sudo nixos-rebuild switch --flake '/etc/nixos#<host>'` to make the tested configuration persistent. If a subsequent switch causes trouble, select the previous generation from the boot menu. [NixOS manual on changing the configuration](https://nixos.org/manual/nixos/stable/#sec-changing-config)

#### Dux Shell in a Mango session

Reuse the installed `dms` package and your Dux Shell preferences. Use Mango's `config.conf` or `config.toml` for compositor settings and bindings. A niri-specific `dms.service` starts Dux only in niri. To start Dux when Mango runs as a standalone session, add this to that session's Mango config after the native preflight passes. Use one startup method for each session. [Dux process management](https://duxlabs.dev/docs/dms/cli-process-management)

```ini
env=XDG_CURRENT_DESKTOP,mango
env=XDG_SESSION_DESKTOP,mango
env=XDG_SESSION_TYPE,wayland
exec_once=env -u NIRI_SOCKET dms run
bindn=SUPER,t,spawn,kitty
bindn=SUPER,space,spawn,dms ipc call spotlight toggle
bindn=SUPER+SHIFT,e,quit
```

Validate the config with `mango -p -c /path/to/config.conf`. Use the base nested test while niri is running. For the Dux Shell test, log out of niri, then check the panel, launcher, clipboard history, and media keys in the standalone Mango session. The niri workspace editor and overview, Mango session locking, screen capture, and live Dux output profile switching require separate compatibility checks. [Dux compositor setup](https://duxlabs.dev/docs/dms/compositors)

---

### PikaOS

mangowm is available in the **PikaOS package repository**.

You can install it using the `pikman` package manager:

```bash
pikman install mangowm
```

---

### Void Linux

MangoWM is available as `mangowc` in the standard **Void Repository**.

You can install it using the `xbps` package manager:

```bash
xbps-install mangowc
```

---

## Building from Source

If your distribution isn't listed above, or you want the latest unreleased changes, you can build mangowm from source.

> **Info:** Ensure the following dependencies are installed before proceeding:
>
> - `wayland`
> - `wayland-protocols`
> - `libinput`
> - `libdrm`
> - `libxkbcommon`
> - `pixman`
> - `libdisplay-info`
> - `libliftoff`
> - `hwdata`
> - `seatd`
> - `pcre2`
> - `pango`
> - `cjson`
> - `xorg-xwayland`
> - `libxcb`

You will need to build `wlroots` and `scenefx` manually as well.

1. **Build wlroots**
   Clone and install the specific version required (check README for latest version).

   ```bash
   git clone -b 0.20.2 https://gitlab.freedesktop.org/wlroots/wlroots.git
   cd wlroots
   meson setup build -Dprefix=/usr
   sudo ninja -C build install
   ```

2. **Build scenefx**
   This library handles the visual effects.

   ```bash
   git clone -b 0.5 https://github.com/wlrfx/scenefx.git
   cd scenefx
   meson setup build -Dprefix=/usr
   sudo ninja -C build install
   ```

3. **Build mangowm**
   Finally, compile the compositor itself.
   ```bash
   git clone https://github.com/mangowm/mango.git
   cd mango
   meson setup build -Dprefix=/usr
   sudo ninja -C build install
   ```

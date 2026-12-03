<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/art/hero-dark.svg">
  <img alt="papershell: one desktop drawn half in the light Paper theme and half in the dark Ink theme" src="docs/art/hero-light.svg">
</picture>

</div>

**papershell** is a desktop shell for [bspwm](https://github.com/baskerville/bspwm): a bar, a launcher, a dashboard, a wallpaper picker, a password prompt and a settings app. They share one look: hairlines instead of shadows, square corners, small tracked labels and calm colour.

There are two themes, **Paper** (light) and **Ink** (dark). One switch changes the shell, your terminals, the window borders, GTK apps and everything that follows the system theme, without restarting anything.

> [!NOTE]
> A personal project, built for one Arch desktop with two monitors and an NVIDIA card. It works well there. Expect rough edges elsewhere.

<br>

## 一 &nbsp; The bar

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/art/bar-dark.svg">
  <img alt="The bar: workspaces, volume, theme switch, date and time, session" src="docs/art/bar-light.svg">
</picture>

- **Workspaces** with any labels you like, numbered per monitor or across all of them.
- **Dragging:** Super + left drag lifts a tiled window out of the layout; let go, it's tiled where you dropped it. For picom, see [picom and dragging](docs/dragging.md).
- **Audio:** scroll to change the volume; click for outputs, inputs and every app's own volume.
- **Network:** the connection at a glance; click for Wi-Fi networks, right-click to switch Wi-Fi off and on. Hotspot, VPN switches and QR codes for sharing. Needs NetworkManager (and dnsmasq for the hotspot).
- **Bluetooth:** devices with their battery; click to connect, pair and forget, right-click to switch it off and on. Needs BlueZ. **[Network and Bluetooth →](docs/connections.md)**
- **Session:** lock, suspend, log out, reboot, shut down. Anything you can't undo asks twice.
- Fullscreen apps cover the bar.

## 二 &nbsp; Launcher and password prompt

<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/art/launcher-dark.svg">
  <img alt="The launcher with results for “pa”" src="docs/art/launcher-light.svg" width="49%">
</picture>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/art/prompt-dark.svg">
  <img alt="The password prompt" src="docs/art/prompt-light.svg" width="49%">
</picture>
</p>

**Launcher:** apps, open windows, files with a preview, commands, web shortcuts, and a calculator that knows units. It learns what you pick, and `Ctrl+K` shows everything else you can do with a result. Pin apps, files, commands and web shortcuts to the bar at the bottom with `Ctrl+D`; `Alt+1` to `Alt+0` open them.

**Password prompt:** a polkit agent, so apps that need admin rights can ask for them. It holds the keyboard while it's open, so your password can't land in another window. What you type goes straight to polkit's own helper and is never stored.

## 三 &nbsp; Dashboard

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/art/dashboard-dark.svg">
  <img alt="The dashboard: now playing, CPU, GPU, memory and network" src="docs/art/dashboard-light.svg">
</picture>

What's playing, with an accent taken from the cover, next to live CPU, GPU, memory and network graphs. `Space` plays and pauses, `←` `→` skip.

## 四 &nbsp; Notifications

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/art/notifications-dark.svg">
  <img alt="The notification hub on the left and popups on the right" src="docs/art/notifications-light.svg">
</picture>

The bell on the left of the bar opens the **hub**: everything that arrived, grouped by app. **Popups** queue instead of filling the screen, update in place, wait while the pointer is on them, and never take the keyboard focus. Fullscreen apps and **Do not disturb** keep them in the hub; critical ones always show.

It's the standard notification service, so every app and `notify-send` just work. For your own, there's a command made for scripts and testing:

```bash
papershell notify "Build finished" "All tests passed" --action open=Open --wait
papershell notify test all
```

**[Making and testing notifications →](docs/notifications.md)**

## 五 &nbsp; Settings

<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-workspaces-dark.png">
  <img alt="Settings: workspaces" src="docs/screenshots/settings-workspaces-light.png" width="49%">
</picture>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/settings-launcher-dark.png">
  <img alt="Settings: launcher" src="docs/screenshots/settings-launcher-light.png" width="49%">
</picture>
</p>

A separate, ordinary window that you can tile next to whatever you're changing. Changes apply at once. It edits the same `config.toml` you can edit by hand and **keeps your comments**. If the file has a mistake, it shows you where instead of overwriting it.

While a PlayStation 5 controller is connected, there's also **Input → Controller**: a live drawing of it that shows its light and everything you press, with polling rate, light bar (any color, or a rainbow), player lights, vibration and adaptive triggers. Changing the polling rate (250 Hz to 8 kHz, over USB) needs the kernel module [usb_oc](https://github.com/p0358/usb_oc-dkms); the rest works without root.

## 六 &nbsp; Two palettes

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/art/palette-dark.svg">
  <img alt="The palette of the current theme" src="docs/art/palette-light.svg">
</picture>

Each theme remembers its own wallpaper for every monitor. The wallpaper picker measures how bright each picture is and tags it LIGHT or DARK.

<br>

## Install

### 1. What you need

| | |
| --- | --- |
| **To build** | Rust (edition 2024), GTK 4.20 or newer |
| **To run** | X11, `bspwm`, `bspc`, `pactl` (PulseAudio or PipeWire), `gsettings` |
| **Fonts** | Inter, JetBrains Mono Nerd Font, Noto Sans CJK |
| **Recommended** | `sxhkd` for hotkeys, `picom` for compositing, `kitty` |
| **Optional** | `thunar` with `gvfs` and `tumbler` (files, drawn in the theme), `i3lock-color` (themed lock screen), `nvidia-smi` (GPU card), `curl` (album covers), `polkit` |

### 2. Build

```bash
git clone https://github.com/Melwiin/papershell.git
cd papershell
cargo build --release
ln -s "$PWD/target/release/papershell" "$PWD/target/release/papershell-settings" ~/.local/bin/
```

### 3. Start it with bspwm

In `~/.config/bspwm/bspwmrc`:

```bash
papershell workspaces     # create the desktops from the config
pgrep -x papershell > /dev/null || papershell >> "$XDG_RUNTIME_DIR/papershell.log" 2>&1 &
```

In `~/.config/sxhkd/sxhkdrc`:

```
super + space
	papershell launcher
super + d
	papershell dashboard
super + n
	papershell notifications
super + e
	thunar
super + ctrl + t
	papershell theme toggle
super + ctrl + w
	papershell wallpaper
super + {_,shift + }{1-9}
	papershell {workspace,send} {1-9}
```

### 4. Let other apps follow the theme

Most apps ask the desktop portal whether it's light or dark. Under a plain `startx` session it needs two things:

- In `~/.xinitrc`, before `exec bspwm`:

  ```bash
  dbus-update-activation-environment --systemd DISPLAY XAUTHORITY
  ```

- `xdg-desktop-portal-gtk` installed, and this in `~/.config/xdg-desktop-portal/portals.conf`:

  ```ini
  [preferred]
  default=gtk
  ```

For kitty, add `include theme.conf` to `kitty.conf`.

papershell writes a GTK theme and an icon theme for Paper and for Ink (`papershell-paper` and `papershell-ink` in `~/.local/share/themes` and `~/.local/share/icons`) and switches them along. Thunar, its folders and the icons of files and drives are drawn in the style; other GTK apps keep Adwaita. Spotify follows too, through spicetify: see [spotify/README.md](spotify/README.md). To open folders in Thunar:

```bash
xdg-mime default thunar.desktop inode/directory
```

> [!IMPORTANT]
> Switching themes **overwrites** `~/.config/gtk-3.0/settings.ini`, `~/.config/gtk-4.0/settings.ini` and `~/.config/kitty/theme.conf`. It also sets bspwm's border colours and the GNOME `color-scheme`, `gtk-theme` and `icon-theme` preferences. papershell acts as the XSETTINGS manager and polkit agent, so don't run others next to it.

<br>

## Commands

| Command | |
| --- | --- |
| `papershell` | start the shell |
| `papershell theme [toggle\|paper\|ink]` | switch the whole desktop |
| `papershell launcher` · `dashboard` · `wallpaper` | open or close |
| `papershell panel audio\|network\|bluetooth\|power` | open or close a panel |
| `papershell workspace N` · `send N` | go to workspace N, or send the window there |
| `papershell wallpaper set FILE [--theme paper\|ink] [--monitor NAME]` | set a wallpaper |
| `papershell settings [PAGE]` | open settings |
| `papershell notify TITLE [BODY] …` · `notify test` | make a notification, or try examples ([more](docs/notifications.md)) |
| `papershell notifications` · `notifications dnd toggle` | open the hub, or switch Do not disturb |
| `papershell network` · `bluetooth` | open or close the panel; `status`, `list`, `connect NAME`, … ([more](docs/connections.md)) |
| `papershell displays` · `displays plan` | what's connected, and how papershell would arrange it (only prints) |
| `papershell restart` · `quit` | restart in place, or stop |

Settings live in `~/.config/papershell/config.toml`. The file is created with comments on first start, and saving it applies it.

<br>

## How it fits together

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/art/architecture-dark.svg">
  <img alt="Architecture: the settings app writes config.toml, the shell applies it; both share papershell-core" src="docs/art/architecture-light.svg">
</picture>

```
crates/core       config, palette and stylesheet, saved state, wallpaper index
crates/shell      the shell: one process, no toolkit other than GTK
crates/settings   the settings app
crates/greeter    the login screen
crates/drives     mounts the chosen drives at startup
plymouth          the boot splash
login             setting up the login screen
storage           setting up drives at startup
docs/art          these pictures, drawn by generate.py from the palette in theme.rs
```

**Working on it** is quick: saving a stylesheet restyles the running shell, and a release build replaces it in place, after checking that the new binary starts.

```bash
cargo test
```

The settings app also has a test that clicks through every control against a throwaway config. It needs a display:

```bash
d=$(mktemp -d); XDG_CONFIG_HOME=$d XDG_STATE_HOME=$d cargo test -p papershell-settings -- --ignored
```

<br>

<div align="center">
<sub>The pictures above are drawings with made-up content; the settings windows are real screenshots.</sub>
</div>

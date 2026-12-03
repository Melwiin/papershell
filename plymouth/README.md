# Boot splash

papershell's card, while the computer starts, stops, restarts and updates. For Plymouth, in Ink and Paper.

| | |
| --- | --- |
| 起 | starting; the cells fill with the progress |
| 休 · 再 | shutting down · restarting |
| 新 | updating |
| 鍵 | a password is needed (encrypted disks) |

## Installing

Any system with Plymouth: copy `themes/papershell-ink` to `/usr/share/plymouth/themes`, then `plymouth-set-default-theme -R papershell-ink`.

With systemd-boot, dracut and kernel-install (EndeavourOS), all of it:

```sh
sudo pacman -S plymouth
sudo ./install            # or: sudo ./install paper
```

It keeps what it changes, checks the new boot images, and takes everything back if something is missing. The **fallback** boot entry gets its own kernel options (`/etc/kernel/cmdline_fb`) and starts without the splash. `sudo ./uninstall` undoes it.

Escape shows the boot messages behind the splash.

## Changing it

`papershell.script` is the layout and the animation. `generate.py` takes the colors from `crates/core/src/theme.rs`, draws the pictures and writes `themes/`.

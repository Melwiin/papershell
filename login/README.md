# Login screen

Goes on where the [boot splash](../plymouth) ends: the same card, with a field for the password. `crates/greeter` draws it; LightDM does the logging in.

```sh
cargo build --release
sudo pacman -S lightdm
sudo login/install        # undo: sudo login/uninstall
```

- **Session:** `~/.xinitrc`, as with `startx`; without one, bspwm.
- **Ink or Paper:** as the splash (`plymouth/install ink|paper`).
- **Keys:** Enter logs in, Escape empties the field, ↑ ↓ choose the user if there are several.
- **The way back:** the *fallback* boot entry starts with the text login, and Ctrl+Alt+F2 opens one. If LightDM fails, the text login appears by itself.

`install` undoes itself if anything goes wrong. It replaces LightDM's unit with one that takes over from Plymouth, and lets LightDM use the splash's console.

## Fewer black screens

Every change of a screen's mode makes the monitor go black for a moment. X starts NVIDIA's screens with their default (often 60 Hz); if your desktop then sets 144 Hz, they go black again after logging in. `login/displays --write` lets X start with the layout you have right now, so nothing is left to change. It refuses turned or scaled screens, and modes the driver hasn't used before. `login/displays --undo` takes it back.

To look at it in a window (the password is `paper`): `papershell-greeter --preview`

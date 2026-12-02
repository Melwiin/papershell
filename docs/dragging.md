# Dragging windows

Hold Super (bspwm's `pointer_modifier`) and drag a window with the left button.

- **Tiled windows** are lifted out of the layout, a little smaller, and the others close up. Let go and the window is tiled again beside the one under the pointer: left or right of a wide one, above or below a tall one, in the half the pointer is in.
- **Floating windows** just move, and stay floating.
- **Fullscreen windows** stay where they are.

It works across screens. To go back to bspwm's own drag (tiled windows swap places), turn it off in Settings → Workspaces, or in `config.toml`:

```toml
[windows]
drag = false
```

## picom

If picom animates geometry changes, it would animate every step of a drag. While a window is held it has the property `_PAPERSHELL_HELD`, so a rule can leave it alone; let go, it glides into place as usual.

```
rules: (
  {
    match = "_PAPERSHELL_HELD@";
    animations = (
      { triggers = [ "geometry" ]; offset-x = 0; }
    );
  }
);
```

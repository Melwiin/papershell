# Spotify in Paper and Ink

Through [spicetify](https://spicetify.app), with a theme made from papershell's palette. Switching
the theme switches Spotify along while it runs.

```bash
yay -S spicetify-cli                # needs nodejs to build
spicetify                           # writes its configuration
spicetify config current_theme papershell inject_theme_js 1
papershell theme toggle             # writes the theme (and again, to go back)
sudo spotify/install                # write access for you, and a pacman hook
spicetify backup apply
```

`spotify/install` gives your user, and nobody else, write access to `/opt/spotify`: spicetify
replaces the folder `Apps` in it. Programs you run could then change Spotify as well. The hook puts
the theme back when an update has replaced it; if that fails, Spotify keeps its own look.

spicetify changes Spotify's client, which Spotify does not support. `spicetify restore` undoes it,
`sudo spotify/uninstall` removes the hook.

The theme goes by Spotify's color tokens, test ids and landmarks, not by its class names: those
change with every release. Files: `crates/core/src/desktop/spotify.{rs,css,js}`.

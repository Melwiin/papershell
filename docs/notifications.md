# Making and testing notifications

papershell is the desktop's notification service (`org.freedesktop.Notifications` 1.2). Anything that speaks that protocol works: every app, `notify-send`, libnotify, or a D-Bus call. `papershell notify` is the same thing made comfortable.

Another notification daemon (dunst, mako, …) can't run at the same time.

## From a terminal or script

```bash
papershell notify "Title" "Text"
```

| Option | |
| --- | --- |
| `-a`, `--app NAME` | who it's from; the hub groups by it. The app's icon is found by name |
| `-i`, `--icon NAME\|FILE` | an icon from the theme, or a picture file |
| `--image FILE` | a picture. Wide ones are shown large, others as the icon |
| `-u`, `--urgency low\|normal\|critical` | critical ones are red, stay, and always show |
| `-p`, `--progress 0–100` | a meter |
| `-A`, `--action ID=LABEL` | a button; repeat for more. The id `default` is a click on the card |
| `-t`, `--seconds N` | how long the popup stays; `0`: until dismissed |
| `--tag TAG` | replaces the earlier one with the same app and tag |
| `--replace ID` | replaces that one |
| `--transient` | a popup only, not kept in the hub |
| `--resident` | stays after an action |
| `-w`, `--wait` | waits until it's gone and prints the chosen action |

It prints the notification's id. The text may contain `<b>`, `<i>`, `<u>` and `<a href="https://…">`; everything else is shown as it is.

**Ask something:**

```bash
case $(papershell notify "Update?" "12 packages" -A yes=Update -A no=Later --wait | tail -n 1) in
  yes) kitty -e sudo pacman -Syu ;;
esac
```

**Show progress** in one notification:

```bash
for i in $(seq 0 10 100); do
  papershell notify "Copying" "holiday.zip" -a Backup --tag copy --progress $i
  sleep 0.2
done
```

## From a program

One JSON object per line; each is answered with a line holding its id, or what's wrong with it.

```bash
printf '%s\n' \
  '{"title": "Hello", "app": "Demo"}' \
  '{"title": "Disk almost full", "urgency": "critical", "actions": ["clean=Clean up"]}' |
  papershell notify --json --wait
```

```json
{"id":7}
{"id":8}
{"action":"clean","id":8}
{"closed":true,"id":8}
```

The last two come with `--wait`. Keys: `title`, `body`, `app`, `icon`, `image`, `urgency`, `progress`, `actions`, `seconds`, `tag`, `replace`, `transient`, `resident`. An unknown key is an error, so typos don't go unnoticed.

## Trying things

```bash
papershell notify test
```

lists the examples; `papershell notify test NAME` sends one, `all` sends them one after another, and `clear` removes them. They cover long texts, every urgency, progress, actions, pictures (sent as raw pixels), broken markup, replacing and bursts. The Notifications page in the settings has buttons for some of them.

## The hub

| Command | |
| --- | --- |
| `papershell notifications` | open or close it |
| `… list [--json]` | what's in it (`*`: not seen yet) |
| `… act ID ACTION` | choose an action, as if its button were clicked |
| `… close ID` | dismiss one |
| `… clear [--app NAME]` | dismiss all, or an app's |
| `… dnd [on\|off\|toggle]` | Do not disturb; alone it prints the state |

The hub keeps the last 100 until you log out. Nothing is written to disk.

## Settings

In `config.toml`, or on the Notifications page:

```toml
[notifications]
position = "top-right"    # or top-left, bottom-right, bottom-left
monitor = "focused"       # or main
seconds = 6
seconds_low = 4
max = 4                   # popups at once
over_fullscreen = false

[[notifications.rule]]    # as many as you like
app = "Spotify"
action = "hub"            # show, hub (no popup) or mute (nowhere)
```

## For developers

`crates/shell/src/notifications`:

| File | |
| --- | --- |
| `model.rs` | what a notification is, and every decision about it: rules, grouping, cleaning the markup. No widgets, so it's all unit tested |
| `server.rs` | the D-Bus service: turns a message into a `Notification` |
| `mod.rs` | `Center`: keeps them, gives them ids, tells the rest what changed |
| `card.rs` | one notification as a card, used by both popups and hub |
| `toasts.rs` · `hub.rs` | popups · the panel |
| `cli.rs` | `papershell notify` and the examples |

From inside the shell, build a `Notification` and pass it to `Center::add`.

```bash
cargo test -p papershell notifications
```

To watch what goes over the bus:

```bash
dbus-monitor "interface='org.freedesktop.Notifications'"
```

Hints that are understood: `urgency`, `value`, `image-data`, `image-path` (and their older spellings), `desktop-entry`, `transient`, `resident`, and a tag as `x-papershell-tag`, `x-canonical-private-synchronous` or `x-dunst-stack-tag`.

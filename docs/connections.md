# Network and Bluetooth

Two cells in the bar, left of the volume. Click one for its panel, right-click it to switch Wi-Fi or Bluetooth off and on. Everything else is in Settings → Connections.

papershell talks to NetworkManager and BlueZ over D-Bus. Wi-Fi passwords go straight to NetworkManager, which stores them; papershell keeps none.

## Commands

| `papershell network …` | |
| --- | --- |
| *(nothing)*, `panel` | open or close the panel |
| `status` · `list` | what's connected · networks in range |
| `wifi on\|off\|toggle` | the radio |
| `connect NAME` · `disconnect` | a saved or open network (a new password is asked for in the panel only) |
| `hotspot on\|off\|toggle` | share this computer's connection |
| `vpn NAME on\|off\|toggle` | a VPN set up in NetworkManager |

| `papershell bluetooth …` | |
| --- | --- |
| *(nothing)*, `panel` | open or close the panel |
| `status` · `list` | on or off · paired devices with their battery |
| `on` · `off` · `toggle` | the adapter |
| `connect NAME` · `disconnect NAME` | a paired device |

The beginning of a name is enough if only one fits. All of it is in the launcher, too: "connect headphones", "turn Wi-Fi off", "start the hotspot".

## Notifications

| | When |
| --- | --- |
| Connection lost, Connected again | it went without you doing it, for more than a few seconds |
| No internet, Sign-in needed | connected, but not all the way |
| Couldn't connect, Couldn't pair | it failed while the panel was closed |
| Low battery | once at 20 % (adjustable), once more at half of that |

Each has a switch in Settings. What's shown is also in `config.toml`, under `[network]` and `[bluetooth]`.

## Trying new addresses

A new IP address for a connection in use is only tried: confirm it within 20 seconds, or the old one comes back. Until then it isn't written to disk, so a restart of NetworkManager brings the old one back as well.

## For developers

`crates/core/fake` has stand-ins for NetworkManager and BlueZ that run on a private bus. The tests use them, so nothing touches the real network:

```sh
cargo test                                             # the clients, notifications
cargo test -p papershell network_panel -- --ignored    # clicks through the panels
cargo test -p papershell bluetooth_panel -- --ignored  # (one at a time)
```

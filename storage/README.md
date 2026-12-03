# Drives at startup

Mounts the drives chosen in Settings → Storage, at `/run/media/you/NAME`.

```sh
cargo build --release
sudo storage/install      # undo: sudo storage/uninstall
```

**It can't keep the computer from starting.** `/etc/fstab` isn't touched, and nothing waits for the service. Every drive gets 20 seconds, all of them at once; what hangs is left alone. The text login (`multi-user.target`) starts without it.

| | |
| --- | --- |
| The drive isn't there | nothing happens |
| NTFS that's hibernated, not shut down cleanly, damaged, or can't be checked | mounted to read only |
| Mounting fails | mounted to read only |
| That fails, too | left alone |
| Part of the system, encrypted, two drives with one id | never touched |

It never repairs or forces anything. The helper is small and runs as root; it only asks udisks to mount on your behalf. The list is `/etc/papershell/drives.toml`, how it went is in `/run/papershell/drives.json`.

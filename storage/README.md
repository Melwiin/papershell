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

At startup it never repairs or forces anything. The helper is small and runs as root; it only asks udisks to mount on your behalf. The list is `/etc/papershell/drives.toml`, how it went is in `/run/papershell/drives.json`.

## Repairing

Only when you click REPAIR and confirm. It unmounts the drive, looks without changing anything, does the gentlest thing that can help, looks again, and mounts it.

| | |
| --- | --- |
| NTFS, marked by Windows for a check | `ntfsfix --no-action`, then `ntfsfix --clear-dirty` |
| NTFS, not shut down cleanly or damaged | the same, after a warning; `chkdsk` in Windows is safer |
| ext2, ext3, ext4 | `e2fsck -p`: only what's safe |
| FAT, exFAT | `fsck.fat -a`, `fsck.exfat -p` |
| Windows hibernated, or Windows' own partition | never |
| Btrfs, XFS, others | not from here |

`ntfsfix` needs the package `ntfsprogs`. It repairs simple damage only; a thorough check of NTFS exists only in Windows.

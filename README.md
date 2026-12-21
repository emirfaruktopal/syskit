# syskit

A lightweight command-line toolkit for Linux system administrators.

> Early development: all modules (`system`, `disk`, `network`, `services`, `logs`, `maintenance`, `security`) have read-only commands. Only `services start|stop|restart` change the system; they require root and ask for confirmation (or `--yes`).

## Usage

Run `syskit` in a terminal for an interactive dashboard (tabs for every module; arrow keys,
`Enter`/`l` on a service for its status/logs, `r` refresh, `q` quit). The dashboard only reads.

```bash
syskit              # interactive UI (same as: syskit ui)
syskit --help
syskit system info
syskit system info --json
syskit disk usage
syskit disk inodes
syskit disk mounts --all
syskit network interfaces
syskit network ports
syskit services list
syskit services failed
syskit services status ssh
sudo syskit services restart ssh
syskit logs errors
syskit logs service ssh -n 100
syskit maintenance check
sudo syskit security audit
```

See `man syskit` (or [`man/syskit.1`](man/syskit.1)) for every command and option.

## Build

```bash
cargo build --release
```

## Debian package

Requires `dpkg-deb` and `objdump`, so build on Debian/Ubuntu (or in a container):

```bash
DEB_MAINTAINER="Name <email>" scripts/build-deb.sh
sudo apt install ./target/debian/syskit_*.deb
```

Release builds also bump the version in `packaging/changelog`; the script stops if it does
not match `Cargo.toml`.

## License

MIT

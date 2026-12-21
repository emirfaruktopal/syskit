# syskit

A lightweight command-line toolkit for Linux system administrators.

> Early development: all modules (`system`, `disk`, `network`, `services`, `logs`, `maintenance`, `security`) have read-only commands; nothing changes the system yet.

## Usage

```bash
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
syskit logs errors
syskit logs service ssh -n 100
syskit maintenance check
sudo syskit security audit
```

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

## License

MIT

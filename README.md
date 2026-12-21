# syskit

A lightweight command-line toolkit for Linux system administrators.

> Early development: only `syskit system info` is implemented so far.

## Usage

```bash
syskit --help
syskit system info
syskit system info --json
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

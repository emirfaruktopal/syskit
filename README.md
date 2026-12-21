![syskit banner](assets/syskit-banner-2160x720.png)

# syskit

A system administration toolkit and terminal dashboard for Linux servers, written in Rust.

`syskit` gathers what you usually check with a dozen tools (`df`, `ip`, `ss`, `systemctl`, `journalctl`, `apt`, `sshd -T`) under one command, as readable tables or as JSON for scripts. Running it without arguments opens a terminal dashboard (`ratatui`) with a tab for every module. It is read-only by default: the only commands that change the system are `services start`, `stop` and `restart`, which require root and ask for confirmation. It ships as a single binary in a `.deb` package with no maintainer scripts and stores no data.

## Requirements

| Module | Needs | Notes |
| :--- | :--- | :--- |
| `system`, `disk`, `security` | Nothing | Read `/proc`, `/etc` and `statvfs` directly; `security` uses `sshd -T` when OpenSSH is installed |
| `network` | `iproute2` (`ip`, `ss`) | Recommended by the package |
| `services` | systemd | Not pulled in by the package; without it the commands give a clear error |
| `logs` | systemd journal | System logs need root or membership in `systemd-journal` or `adm` |
| `maintenance` | `apt-get`, `dpkg-query` | Debian and Ubuntu only; apt is only simulated |

Checks that only root can perform (effective SSH settings, empty passwords) are reported as skipped instead of failing.

## Installation

### From a package

Packages for Debian 12+ and Ubuntu 22.04+ (`amd64`) are published on the [Releases](https://github.com/emirfaruktopal/syskit/releases) page.

1. Download `syskit_<version>_amd64.deb` and `SHA256SUMS` from the [latest release](https://github.com/emirfaruktopal/syskit/releases/latest) (under Assets).
2. Open a terminal in the folder they were saved to and run:

```sh
sha256sum -c SHA256SUMS
sudo apt install ./syskit_*_amd64.deb
```

Release 0.2.0 adds the terminal dashboard (`syskit ui`) to the command-line modules of 0.1.0.

### From source

```sh
git clone https://github.com/emirfaruktopal/syskit.git
cd syskit
cargo build --release
./target/release/syskit
```

To build the `.deb` yourself (needs `dpkg-deb` and `objdump`, so a Debian or Ubuntu system or container):

```sh
DEB_MAINTAINER="Name <email>" scripts/build-deb.sh
sudo apt install ./target/debian/syskit_*.deb
```

Build on the oldest release you want to support: the package's `libc6` dependency is taken from the build machine.

### Updating

Download the newer `.deb` and install it the same way; `apt` replaces the old version.

### Uninstalling

```sh
sudo apt remove syskit
```

The package creates no files outside its own and syskit stores no data, so nothing is left behind.

## Modules

- **System:** Hostname, OS, kernel, uptime, load average, CPU model and thread count, memory and swap.
- **Disk:** Size, used and available space and inode use per filesystem, and mounted filesystems. Pseudo filesystems and repeated sources (bind mounts, btrfs subvolumes) are hidden unless `--all` is given.
- **Network:** Interfaces with state, MAC, MTU and addresses; listening TCP and UDP sockets with their process when visible.
- **Services:** Running, failed or pending services (all of them with `--all`), and the state, main PID and unit file of one service. `start`, `stop` and `restart` show the current state, ask `[y/N]`, refuse to run without a terminal unless `--yes` is given, and print the state before and after.
- **Logs:** Errors (priority `err` and worse) from the current boot and the last entries of one service, with times in UTC.
- **Maintenance:** Installed package count, age of the newest package index, upgradable packages with security updates marked, autoremovable packages and whether a reboot is required. `apt update` is never run.
- **Security:** `PermitRootLogin`, `PasswordAuthentication` and `PermitEmptyPasswords` from `sshd -T`, ufw configuration, fail2ban state, extra UID 0 accounts, empty passwords, members of `sudo`/`admin`, and the modes of `/etc/shadow`, `/etc/passwd` and `/etc/group`. Each check is `pass`, `warn`, `info` or `skipped`; the command always exits 0.
- **Dashboard:** Every module in one full-screen view. Failed units, audit warnings and errors are shown in red, and warnings that commands print appear in the status line. Services can be started, stopped and restarted from it (root only, with a confirmation dialog); everything else only reads.

## CLI Usage

```sh
syskit                                    # Open the terminal dashboard (same as: syskit ui)
syskit system info                        # OS, kernel, uptime, CPU and memory summary
syskit disk usage [--all]                 # Space per filesystem
syskit disk inodes [--all]                # Inodes per filesystem
syskit disk mounts [--all]                # Mounted filesystems and options
syskit network interfaces                 # Interfaces and addresses
syskit network ports                      # Listening TCP and UDP sockets
syskit services list [--all]              # Active, failed or pending services
syskit services failed                    # Failed services
syskit services status ssh                # State of one service
sudo syskit services restart ssh [--yes]  # Also start and stop; asks for confirmation
syskit logs errors [-n 50]                # Recent errors from the current boot
syskit logs service ssh [-n 50]           # Recent journal entries of one service
syskit maintenance check                  # Updates, autoremove candidates, reboot required
sudo syskit security audit                # Read-only security checks
syskit --json <module> <command>          # Any command as JSON (sizes in bytes, times in UTC)
```

Exit codes: `0` success, `1` runtime error (printed as `syskit: error: ...`), `2` usage error. Without a terminal, `syskit` with no command is still a usage error, so scripts are not affected by the dashboard. See `man syskit` (or [`man/syskit.1`](man/syskit.1)) for every option.

## Keybindings

| Key / Action | Description |
| :--- | :--- |
| `←` / `→`, `Tab` / `Shift+Tab`, `1`–`7` | Switch tab |
| `↑` / `↓`, `j` / `k` | Move the cursor |
| `PgUp` / `PgDn`, `Home` / `End`, `g` / `G` | Move by a page, to the top or to the bottom |
| `Enter` (Services tab) | Show the selected service's status |
| `l` (Services tab) | Show the selected service's last 200 journal entries |
| `s` / `t` / `R` (Services tab) | Start / stop / restart the selected service (root only; `y` confirms, any other key cancels) |
| `a` (Services tab) | Switch between active and all units |
| `Esc` | Close the status or log view |
| `r` | Reload the current tab |
| `q`, `Ctrl+C` | Quit |

Tabs load when first opened and on `r`; they are not refreshed automatically.

## Contributing

Contributions are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) for development setup, test commands, and pull request guidelines, and follow our [Code of Conduct](CODE_OF_CONDUCT.md). Before opening a pull request, run:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CI runs the same checks, then builds and install-tests the `.deb` on Debian 12. A release bumps the version in both `Cargo.toml` and `packaging/changelog`; `scripts/build-deb.sh` stops if they differ.

## License

* Source code: [MIT License](LICENSE)
* Documentation and visual assets (`README.md`, `assets/`): [Creative Commons Attribution 4.0 International (CC-BY-4.0)](LICENSE-CC-BY-4.0)

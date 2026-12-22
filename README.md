![syskit banner](assets/syskit-banner-2160x720.png)

# syskit

A system administration toolkit and live terminal dashboard for Linux servers, written in Rust.

`syskit` gathers what you usually check with a dozen tools (`top`, `df`, `ip`, `ss`, `systemctl`, `journalctl`, `apt`, `sshd -T`) under one command, as readable tables or as JSON for scripts. Running it without arguments opens a live terminal dashboard (`ratatui`): CPU, memory and network graphs, a health summary that points at problems, and searchable, sortable tables of processes, services, logs, disks, ports, updates and security checks. It is read-only by default: the only actions that change the system are starting, stopping and restarting services (root, with confirmation) and terminating a process from the dashboard (with confirmation). It ships as a single binary in a `.deb` package with no maintainer scripts and stores no data.

![syskit dashboard, Overview tab](assets/syskit-dashboard.png)

## Requirements

| Module | Needs | Notes |
| :--- | :--- | :--- |
| `system`, `processes`, `disk`, `security` | Nothing | Read `/proc`, `/etc` and `statvfs` directly; `security` uses `sshd -T` when OpenSSH is installed |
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

Release 0.3.0 turns the terminal dashboard (`syskit ui`) into a live view with graphs, a health summary and searchable tables, and adds the `processes` module.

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
- **Processes:** The processes using the most CPU or memory, with user, state, CPU share of one CPU (as in `top`) and resident memory.
- **Disk:** Size, used and available space and inode use per filesystem, and mounted filesystems. Pseudo filesystems and repeated sources (bind mounts, btrfs subvolumes) are hidden unless `--all` is given.
- **Network:** Interfaces with state, MAC, MTU and addresses; listening TCP and UDP sockets with their process when visible.
- **Services:** Running, failed or pending services (all of them with `--all`), and the state, main PID and unit file of one service. `start`, `stop` and `restart` show the current state, ask `[y/N]`, refuse to run without a terminal unless `--yes` is given, and print the state before and after.
- **Logs:** Errors (priority `err` and worse) from the current boot and the last entries of one service, with times in UTC.
- **Maintenance:** Installed package count, age of the newest package index, upgradable packages with security updates marked, autoremovable packages and whether a reboot is required. `apt update` is never run.
- **Security:** `PermitRootLogin`, `PasswordAuthentication` and `PermitEmptyPasswords` from `sshd -T`, ufw configuration, fail2ban state, extra UID 0 accounts, empty passwords, members of `sudo`/`admin`, and the modes of `/etc/shadow`, `/etc/passwd` and `/etc/group`. Each check is `pass`, `warn`, `info` or `skipped`; the command always exits 0.
- **Dashboard:** A live, full-screen view of the server.
  - **Overview:** CPU use with a history graph and one bar per core, memory, swap and load, network throughput, the fullest filesystems, the busiest processes, and a health list (failed services, full filesystems or inodes, high memory use, load above the CPU count, pending reboot).
  - **Tables** for processes, services, logs, disks, network ports (marked as reachable from the network or only from this host), updates and security checks: filter with `/`, sort by any column, open every field of a row with `Enter`.
  - **Actions:** start, stop and restart services (root) and terminate processes, each after a confirmation dialog. The mouse selects tabs and rows but never confirms a change.
  - Data is collected in the background, so a slow command never freezes the screen. Live values update every 2 seconds; `p` pauses them.

## CLI Usage

```sh
syskit                                    # Open the terminal dashboard (same as: syskit ui)
syskit system info                        # OS, kernel, uptime, CPU and memory summary
syskit processes list [--sort memory] [-n 20]  # Busiest processes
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
| `←` / `→`, `Tab` / `Shift+Tab`, `1`–`8` | Switch tab |
| `↑` / `↓`, `j` / `k`, mouse wheel | Move the cursor or scroll a detail view |
| `PgUp` / `PgDn`, `Home` / `End`, `g` / `G` | Move by a page, to the top or to the bottom |
| `/` | Filter the table; `Enter` keeps the filter, `Esc` clears it |
| `o` / `O` | Sort by the next column / reverse the order |
| `Enter` | Show every field of the selected row, or a service's status |
| `a` (Services, Logs, Disk) | Show all units, journal entries of every priority, or every filesystem |
| `l` (Services tab) | Show the selected service's last 200 journal entries |
| `s` / `t` / `R` (Services tab) | Start / stop / restart the selected service (root only) |
| `x` (Processes tab) | Terminate the selected process (SIGTERM) |
| `r` | Reload now |
| `p` | Pause or resume live updates |
| `?` | Show all keys |
| `Esc` | Close a view |
| `q`, `Ctrl+C` | Quit |

Actions that change the system open a dialog: only `y` confirms, any other key cancels. Live values update every 2 seconds; Services, Logs, Disk and Network reload every 10 seconds, Updates and Security on `r`.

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

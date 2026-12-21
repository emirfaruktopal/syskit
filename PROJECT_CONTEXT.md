# PROJECT_CONTEXT.md

## Purpose

`syskit` is a lightweight command-line toolkit for Linux system administrators. It gathers
system, disk, network, service, log, maintenance and security diagnostics under one
command (`syskit <module> <command>`), with human-readable output by default and JSON
output via `--json`. Primary target: Debian and Ubuntu, installed from a `.deb` package.

Priorities, in order: correctness, safety, maintainability, then feature count.

## Current stage

**Phase 5 done (logs module). Version 0.1.0, not released.**

| Feature | Status |
|---|---|
| CLI skeleton, `--help`, per-module help, global `--json` | Implemented |
| `syskit system info` | Implemented |
| `syskit disk usage`, `disk inodes`, `disk mounts` (`--all`) | Implemented |
| `.deb` build script | Implemented, verified in Debian 12 container |
| `syskit network interfaces`, `network ports` | Implemented |
| `syskit services list` (`--all`), `services failed`, `services status <unit>` | Implemented |
| `syskit logs errors`, `logs service <unit>` (`-n/--lines`) | Implemented |
| Maintenance, security modules | Planned (see phases) |
| Commands that change the system | Planned for after the read-only MVP |

## Architecture

```
Cargo.toml            dependencies: clap (derive), serde (derive), serde_json, libc
src/main.rs           CLI definition (clap), dispatch, output selection, exit codes
src/format.rs         shared human formatting (bytes, durations, aligned tables)
src/exec.rs           runs external tools safely (argv only, LC_ALL=C, clear errors,
                      stderr of successful runs forwarded as warnings)
src/<module>.rs       one file per module: data collection, pure parsers, Display impl
tests/cli.rs          integration tests that run the built binary
scripts/build-deb.sh  builds the .deb with dpkg-deb
```

Each command returns a report struct that implements `serde::Serialize` (JSON) and
`std::fmt::Display` (human text); `main.rs` picks one based on `--json`. Collection
reads files (`/proc`, `/sys`, `/etc`) or runs tools, then passes the raw text to pure
`parse_*` functions that are unit-tested with fixture strings.

Exit codes: `0` success, `1` runtime error (message on stderr as `syskit: error: ...`),
`2` usage error (from clap).

### Rust / Bash split

- **Rust owns all runtime behavior**: argument parsing, collecting data, parsing tool
  output, formatting, errors, confirmations. External tools are run with
  `std::process::Command` and an explicit argv, never through a shell, so user input is
  never interpreted by a shell.
- **Bash is used for build and packaging** (`scripts/build-deb.sh`).
- A runtime Bash helper is added only when a task is a fixed sequence of system tools that
  takes no user input and is clearer in shell than in Rust. Such helpers would be
  installed under `/usr/lib/syskit/` and called by absolute path. The MVP needs none, so
  none exist; logic must not be implemented in both languages.

### Packaging

- `scripts/build-deb.sh` stages `usr/bin/syskit` and `usr/share/doc/syskit/copyright`,
  generates `DEBIAN/control` (version from `Cargo.toml`, architecture from `dpkg`,
  `libc6` minimum version read from the binary's GLIBC symbols) and runs
  `dpkg-deb --root-owner-group --build`.
- No maintainer scripts (`postinst`/`prerm`): installing changes nothing outside the
  package's own files, and removal leaves no user data behind because syskit stores none.
- Build on the oldest release you support, because the `libc6` dependency comes from the
  build machine's glibc. Command used for verification (Debian 12 → `libc6 (>= 2.34)`):

  ```bash
  docker run --rm -u "$(id -u):$(id -g)" -e CARGO_HOME=/tmp/cargo \
    -e DEB_MAINTAINER="Name <email>" -v "$PWD":/src -w /src \
    rust:1-bookworm scripts/build-deb.sh
  ```

- Runtime tools go in `Recommends`, not `Depends`, so the package installs on minimal
  systems; a missing tool gives a clear error naming the package. Current: `iproute2`
  (`ip`, `ss`). `systemd` is deliberately not in `Recommends`: pulling in an init system
  would be an unexpected change on non-systemd hosts; without it, services commands give a
  clear error.

## Development workflow

```bash
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- system info --json
```

## Technical decisions

- **clap** for nested subcommands and generated help; **serde/serde_json** for `--json`;
  **libc** for `statvfs64`, which the standard library does not expose. No other runtime
  dependencies; prefer reading `/proc`/`/sys` over adding crates.
- **disk** reads `/proc/self/mounts` and calls `statvfs64` per mount point instead of
  parsing `df`: `df` output cannot be split reliably when sources or mount points contain
  spaces. `statvfs64` (not `statvfs`) keeps 64-bit block counts on 32-bit targets.
  Numbers match `df` (use % rounded up the same way: `used / (used + available)`).
- **disk default view** hides pseudo/virtual filesystem types (`PSEUDO_FS` in
  `src/disk.rs`: tmpfs, proc, overlay, squashfs, ...) and, for `usage`/`inodes`, repeated
  sources (bind mounts, btrfs subvolumes show identical numbers). `--all` shows everything.
- **network** uses `ip -json address show` (deserialized with serde) and
  `ss -H -tuln -p` (parsed; `ss` has no JSON output). `exec::run` is the only place
  external tools are started: explicit argv, `LC_ALL=C` for stable output, and distinct
  errors for "command not found (install package X)" and non-zero exit (with stderr).
- **network ports** lists identical sockets once (e.g. one process with several multicast
  sockets). Process names appear only for sockets the caller may inspect; run as root to
  see all.
- Integration tests for commands that need an external tool check either the real output
  (tool present) or the "install package" error (tool absent), so they pass and stay
  meaningful in minimal containers.
- **services** parses `systemctl list-units --plain --no-legend` text rather than
  `--output=json`, so it does not depend on the systemd version (verified on 249, 252, 262).
  The description column is taken as the rest of the line, keeping its spacing.
  `services status` uses `systemctl show --property=...` (key=value); the unit name is
  passed after `--` so names starting with `-` are never read as options. A unit whose
  `LoadState` is `not-found` is reported as an error (exit 1). "since" is
  `StateChangeTimestamp` (as `systemctl status` shows), not the last activation time.
- **logs** reads `journalctl --output=json` and decodes each field as journalctl encodes
  it: a string, an array of byte values (non-UTF-8, decoded lossily) or an array for
  repeated fields. Times are UTC ISO 8601 (`...Z`), converted in code without a date
  crate; JSON also has the raw `timestamp_us`. The unit is passed as `--unit=<name>` so it
  stays one argument. An unknown unit gives an empty list, as journalctl does.
  `logs errors` is `--priority=err --boot` (emerg..err, current boot); `-n/--lines`
  (default 50, minimum 1) limits entries to the most recent ones.
- `exec::run` forwards a successful tool's stderr as `syskit: warning:` lines, so notices
  such as journalctl's "not seeing messages from other users" are not hidden.
- Mount points that cannot be read (e.g. Docker mounts as non-root) are skipped with one
  `syskit: warning:` line on stderr giving the count and the first error; the command
  still succeeds with the rest.
- Errors are `Result<_, String>` with the failing path or tool in the message. Revisit if
  callers need to tell error kinds apart (e.g. permission vs. missing tool).
- JSON uses raw values (bytes, seconds); human output uses formatted values.
- Optional data (OS name, CPU model) is `null` in JSON and `unknown` in text, rather than
  an error, because it is legitimately absent on some systems (e.g. no `model name` on ARM).
- `[profile.release] strip = true` to keep the packaged binary small.
- License: MIT (chosen at project start; confirm with the owner before first release).

## Safety rules for future commands

- Read-only commands never require root and never prompt.
- Commands that change the system are listed as such in help, ask for confirmation, and
  accept `--yes` only on those commands. They never run silently.
- When root is needed, report it clearly instead of escalating or failing obscurely.

## Planned phases

Each phase: implement, unit-test parsers with fixtures, integration-test the binary,
update this file.

1. ~~Skeleton, output layer, `system info`, `.deb` build.~~ Done.
2. ~~**disk**: `usage` and `inodes` (per mounted filesystem), `mounts`.~~ Done.
3. ~~**network**: `interfaces` (`ip -json address`), `ports` (`ss -H -tuln -p`).~~ Done.
4. ~~**services**: `list`, `failed`, `status <unit>` via `systemctl`.~~ Done.
5. ~~**logs**: `errors` (`journalctl -p err -b`), `service <unit>`.~~ Done.
6. **maintenance**: `check` (upgradable packages via simulated apt, `/var/run/reboot-required`,
   autoremovable packages via `apt-get -s autoremove`). Debian/Ubuntu only.
7. **security**: `audit` (selected `sshd_config` settings, UFW and fail2ban status when
   readable, UID 0 accounts). Each check reports `pass` / `warn` / `skipped (needs root)`.
8. **First mutating commands**: `services start|stop|restart <unit>` with confirmation.
9. Release 0.1.0: man page, CI, package published.

MVP = phases 1–7 (read-only) plus packaging.

## Deferred or unclear scope

- **CPU usage %**: needs sampling `/proc/stat` over time; load average is shown instead.
- **Hardware info**: `dmidecode` needs root; limit to readable `/sys/class/dmi/id` fields later.
- **Large file search**: potentially slow and touches user data; needs an explicit path,
  depth and size limits. After MVP.
- **"Analyze log files"** and **"network diagnostic tools"**: not yet defined precisely
  enough to implement; need concrete checks.
- **Unneeded packages**: only `apt` autoremove candidates; no heuristics.
- **Non-Debian distributions**: package-manager features are apt-only for now.
- **User and permission checks**: concrete list to be defined in phase 7; checks that need
  `/etc/shadow` are skipped without root.

## Known limitations

- Implemented commands: `system info`, `disk usage|inodes|mounts`, `network interfaces|ports`,
  `services list|failed|status`, `logs errors|service`.
- Reading system logs needs root or membership in `systemd-journal`/`adm`; otherwise
  journalctl fails ("insufficient permissions") and syskit exits 1 with that message.
- "Analyze log files" (plain files under /var/log) is still undefined and not implemented.
- Services commands need a host booted with systemd; in plain containers they fail with
  systemctl's own message.
- Not yet covered from the original network scope: DNS settings, connectivity check.
- `inodes` shows `-` for filesystems without a fixed inode count (btrfs, vfat).
- FUSE mounts such as AppImages are not filtered and show as 100% used (read-only images).
- A hung network mount (e.g. unreachable NFS) blocks `disk usage`/`inodes`, as with `df`.
- `.deb` build is verified on Debian 12 (amd64) only; Ubuntu not yet tested.
- No CI.

## Development history

### 2026-12-21 — Phase 5: logs module
- Added `syskit logs errors` and `logs service <unit>` with `-n/--lines`.
- `exec::run` now forwards stderr of successful commands as warnings.
- Verification: `cargo fmt`, `cargo clippy --all-targets -D warnings` clean; `cargo test`
  57 passed (38 unit, 19 integration) on CachyOS and in `rust:1-bookworm` (no
  journalctl). Host output matched `journalctl -o short-iso --utc` (same entries, times).
  `.deb` tested in Debian 12 and Ubuntu 22.04 with systemd as PID 1: an entry written with
  `logger -p user.err` appeared in `logs errors` with its spacing intact; as `nobody` the
  command exited 1 with journalctl's "insufficient permissions" message; removal clean.
  Not verified: the warning path for a user who can read only their own journal.

### 2026-12-21 — Phase 4: services module (read-only)
- Added `syskit services list [--all]`, `services failed`, `services status <unit>`.
- Verification: `cargo fmt`, `cargo clippy --all-targets -D warnings` clean; `cargo test`
  49 passed (33 unit, 16 integration) on CachyOS (systemd 262) and in `rust:1-bookworm`
  (no systemctl). `.deb` tested as `nobody` in privileged containers running systemd as
  PID 1: Debian 12 (systemd 252) and Ubuntu 22.04 (systemd 249), including a real failed
  unit (`failed`, `status` and its "since" time matched `systemctl status`). On Debian
  without systemd as PID 1 the command exits 1 with systemctl's message. Removal clean.

### 2026-12-21 — Phase 3: network module
- Added `syskit network interfaces` and `network ports`, and `src/exec.rs` for running
  external tools. Package now `Recommends: iproute2`.
- Verification: `cargo fmt`, `cargo clippy --all-targets -D warnings` clean; `cargo test`
  39 passed (27 unit, 12 integration) on CachyOS and in `rust:1-bookworm` (which has no
  iproute2, exercising the missing-tool path). `network ports` row count matches unique
  `ss -tulnp` sockets on the host. In `debian:bookworm`: without iproute2 the command
  fails with "required command 'ip' not found (install package 'iproute2')"; `apt install`
  of the `.deb` pulled iproute2 via Recommends, both commands ran as `nobody`, removal clean.

### 2026-12-21 — Phase 2: disk module
- Added `syskit disk usage`, `disk inodes`, `disk mounts`, each with `--all`.
- Added `libc` dependency (statvfs64) and a shared `format::table` helper.
- Verification: `cargo fmt`, `cargo clippy --all-targets -D warnings` clean; `cargo test`
  29 passed (19 unit, 10 integration) on CachyOS and in `rust:1-bookworm`. Output compared
  with `df` on the host (same sizes and Use%). `.deb` rebuilt (still `libc6 (>= 2.34)`),
  installed in `debian:bookworm`, disk commands ran as `nobody`, package removed cleanly.

### 2026-12-21 — Phase 1: skeleton, `system info`, packaging
- Created the Rust project (`syskit`), CLI with `system info` and global `--json`.
- `system info` reports hostname, OS, kernel, architecture, uptime, load average, CPU
  model/threads, memory and swap, from `/proc` and `os-release`.
- Added `scripts/build-deb.sh`, `LICENSE` (MIT), `README.md`.
- Verification: `cargo fmt`, `cargo clippy --all-targets -D warnings` clean;
  `cargo test` 16 passed (11 unit, 5 integration). `.deb` built in `rust:1-bookworm`,
  installed in `debian:bookworm`, `syskit system info` ran as user `nobody`, `dpkg -r`
  removed `/usr/bin/syskit`.

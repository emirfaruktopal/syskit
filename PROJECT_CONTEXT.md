# PROJECT_CONTEXT.md

## Purpose

`syskit` is a lightweight command-line toolkit and live terminal dashboard for Linux system
administrators. It gathers system, process, disk, network, service, log, maintenance and security diagnostics under one
command (`syskit <module> <command>`), with human-readable output by default and JSON
output via `--json`. Primary target: Debian and Ubuntu, installed from a `.deb` package.

Priorities, in order: correctness, safety, maintainability, then feature count.

## Current stage

**0.3.0 released (phases 1–14).** Tag `v0.3.0`, GitHub release with the amd64 `.deb` and `SHA256SUMS`: https://github.com/emirfaruktopal/syskit/releases/tag/v0.3.0 (earlier: `v0.2.0`, `v0.1.0`).

| Feature | Status |
|---|---|
| CLI skeleton, `--help`, per-module help, global `--json` | Implemented |
| `syskit system info` | Implemented |
| `syskit disk usage`, `disk inodes`, `disk mounts` (`--all`) | Implemented |
| `.deb` build script | Implemented, verified in Debian 12 container |
| `syskit network interfaces`, `network ports` | Implemented |
| `syskit services list` (`--all`), `services failed`, `services status <unit>` | Implemented |
| `syskit logs errors`, `logs service <unit>` (`-n/--lines`) | Implemented |
| `syskit maintenance check` (apt only) | Implemented |
| `syskit security audit` | Implemented |
| `syskit services start`, `stop`, `restart <unit>` (root, confirmation or `--yes`) | Implemented |
| `syskit ui` / `syskit` in a terminal: dashboard | Implemented (0.2.0) |
| Service start/stop/restart from the UI (root, confirmation dialog) | Implemented (0.2.0) |
| `syskit processes list` (`--sort cpu\|memory`, `-n`) | Implemented (0.3.0) |
| Live dashboard: Overview graphs and health list, background loading, auto refresh | Implemented (0.3.0) |
| UI tables: filter, sort by column, row details, mouse, help, pause | Implemented (0.3.0) |
| Terminate a process from the UI (SIGTERM, confirmation dialog) | Implemented (0.3.0) |

## Architecture

```
Cargo.toml            dependencies: clap (derive), serde (derive), serde_json, libc,
                      ratatui (crossterm backend only)
src/main.rs           CLI definition (clap), dispatch, output selection, exit codes
src/format.rs         shared formatting (bytes, durations, UTC times, aligned tables)
src/exec.rs           runs external tools safely (argv only, LC_ALL=C, clear errors,
                      stderr of successful runs forwarded as warnings)
src/<module>.rs       one file per module: data collection, pure parsers, Display impl
src/processes.rs      /proc/<pid> reading, CPU sampling, SIGTERM with PID-reuse check
src/metrics.rs        live CPU (total and per core), network rate and process samples
src/ui/mod.rs         terminal setup, event loop, background threads, stderr capture
src/ui/app.rs         UI state and key/mouse handling; pure, returns work as Request
src/ui/page.rs        module reports -> tables (cells with tone and sort value)
src/ui/view.rs        drawing (ratatui widgets), tested with TestBackend
tests/cli.rs          integration tests that run the built binary
scripts/build-deb.sh  builds the .deb with dpkg-deb
man/syskit.1          man page (roff), installed gzipped
packaging/changelog   Debian changelog; its version must match Cargo.toml
.github/workflows/ci.yml  fmt, clippy, tests, man lint; builds and install-tests the .deb
assets/               README banner (PNG, 2160x720) and dashboard screenshot
CONTRIBUTING.md, CODE_OF_CONDUCT.md  contributor guide, Contributor Covenant 2.1
LICENSE, LICENSE-CC-BY-4.0  MIT for code; CC-BY-4.0 for README and assets/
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

- `scripts/build-deb.sh` stages `usr/bin/syskit`, `usr/share/doc/syskit/copyright`,
  `usr/share/doc/syskit/changelog.gz` and `usr/share/man/man1/syskit.1.gz`,
  generates `DEBIAN/control` (version from `Cargo.toml`, architecture from `dpkg`,
  `libc6` minimum version read from the binary's GLIBC symbols) and runs
  `dpkg-deb --root-owner-group --build`. It stops if the first version in
  `packaging/changelog` differs from `Cargo.toml` (a release bumps both).
- lintian (Debian 12) reports no tags for the package.
- The man page is written by hand; the integration test
  `man_page_documents_every_command` fails when a command listed by `--help` has no
  `syskit <module> <command>` entry in it.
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
  **libc** for calls the standard library does not expose (`statvfs64`, `geteuid`, and
  `memfd_create`/`dup`/`dup2` for the UI's stderr capture); **ratatui** (crossterm backend,
  default features off) for the terminal UI, added in phase 10. No other runtime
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
- **maintenance check** only simulates: `apt-get --simulate -o Debug::NoLocking=true
  dist-upgrade|autoremove`, parsing `Inst`/`Remv` lines. It never runs `apt update`, takes
  no lock and needs no root; dpkg status was verified unchanged after a run. `dist-upgrade`
  (not `upgrade`) is simulated so held-back upgrades needing new packages are counted;
  packages it would newly install have `current: null`. An upgrade is `security` when any
  origin suite ends in `-security`. Installed count comes from `dpkg-query`
  (`db:Status-Abbrev` = `ii`). On systems without `apt-get`/`dpkg-query` it exits 1 with
  "supports apt-based systems (Debian, Ubuntu) only".
- **Package list age** is the newest mtime in `/var/lib/apt/lists`. apt sets these to the
  repository's publication time, so it is reported as "newest index is X old", not as the
  time of the last `apt update` (which apt does not record reliably).
- **Reboot required** reflects `/var/run/reboot-required` (+ `.pkgs`), written by Ubuntu
  and by Debian packages such as `update-notifier-common`/`unattended-upgrades`. Without
  those, Debian never creates it, so `false` means "not flagged", not "certainly not needed".
- **security audit** reports each check as `pass`, `warn`, `info` or `skipped`, with a
  stable `id` for scripts. It always exits 0; warnings are data, not errors.
  - SSH uses `sshd -T` (effective config after `Include` drop-ins, global settings only,
    not `Match` blocks). It needs root, so non-root runs report `ssh` as skipped. `sshd`
    is called by absolute path because `/usr/sbin` is often not in non-root `PATH`.
    Warns on `PermitRootLogin yes` (key-only `prohibit-password`/`without-password`
    passes), `PasswordAuthentication yes`, `PermitEmptyPasswords yes`.
  - ufw state comes from `ENABLED=` in world-readable `/etc/ufw/ufw.conf` instead of
    `ufw status` (root-only); it is the configured state, not live rules. Not installed is
    `info`, since other firewalls (nftables) may be in use.
  - fail2ban state comes from `services::show` (systemctl, no root needed); `services::show`
    was split out of `services::status` so an unknown unit is data, not an error.
  - Accounts: other UID 0 accounts (`/etc/passwd`), empty password fields (`/etc/shadow`,
    root only; locked `!`/`*` are not empty), `sudo`/`admin` group members (`info`).
  - File modes: `/etc/shadow` must have no "other" bits, `/etc/passwd` and `/etc/group`
    no group/other write bits.
- **ui** (`src/ui/`, ratatui with its crossterm backend, default features off). Rewritten
  in phase 13 from a text view of each report into a live dashboard.
  - Eight tabs: Overview, Processes, Services, Logs, Disk, Network, Updates, Security.
    Tables are built from the same module functions as the CLI (`page.rs` turns each
    report into rows), so no data code is duplicated; the CLI `Display` output is
    unchanged.
  - **Nothing blocks the screen.** Every load and action runs on its own thread and
    returns a message; a sampler thread sends live values every 2 s. A load carries an
    id, and a result whose id is no longer current (after `r` or `a`) is dropped, so old
    data never replaces new data. Only one `systemctl` change runs at a time.
  - Refresh: live values every 2 s (pause with `p`); Services, Logs, Disk, Network and
    the Overview's health data every 10 s; Updates and Security (apt simulation, `sshd
    -T`) only on `r`, because they are slow and rarely change.
  - CPU % comes from `/proc/stat` deltas (iowait counted as idle, guest time not counted
    twice). Network rate sums hardware interfaces only (those with
    `/sys/class/net/<if>/device`), because bridges, VPNs and veths repeat the same
    traffic; without any (containers) all but `lo` are summed. Process CPU is the share of
    one CPU, as in `top`.
  - Health list: failed services, filesystems or inodes ≥75% full (≥90% red), memory
    ≥75% used, 5-minute load above the CPU count, `/var/run/reboot-required`.
  - Network ports are marked "this host" when bound to a loopback address (also
    `::ffff:127.0.0.1` and `%lo` suffixes), otherwise "network".
  - Tables: `/` filters on any cell (case-insensitive), `o`/`O` sort by column (numeric
    columns highest first), `Enter` shows every field. After a reload the cursor follows
    its row by key (unit name, or PID with start time), except on the first line, where
    it stays so a live list keeps showing its top.
  - Changes: `s`/`t`/`R` on Services (as before: `services::prepare`, dialog,
    `services::apply`) and `x` on Processes (SIGTERM). Only `y` confirms; any other key
    cancels. A dialog result that arrives after the user moved to another tab, the
    filter, help or a detail view is ignored, so keys meant for those never answer it.
    The mouse selects tabs and rows and scrolls, but is ignored while a dialog is open.
  - `processes::terminate` refuses PID 1, checks that the PID still has the start time
    seen in the list (otherwise the PID was reused and nothing is sent), and reports
    "belongs to another user" on EPERM instead of escalating.
  - Process commands are user-controlled, so control characters are removed before
    drawing (CLI `Display` and UI wrapping), preventing terminal escape injection.
  - Colors use the 256-color palette (amber accent, matching the README banner), which
    also works over SSH; terminals smaller than 60x16 get a notice instead of a broken
    layout.
  - Bare `syskit` opens the UI only when stdin and stdout are terminals; otherwise it is
    still clap's usage error (exit 2), so scripts see no change.
  - While the screen is in use, fd 2 is redirected to a `memfd` so syskit's own warnings
    are shown in the status line instead of drawn over the screen. A warning repeated by
    automatic reloads is shown once. The panic hook restores fd 2 and the mouse mode
    before ratatui restores the terminal, and exits the process when a background thread
    panics.
- **Output**: `print` in `main.rs` writes to stdout explicitly and treats a closed pipe
  (`syskit ... | head`) as success; `println!` used to panic there.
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
- License: MIT (chosen at project start; 0.1.0 was released under it) for source code.
  Documentation and visual assets (`README.md`, `assets/`) are CC-BY-4.0, matching the
  owner's other project (whirl). The man page is not listed there, and the `.deb`
  `copyright` file is still the MIT `LICENSE` only.
- The README banner uses its own palette (navy background, amber accent, green/red unit
  states), deliberately not whirl's teal. It was drawn as SVG and rendered to PNG; only
  the PNG is kept in the repository.

## Safety rules for commands

- Read-only commands never require root and never prompt.
- Commands that change the system say "changes the system" in their help, ask for
  confirmation, and accept `--yes` only on those commands. They never run silently.
- When root is needed, report it clearly instead of escalating or failing obscurely.

Implementation (first used by `services start|stop|restart`):
- `services::prepare` checks root and that the unit exists, changing nothing; root is
  required up front (no polkit), so the user is never asked to confirm something that will
  then fail for lack of permission.
- `confirm` in `main.rs` prompts on stderr (stdout stays clean for `--json`) and accepts
  only `y`/`yes`. If stdin is not a terminal and `--yes` was not given, the command is
  refused with an error instead of guessing or hanging.
- `services::apply` runs `systemctl <action> --no-ask-password -- <unit>`, then reports
  the state before and after (active/sub state, main PID). A failing unit returns
  systemctl's error and exit 1.

## Planned phases

Each phase: implement, unit-test parsers with fixtures, integration-test the binary,
update this file.

1. ~~Skeleton, output layer, `system info`, `.deb` build.~~ Done.
2. ~~**disk**: `usage` and `inodes` (per mounted filesystem), `mounts`.~~ Done.
3. ~~**network**: `interfaces` (`ip -json address`), `ports` (`ss -H -tuln -p`).~~ Done.
4. ~~**services**: `list`, `failed`, `status <unit>` via `systemctl`.~~ Done.
5. ~~**logs**: `errors` (`journalctl -p err -b`), `service <unit>`.~~ Done.
6. ~~**maintenance**: `check` (upgradable, autoremovable, reboot required). apt only.~~ Done.
7. ~~**security**: `audit` (SSH, ufw, fail2ban, accounts, key file modes).~~ Done.
8. ~~**First mutating commands**: `services start|stop|restart <unit>` with confirmation.~~ Done.
9. ~~Release 0.1.0: man page, Debian changelog, CI, tag and GitHub release.~~ Done.
10. ~~**Terminal UI** (read-only): tabs per module, refresh, service status and logs.~~ Done.
11. ~~Service start/stop/restart from the UI with a confirmation dialog (root only).~~ Done.
12. ~~Release 0.2.0.~~ Done.
13. ~~Live dashboard: Overview graphs and health, background loading, auto refresh,
    filter/sort/details, mouse, help, `processes` module and process termination.~~ Done.
14. ~~Release 0.3.0.~~ Done.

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
- **User and permission checks**: phase 7 implemented UID 0 accounts, empty passwords,
  `sudo`/`admin` members and the modes of `/etc/shadow`, `/etc/passwd`, `/etc/group`
  (see `security audit`); checks that need `/etc/shadow` are skipped without root. No
  further checks are defined yet.

## Known limitations

- Implemented commands: `system info`, `processes list`, `disk usage|inodes|mounts`,
  `network interfaces|ports`,
  `services list|failed|status|start|stop|restart`, `logs errors|service`,
  `maintenance check`, `security audit`, `ui`.
- UI: long cells are cut at 44 characters and the last column at the window edge (no
  horizontal scroll); `Enter` shows the full row. The Disk tab shows usage and inode use,
  not mount options. Service actions work only from the Services list, not from the
  status or log view. Process termination is SIGTERM only (no SIGKILL, no signal choice).
  History graphs cover the last ~20 minutes and are lost on exit. Mouse clicks were tested
  with unit tests only (tmux cannot send them).
- Service changes need real root (or sudo); polkit-only permissions are not used.
- `security audit` without root skips SSH and empty-password checks. The sudo-members check
  looks only at Debian/Ubuntu group names (`sudo`, `admin`), not `wheel`.
- `maintenance check` results are only as fresh as the last `apt update`, which syskit
  never runs. Running-kernel vs. installed-kernel comparison is not implemented.
- Reading system logs needs root or membership in `systemd-journal`/`adm`; otherwise
  journalctl fails ("insufficient permissions") and syskit exits 1 with that message.
- "Analyze log files" (plain files under /var/log) is still undefined and not implemented.
- Services commands need a host booted with systemd; in plain containers they fail with
  systemctl's own message.
- Not yet covered from the original network scope: DNS settings, connectivity check.
- `inodes` shows `-` for filesystems without a fixed inode count (btrfs, vfat).
- FUSE mounts such as AppImages are not filtered and show as 100% used (read-only images).
- A hung network mount (e.g. unreachable NFS) blocks `disk usage`/`inodes`, as with `df`.
- `.deb` is built on Debian 12 (amd64) only; installs were tested on Debian 12 and
  Ubuntu 22.04. No arm64 package.
- Releases are published by hand: CI builds the `.deb` as an artifact, which is then
  attached to the GitHub release; CI does not publish releases itself.

## Development history

### 2026-12-22 — Phase 14: 0.3.0 released
- CI run 51044423763 on `f43c237` passed (test and deb jobs). Tagged that commit as
  `v0.3.0` (annotated) and published the GitHub release with the CI-built
  `syskit_0.3.0_amd64.deb` and `SHA256SUMS`; the release notes show the dashboard
  screenshot from the tag.
- Verification: the CI-built package passed `sha256sum -c`, installed in Debian 12,
  reported 0.3.0 and was removed cleanly; the release assets were downloaded again and
  `sha256sum -c` passed.

### 2026-12-22 — Phase 14 (part): 0.3.0 release preparation
- Version 0.3.0 in `Cargo.toml`/`Cargo.lock`, man page header and a new
  `packaging/changelog` entry (live dashboard, tables, background loading, process
  termination, `processes list`); README release note updated.
- Verification: CI run 51043525566 on `0a09802` (phase 13) passed. `cargo fmt --check`,
  `cargo clippy --locked --all-targets -D warnings` clean; `cargo test --locked` 112
  passed (85 unit, 27 integration) on CachyOS; `groff -man -ww` no warnings.
  `scripts/build-deb.sh` in `rust:1-bookworm` built `syskit_0.3.0_amd64.deb` (about
  660 KB, `Depends: libc6 (>= 2.34)`); lintian on Debian 12 reports no tags; installed in
  `debian:bookworm`: `--version` 0.3.0, `processes list` ran as `nobody`, packaged
  changelog and man page are 0.3.0, bare `syskit` without a terminal exits 2, `syskit ui`
  exits 1, `dpkg -r` removed `/usr/bin/syskit`. Not run: CI for this commit (not
  pushed), Ubuntu install.

### 2026-12-22 — Phase 13: live dashboard and processes module
- Rewrote the UI (`src/ui.rs` became `src/ui/` with `mod.rs`, `app.rs`, `page.rs`,
  `view.rs`): Overview tab with CPU history graph and per-core bars, memory/swap/load,
  network rate graphs with peak, fullest filesystems, top processes and a health list;
  table tabs with colors per state, filter, column sort, row details; background loading
  with automatic refresh and pause; mouse; help overlay; process termination.
- Added `src/processes.rs` (`syskit processes list [--sort cpu|memory] [-n N]`) and
  `src/metrics.rs`. Added `logs::recent`, `maintenance::reboot_required`; made the
  report vectors of disk, network, logs and security public for the UI. No new
  dependencies.
- Man page, README (description, modules, keys, dashboard screenshot
  `assets/syskit-dashboard.png`) and CONTRIBUTING (layout, adding a command) updated.
- Verification: `cargo fmt`, `cargo clippy --all-targets -D warnings` clean; `cargo test`
  112 passed (85 unit, 27 integration) on CachyOS and in `rust:1-bookworm`; `groff -man
  -ww` no warnings. Release build from `rust:1-bookworm` driven with tmux in Debian 12
  with systemd as PID 1: all eight tabs rendered; the Overview health list showed a
  failed unit; `/fail` filtered Services to it and `Enter` showed its status; restarting
  it showed systemctl's error on one line; `t` + `y` stopped a running unit; `x` + `y`
  ended a process as root (checked in `/proc`); as `nobody`, stop gave the "requires
  root" error and terminating root's process gave "belongs to another user" (process
  kept running); `p` showed PAUSED; Network showed the missing-iproute2 error, then data
  after installing it; `q` restored the terminal. Screens were captured with `tmux
  capture-pane -e` and checked as images. Not verified: mouse in a real terminal (unit
  tests only), Ubuntu, terminals other than tmux.

### 2026-12-21 — Corrected stale entries in this file
- Architecture and Technical decisions now list `ratatui` and every `libc` use; they
  still said "no other runtime dependencies" after phase 10. The deferred "user and
  permission checks" entry described phase 7 as future work. No code changed.
- Verification: compared against `Cargo.toml` and `grep -n "libc::" src/*.rs`; no checks
  rerun (documentation only).

### 2026-12-21 — README banner and community files
- Added `assets/syskit-banner-2160x720.png` (terminal-dashboard mock-up and tagline) at
  the top of the README; `CONTRIBUTING.md` (setup, layout, checks, adding a command,
  safety rules for pull requests); `CODE_OF_CONDUCT.md` (Contributor Covenant 2.1, as in
  whirl); `LICENSE-CC-BY-4.0`. README Contributing and License sections link them.
- Verification: banner rendered with `rsvg-convert` and checked visually; the code of
  conduct and CC-BY text match whirl's apart from the repository link. No code changed, so
  `cargo` checks were not rerun. GitHub's Code of conduct / Contributing / license tabs
  appear only after a push and were not checked.

### 2026-12-21 — Phase 12: 0.2.0 released
- Removed the `Co-Authored-By: Claude` trailer from the two phase 11/12 commits
  (rewritten as `5f061a9` and `be374ad`, same trees) and force-pushed `master`, at the
  owner's request: the trailer listed Claude as a GitHub contributor. Commits carry no such
  trailer from now on.
- CI run 50846859033 on `be374ad` passed (test and deb jobs). Tagged that commit as
  `v0.2.0` (annotated) and published the GitHub release with the CI-built
  `syskit_0.2.0_amd64.deb` and `SHA256SUMS`.
- Verification: the CI-built package passed `sha256sum -c`, installed in Debian 12,
  reported 0.2.0 and was removed cleanly; the release assets were downloaded again and
  `sha256sum -c` passed.

### 2026-12-21 — Phase 12 (part): 0.2.0 release preparation
- Version 0.2.0 in `Cargo.toml`/`Cargo.lock`, man page header and a new
  `packaging/changelog` entry (terminal UI, service actions in the UI); README release note
  updated.
- Verification: `cargo fmt --check`, `cargo clippy --locked --all-targets -D warnings`
  clean; `cargo test --locked` 91 passed (65 unit, 26 integration) on CachyOS; `groff -man
  -ww` no warnings. `scripts/build-deb.sh` in `rust:1-bookworm` built
  `syskit_0.2.0_amd64.deb` (about 575 KB, `Depends: libc6 (>= 2.34)`); lintian on
  Debian 12 reports no tags; installed in `debian:bookworm`: `--version` 0.2.0,
  `system info` ran as `nobody`, packaged changelog starts with 0.2.0, bare `syskit`
  without a terminal exits 2, `syskit ui` exits 1, `dpkg -r` removed `/usr/bin/syskit`.
  Not run: CI for these commits (not pushed), Ubuntu install, the UI from the installed
  package (the same code was driven in phase 11).

### 2026-12-21 — Phase 11: service actions in the terminal UI
- Added `s`/`t`/`R` (start/stop/restart) and `a` (all units) on the UI's Services tab,
  with a confirmation dialog; `services::confirmation_question` now builds the question
  for both the CLI prompt and the dialog. The UI's `Fetch` enum became `Request`. Man
  page and README key tables updated. Corrected stale entries in this file (implemented
  command list, license note).
- Verification: `cargo fmt`, `cargo clippy --all-targets -D warnings` clean; `cargo test`
  91 passed (65 unit, 26 integration) on CachyOS; `groff -man -ww` no warnings. Release
  build from `rust:1-bookworm` driven with tmux in Debian 12 with systemd as PID 1 and a
  `sleep infinity` test unit: as `nobody`, `s` showed the "requires root" error and no
  dialog; as root, Esc and `q` in the dialog changed nothing; `y` started the stopped
  unit (found via `a`), restarted it (new main PID) and stopped it, each matching
  `systemctl`; the dialog named the highlighted unit; a listed `not-found` unit gave
  "unit ... not found". Not verified: a unit whose start fails, run from the UI (same
  `services::apply` path as the CLI, tested in phase 8); Ubuntu.

### 2026-12-21 — Phase 10: read-only terminal UI
- Added `syskit ui` (also bare `syskit` in a terminal), `src/ui.rs`, dependency
  `ratatui 0.30` (features: `crossterm` only); `Services` list made public for the UI;
  man page section; man-page test now also covers commands without subcommands. The
  `.deb` grew from about 460 KB to 560 KB.
- Verification: `cargo fmt`, `cargo clippy --all-targets -D warnings` clean; `cargo test`
  87 passed (61 unit, 26 integration) on CachyOS and in `rust:1-bookworm`. Driven with
  tmux in Debian 12 with systemd as PID 1: all seven tabs rendered; a failed unit was
  shown in red with the cursor highlight; Enter showed the unit status and `l` its
  journal; as `nobody` the Logs tab showed the journalctl permission error; a fake `ss`
  writing to stderr showed `warning: ss: ...` in the status line and nothing on the
  screen; after `q` the shell prompt and stderr worked again. Bare `syskit` without a
  terminal exits 2; `syskit ui` without a terminal exits 1.
  Not verified: Ubuntu, terminals other than tmux's, very small terminal sizes.

### 2026-12-21 — Phase 9: 0.1.0 released
- CI run 50807105677 on `c295b69` passed (test and deb jobs). Tagged that commit as
  `v0.1.0` (annotated) and published the GitHub release with the CI-built
  `syskit_0.1.0_amd64.deb` and `SHA256SUMS`.
- Verification: the CI-built package installed and ran in Debian 12; the release assets
  were downloaded again and `sha256sum -c` passed.

### 2026-12-21 — Phase 9 (part): release preparation
- Added `man/syskit.1`, `packaging/changelog`, `.github/workflows/ci.yml`; the package now
  ships the man page and changelog; package description updated; `repository` in
  `Cargo.toml`; test that the man page lists every command.
- Verification: `cargo fmt --check`, `cargo clippy --locked --all-targets -D warnings`
  clean; `cargo test --locked` 78 passed (53 unit, 25 integration) on CachyOS and in
  `rust:1-bookworm`; the man-page test failed as expected when an entry was removed;
  `groff -man -ww` reports no warnings; lintian on Debian 12 reports no tags (it first
  reported `no-changelog`, fixed by `packaging/changelog`); build-deb refuses a changelog
  version that differs from `Cargo.toml`. Not run: the CI workflow itself (not pushed yet).

### 2026-12-21 — Phase 8: services start/stop/restart
- Added `syskit services start|stop|restart <unit> [--yes]` with the confirmation flow
  described under "Safety rules"; moved `is_root` to `exec.rs`.
- Verification: `cargo fmt`, `cargo clippy --all-targets -D warnings` clean; `cargo test`
  77 passed (53 unit, 24 integration) on CachyOS and in `rust:1-bookworm`. In Debian 12
  and Ubuntu 22.04 with systemd as PID 1, using a test unit (`sleep infinity`): no
  terminal and no `--yes` was refused (unit stayed active); answering `n` on a pseudo
  terminal aborted (unit stayed active); `y` stopped it; `--yes` started it; restart
  changed the main PID (also with `--json`); an unknown unit and a failing unit exited 1
  with clear errors; as `nobody` it was refused as needing root (unit stayed active).

### 2026-12-21 — Phase 7: security module (read-only MVP complete)
- Added `syskit security audit`; added `services::show` (used by `services status` and the
  fail2ban check).
- Verification: `cargo fmt`, `cargo clippy --all-targets -D warnings` clean; `cargo test`
  74 passed (52 unit, 22 integration) on CachyOS and in `rust:1-bookworm`. In Debian 12
  and Ubuntu 22.04 with systemd as PID 1, openssh-server, ufw and fail2ban installed:
  as `nobody` SSH and shadow checks were skipped; as root defaults gave
  `PermitRootLogin without-password` (pass) and `PasswordAuthentication yes` (warn). After
  adding `PermitRootLogin yes` in an `sshd_config.d` drop-in, enabling ufw, a second UID 0
  account, an empty-password account in `sudo`, and `chmod 644 /etc/shadow`, each was
  reported (6 warnings). Not verified: the fail2ban `pass` case (fail2ban did not run in
  the containers: `failed` on Debian, `inactive` on Ubuntu, both reported as warnings).

### 2026-12-21 — Phase 6: maintenance module; broken-pipe fix
- Added `syskit maintenance check` and `exec::exists`; moved `utc_time` to `format.rs`.
- Fixed a panic when stdout is closed early (`| head`), found during verification; it
  affected every command. Regression test `closed_stdout_pipe_is_not_an_error` failed
  before the fix and passes after.
- Changed the list-age wording after finding that apt list mtimes are publication times.
- Verification: `cargo fmt`, `cargo clippy --all-targets -D warnings` clean; `cargo test`
  65 passed (44 unit, 21 integration) on CachyOS (no apt: error path) and in
  `rust:1-bookworm` (apt present). In Debian 12 and Ubuntu 22.04 as `nobody`: before
  `apt update` lists reported as none; after it, upgradable counts matched
  `apt-get -s dist-upgrade` (18 and 2, all security), a package marked auto showed as
  autoremovable, a created `/var/run/reboot-required(.pkgs)` was reported, dpkg status
  unchanged, piping into `head` exited cleanly; removal clean.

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

# Contributing to syskit

Thank you for considering contributing to `syskit`. All contributors and maintainers are expected to abide by our [Code of Conduct](CODE_OF_CONDUCT.md).

## Development Setup

1. Any Linux system works for development. Most modules read `/proc`, `/sys` and `/etc`; `network` needs `iproute2`, `services` and `logs` need systemd, and `maintenance` needs an apt-based system (Debian, Ubuntu).
2. Install a stable Rust toolchain (the crate uses edition 2024), for example with [rustup](https://rustup.rs), plus the `rustfmt` and `clippy` components:
   ```sh
   rustup component add rustfmt clippy
   ```
3. Clone your fork:
   ```sh
   git clone https://github.com/<your-username>/syskit.git
   cd syskit
   ```

## Project Layout

* `src/main.rs` — CLI definition (clap), dispatch, `--json` output selection, exit codes and the confirmation prompt.
* `src/<module>.rs` — One file per module (`system`, `processes`, `disk`, `network`, `services`, `logs`, `maintenance`, `security`): data collection, pure `parse_*` functions and the report's `Display` impl.
* `src/metrics.rs` — Live CPU, network and process sampling for the dashboard.
* `src/ui/` — The terminal dashboard (ratatui): `app.rs` holds the state and key handling and never touches the system, `page.rs` turns module reports into tables, `view.rs` draws, `mod.rs` runs the event loop and the background work.
* `src/exec.rs` — The only place external tools are started: explicit argv, never a shell, `LC_ALL=C`.
* `src/format.rs` — Shared formatting (bytes, durations, UTC times, aligned tables).
* `tests/cli.rs` — Integration tests that run the built binary.
* `man/syskit.1` — The man page, written by hand.
* `scripts/build-deb.sh` and `packaging/changelog` — The Debian package.

## Running and Testing

Run a command from the checkout:

```sh
cargo run -- system info
cargo run -- --json disk usage
cargo run -- processes list --sort memory
cargo run -- ui
```

Before opening a pull request, make sure these pass:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Build the `.deb` on the oldest release you support, because the package's `libc6` dependency comes from the build machine's glibc. With Docker:

```sh
docker run --rm -u "$(id -u):$(id -g)" -e CARGO_HOME=/tmp/cargo \
  -e DEB_MAINTAINER="Name <email>" -v "$PWD":/src -w /src \
  rust:1-bookworm scripts/build-deb.sh
```

CI runs the same checks, lints the man page, then builds and install-tests the `.deb` on Debian 12.

## Adding a Command

1. Add the collection function and a report struct that implements `serde::Serialize` and `std::fmt::Display` to the module's file.
2. Keep parsing in pure `parse_*` functions and unit-test them with fixture strings from the real tool.
3. Wire the command into `src/main.rs` and add an integration test to `tests/cli.rs`.
4. To show it in the dashboard, add a table builder to `src/ui/page.rs` and test key handling in `src/ui/app.rs` and drawing with ratatui's `TestBackend` in `src/ui/view.rs`.
5. Document it in `man/syskit.1`; a test fails when a command listed by `--help` is missing from the man page.

## Reporting Bugs

Please open a GitHub issue with:

* Distribution and version, and whether the host runs systemd
* `syskit --version` output
* The full command, whether it ran as root, and its output (with `--json` if relevant)
* The output of the underlying tool if a parse looks wrong (for example `systemctl list-units --plain --no-legend`)
* Clear steps to reproduce the issue and expected vs. actual behavior

## Suggesting Features

Open an issue describing the check or command, which module it belongs to, which tool or file it would read, and whether it needs root.

## Submitting Pull Requests

1. Fork the repository and create a focused branch from `master`.
2. Keep changes minimal, well-scoped, and free of unrelated refactoring.
3. Never weaken the safety rules: read-only commands never need root and never prompt; commands that change the system say so in their help, ask for confirmation and accept `--yes` only there; external tools are never run through a shell.
4. Add tests covering new behavior or bug fixes, and verify the checks above pass.
5. Open a pull request explaining the problem, your changes, and what you tested.

## Licensing

By contributing, you agree that your source code contributions will be licensed under the [MIT License](LICENSE), and your documentation or visual asset contributions will be licensed under [CC-BY-4.0](LICENSE-CC-BY-4.0).

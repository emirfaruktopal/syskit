mod disk;
mod exec;
mod format;
mod logs;
mod maintenance;
mod network;
mod security;
mod services;
mod system;

use std::fmt::Display;
use std::io::{self, Write};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use serde::Serialize;

#[derive(Parser)]
#[command(
    name = "syskit",
    version,
    about = "Linux system administration toolkit"
)]
struct Cli {
    /// Print machine-readable JSON instead of human-readable text
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    module: Module,
}

#[derive(Subcommand)]
enum Module {
    /// Operating system, kernel and resource information
    #[command(subcommand)]
    System(SystemCmd),
    /// Filesystem usage, inodes and mounts
    #[command(subcommand)]
    Disk(DiskCmd),
    /// Network interfaces and listening ports
    #[command(subcommand)]
    Network(NetworkCmd),
    /// systemd services
    #[command(subcommand)]
    Services(ServicesCmd),
    /// systemd journal entries
    #[command(subcommand)]
    Logs(LogsCmd),
    /// Package updates and system maintenance checks (apt-based systems)
    #[command(subcommand)]
    Maintenance(MaintenanceCmd),
    /// Read-only security checks
    #[command(subcommand)]
    Security(SecurityCmd),
}

#[derive(Subcommand)]
enum SystemCmd {
    /// Show OS, kernel, uptime, CPU and memory summary
    Info,
}

#[derive(Subcommand)]
enum DiskCmd {
    /// Show size, used and available space per filesystem
    Usage(DiskArgs),
    /// Show inode usage per filesystem
    Inodes(DiskArgs),
    /// List mounted filesystems with their options
    Mounts(DiskArgs),
}

#[derive(clap::Args)]
struct DiskArgs {
    /// Include pseudo filesystems (tmpfs, proc, overlay, squashfs, ...) and repeated sources
    #[arg(long)]
    all: bool,
}

#[derive(Subcommand)]
enum NetworkCmd {
    /// List network interfaces with state, MAC, MTU and IP addresses
    Interfaces,
    /// List listening TCP and UDP ports (process names need permission to see them)
    Ports,
}

#[derive(Subcommand)]
enum ServicesCmd {
    /// List services that are active, failed or have a pending job
    List {
        /// Include inactive and not-found services
        #[arg(long)]
        all: bool,
    },
    /// List failed services
    Failed,
    /// Show the state of one service
    Status {
        /// Unit name, e.g. ssh or ssh.service
        unit: String,
    },
}

#[derive(Subcommand)]
enum LogsCmd {
    /// Show recent errors (priority err and above) from the current boot
    Errors(LinesArg),
    /// Show recent journal entries of one service
    Service {
        /// Unit name, e.g. ssh or ssh.service
        unit: String,
        #[command(flatten)]
        lines: LinesArg,
    },
}

#[derive(Subcommand)]
enum MaintenanceCmd {
    /// Report upgradable and autoremovable packages and pending reboot (changes nothing)
    Check,
}

#[derive(Subcommand)]
enum SecurityCmd {
    /// Check SSH, firewall, fail2ban, accounts and key file permissions (changes nothing)
    Audit,
}

#[derive(clap::Args)]
struct LinesArg {
    /// Number of most recent entries to show
    #[arg(short = 'n', long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..))]
    lines: u32,
}

fn print<T: Serialize + Display>(report: &T, json: bool) -> Result<(), String> {
    let text = if json {
        serde_json::to_string_pretty(report).map_err(|e| e.to_string())? + "\n"
    } else {
        report.to_string()
    };
    let mut stdout = io::stdout().lock();
    match stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
    {
        // A closed pipe (e.g. `syskit ... | head`) means the reader has what it wanted.
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(format!("cannot write output: {e}")),
        _ => Ok(()),
    }
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.module {
        Module::System(SystemCmd::Info) => print(&system::collect()?, cli.json),
        Module::Disk(DiskCmd::Usage(a)) => print(&disk::usage(a.all)?, cli.json),
        Module::Disk(DiskCmd::Inodes(a)) => print(&disk::inodes(a.all)?, cli.json),
        Module::Disk(DiskCmd::Mounts(a)) => print(&disk::mounts(a.all)?, cli.json),
        Module::Network(NetworkCmd::Interfaces) => print(&network::interfaces()?, cli.json),
        Module::Network(NetworkCmd::Ports) => print(&network::ports()?, cli.json),
        Module::Services(ServicesCmd::List { all }) => print(&services::list(all)?, cli.json),
        Module::Services(ServicesCmd::Failed) => print(&services::failed()?, cli.json),
        Module::Services(ServicesCmd::Status { unit }) => {
            print(&services::status(&unit)?, cli.json)
        }
        Module::Logs(LogsCmd::Errors(a)) => print(&logs::errors(a.lines)?, cli.json),
        Module::Logs(LogsCmd::Service { unit, lines }) => {
            print(&logs::service(&unit, lines.lines)?, cli.json)
        }
        Module::Maintenance(MaintenanceCmd::Check) => print(&maintenance::check()?, cli.json),
        Module::Security(SecurityCmd::Audit) => print(&security::audit(), cli.json),
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("syskit: error: {e}");
            ExitCode::FAILURE
        }
    }
}

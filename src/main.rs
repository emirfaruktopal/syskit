mod disk;
mod exec;
mod format;
mod network;
mod services;
mod system;

use std::fmt::Display;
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

fn print<T: Serialize + Display>(report: &T, json: bool) -> Result<(), String> {
    if json {
        let text = serde_json::to_string_pretty(report).map_err(|e| e.to_string())?;
        println!("{text}");
    } else {
        print!("{report}");
    }
    Ok(())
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

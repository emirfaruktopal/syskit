mod disk;
mod format;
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

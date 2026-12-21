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
}

#[derive(Subcommand)]
enum SystemCmd {
    /// Show OS, kernel, uptime, CPU and memory summary
    Info,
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

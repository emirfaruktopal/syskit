//! Turns module reports into the tables the UI shows.

use crate::disk::Usage;
use crate::logs::Entries;
use crate::network::{Interfaces, Ports};
use crate::processes::Process;
use crate::security::{Audit, Outcome};
use crate::services::Services;
use crate::{format, maintenance};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Tone {
    #[default]
    Normal,
    Dim,
    Accent,
    Good,
    Warn,
    Bad,
}

#[derive(Debug, Clone, Default)]
pub struct Cell {
    pub text: String,
    pub tone: Tone,
    /// Sort value of a numeric cell; such cells are right-aligned.
    pub number: Option<f64>,
}

fn text(text: impl Into<String>) -> Cell {
    toned(text, Tone::Normal)
}

fn toned(text: impl Into<String>, tone: Tone) -> Cell {
    Cell {
        text: text.into(),
        tone,
        number: None,
    }
}

fn number(text: impl Into<String>, value: f64, tone: Tone) -> Cell {
    Cell {
        text: text.into(),
        tone,
        number: Some(value),
    }
}

fn or_dash(value: &Option<String>) -> Cell {
    match value {
        Some(v) => text(v),
        None => toned("-", Tone::Dim),
    }
}

/// What the actions on a row apply to.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Unit(String),
    Process {
        pid: u32,
        start_ticks: u64,
        name: String,
    },
}

#[derive(Debug, Clone, Default)]
pub struct Row {
    pub cells: Vec<Cell>,
    pub target: Option<Target>,
    /// Fields of the detail view that are not columns.
    pub extra: Vec<(&'static str, String)>,
}

impl Row {
    fn new(cells: Vec<Cell>) -> Self {
        Row {
            cells,
            ..Row::default()
        }
    }

    /// Identifies the row when its page is reloaded, so the cursor can stay on it.
    pub fn key(&self) -> String {
        match &self.target {
            Some(Target::Unit(unit)) => unit.clone(),
            Some(Target::Process {
                pid, start_ticks, ..
            }) => format!("{pid}/{start_ticks}"),
            None => self.cells.iter().map(|c| c.text.as_str()).collect(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Page {
    /// Lines above the table.
    pub summary: Vec<(String, Tone)>,
    pub headers: &'static [&'static str],
    pub rows: Vec<Row>,
}

/// Tone of a percentage that is a problem when it is high.
pub fn load_tone(percent: f64) -> Tone {
    match percent {
        p if p >= 90.0 => Tone::Bad,
        p if p >= 75.0 => Tone::Warn,
        _ => Tone::Good,
    }
}

pub fn bar(percent: f64, width: usize) -> String {
    let filled = (percent.clamp(0.0, 100.0) / 100.0 * width as f64).round() as usize;
    format!("{}{}", "█".repeat(filled), "░".repeat(width - filled))
}

pub fn processes(processes: &[Process]) -> Page {
    let running = processes.iter().filter(|p| p.state == 'R').count();
    let threads: u32 = processes.iter().map(|p| p.threads).sum();
    Page {
        summary: vec![(
            format!(
                "{} processes, {running} running, {threads} threads",
                processes.len()
            ),
            Tone::Dim,
        )],
        headers: &["PID", "User", "S", "CPU%", "Memory", "Command"],
        rows: processes
            .iter()
            .map(|p| Row {
                cells: vec![
                    number(p.pid.to_string(), p.pid.into(), Tone::Dim),
                    text(&p.user),
                    toned(
                        p.state,
                        match p.state {
                            'R' => Tone::Good,
                            'D' => Tone::Warn,
                            'Z' => Tone::Bad,
                            _ => Tone::Dim,
                        },
                    ),
                    number(
                        format!("{:.1}", p.cpu_percent),
                        p.cpu_percent,
                        match p.cpu_percent {
                            c if c >= 50.0 => load_tone(c),
                            c if c > 0.0 => Tone::Normal,
                            _ => Tone::Dim,
                        },
                    ),
                    number(
                        format::bytes(p.memory_bytes),
                        p.memory_bytes as f64,
                        Tone::Normal,
                    ),
                    text(&p.command),
                ],
                target: Some(Target::Process {
                    pid: p.pid,
                    start_ticks: p.start_ticks,
                    name: p.name.clone(),
                }),
                extra: vec![
                    ("Name", p.name.clone()),
                    ("Parent PID", p.parent_pid.to_string()),
                    ("Threads", p.threads.to_string()),
                ],
            })
            .collect(),
    }
}

pub fn services(services: &Services) -> Page {
    let failed = services.0.iter().filter(|s| s.active == "failed").count();
    Page {
        summary: vec![(
            format!("{} units, {failed} failed", services.0.len()),
            if failed > 0 { Tone::Bad } else { Tone::Dim },
        )],
        headers: &["Unit", "Active", "Sub", "Description"],
        rows: services
            .0
            .iter()
            .map(|s| {
                let tone = match s.active.as_str() {
                    "active" => Tone::Good,
                    "failed" => Tone::Bad,
                    "inactive" => Tone::Dim,
                    _ => Tone::Warn,
                };
                Row {
                    cells: vec![
                        text(&s.unit),
                        toned(&s.active, tone),
                        toned(&s.sub, tone),
                        text(&s.description),
                    ],
                    target: Some(Target::Unit(s.unit.clone())),
                    extra: Vec::new(),
                }
            })
            .collect(),
    }
}

/// Newest entry first.
pub fn logs(entries: &Entries, all: bool) -> Page {
    let kind = if all {
        "entries of every priority"
    } else {
        "errors"
    };
    Page {
        summary: vec![(
            format!("Latest {} {kind} since boot, times in UTC", entries.0.len()),
            Tone::Dim,
        )],
        headers: &["Time", "Priority", "Source", "Message"],
        rows: entries
            .0
            .iter()
            .rev()
            .map(|e| {
                let priority = e.priority.unwrap_or("-");
                Row {
                    cells: vec![
                        toned(e.time.replace('T', " ").replace('Z', ""), Tone::Dim),
                        toned(
                            priority,
                            match priority {
                                "emerg" | "alert" | "crit" | "err" => Tone::Bad,
                                "warning" => Tone::Warn,
                                "notice" => Tone::Accent,
                                _ => Tone::Dim,
                            },
                        ),
                        or_dash(&e.source.clone().or_else(|| e.unit.clone())),
                        text(&e.message),
                    ],
                    target: None,
                    extra: e.unit.iter().map(|u| ("Unit", u.clone())).collect(),
                }
            })
            .collect(),
    }
}

pub fn disk(usage: &Usage) -> Page {
    Page {
        summary: Vec::new(),
        headers: &[
            "Mounted on",
            "Type",
            "Size",
            "Used",
            "Available",
            "Use",
            "Inodes",
            "Source",
        ],
        rows: usage
            .0
            .iter()
            .map(|fs| {
                let bytes = |n: u64| number(format::bytes(n), n as f64, Tone::Normal);
                let use_cell = match fs.use_percent {
                    Some(p) => number(
                        format!("{} {p:>3}%", bar(p as f64, 12)),
                        p as f64,
                        load_tone(p as f64),
                    ),
                    None => toned("-", Tone::Dim),
                };
                let inodes = match fs.inodes_use_percent {
                    Some(p) => number(format!("{p}%"), p as f64, load_tone(p as f64)),
                    None => toned("-", Tone::Dim),
                };
                Row::new(vec![
                    text(&fs.mount_point),
                    toned(&fs.fstype, Tone::Dim),
                    bytes(fs.size_bytes),
                    bytes(fs.used_bytes),
                    bytes(fs.available_bytes),
                    use_cell,
                    inodes,
                    toned(&fs.source, Tone::Dim),
                ])
            })
            .collect(),
    }
}

pub fn network(interfaces: &Interfaces, ports: &Ports) -> Page {
    let width =
        |f: fn(&crate::network::Interface) -> usize| interfaces.0.iter().map(f).max().unwrap_or(0);
    let (names, states) = (width(|i| i.name.len()), width(|i| i.state.len()));
    let mut summary: Vec<(String, Tone)> = interfaces
        .0
        .iter()
        .map(|i| {
            let addresses: Vec<String> = i
                .addresses
                .iter()
                .map(|a| format!("{}/{}", a.address, a.prefix_len))
                .collect();
            (
                format!(
                    "{:<names$}  {:<states$}  {}",
                    i.name,
                    i.state,
                    addresses.join("  ")
                ),
                match i.state.as_str() {
                    "up" => Tone::Good,
                    "down" => Tone::Dim,
                    _ => Tone::Normal,
                },
            )
        })
        .collect();
    summary.push((String::new(), Tone::Normal));
    summary.push((format!("{} listening ports", ports.0.len()), Tone::Dim));
    Page {
        summary,
        headers: &["Proto", "Port", "Address", "Reachable from", "Process"],
        rows: ports
            .0
            .iter()
            .map(|p| {
                Row::new(vec![
                    toned(&p.protocol, Tone::Dim),
                    number(p.port.to_string(), p.port.into(), Tone::Accent),
                    text(&p.address),
                    if is_loopback(&p.address) {
                        toned("this host", Tone::Dim)
                    } else {
                        toned("network", Tone::Warn)
                    },
                    or_dash(&p.process),
                ])
            })
            .collect(),
    }
}

/// `ss` appends `%interface` to addresses bound to one interface.
fn is_loopback(address: &str) -> bool {
    let address = address.split('%').next().unwrap_or(address);
    address
        .parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.to_canonical().is_loopback())
}

pub fn updates(report: &maintenance::Report) -> Page {
    let security = report.upgradable.iter().filter(|u| u.security).count();
    let mut summary = vec![
        (
            format!(
                "{} packages installed, {} upgradable ({security} security), {} autoremovable",
                report.installed_packages,
                report.upgradable.len(),
                report.autoremovable.len()
            ),
            if security > 0 { Tone::Warn } else { Tone::Good },
        ),
        match report.lists_newest_index_age_seconds {
            Some(age) => (
                format!("Newest package index is {} old", format::duration(age)),
                Tone::Dim,
            ),
            None => ("No package lists; run 'apt update'".into(), Tone::Warn),
        },
    ];
    if report.reboot_required {
        summary.push((
            format!(
                "Reboot required {}",
                report.reboot_required_packages.join(", ")
            ),
            Tone::Warn,
        ));
    }
    let upgrades = report.upgradable.iter().map(|u| {
        let (kind, tone) = if u.security {
            ("security", Tone::Warn)
        } else {
            ("upgrade", Tone::Normal)
        };
        Row::new(vec![
            toned(kind, tone),
            text(&u.name),
            or_dash(&u.current),
            text(&u.candidate),
        ])
    });
    let removals = report.autoremovable.iter().map(|p| {
        Row::new(vec![
            toned("autoremove", Tone::Dim),
            text(&p.name),
            text(&p.version),
            toned("-", Tone::Dim),
        ])
    });
    Page {
        summary,
        headers: &["Kind", "Package", "Installed", "Candidate"],
        rows: upgrades.chain(removals).collect(),
    }
}

pub fn security(audit: &Audit) -> Page {
    let count = |o: Outcome| audit.0.iter().filter(|c| c.outcome == o).count();
    let warnings = count(Outcome::Warn);
    Page {
        summary: vec![(
            format!(
                "{} passed, {warnings} warnings, {} skipped",
                count(Outcome::Pass),
                count(Outcome::Skipped)
            ),
            if warnings > 0 { Tone::Warn } else { Tone::Good },
        )],
        headers: &["Status", "Check", "Detail"],
        rows: audit
            .0
            .iter()
            .map(|c| {
                let (label, tone) = match c.outcome {
                    Outcome::Pass => ("PASS", Tone::Good),
                    Outcome::Warn => ("WARN", Tone::Bad),
                    Outcome::Info => ("INFO", Tone::Accent),
                    Outcome::Skipped => ("SKIP", Tone::Dim),
                };
                Row::new(vec![toned(label, tone), text(c.id), text(&c.detail)])
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::Port;

    #[test]
    fn bar_is_always_full_width() {
        assert_eq!(bar(50.0, 4), "██░░");
        assert_eq!(bar(140.0, 4), "████");
        assert_eq!(bar(0.0, 4), "░░░░");
    }

    #[test]
    fn ports_show_whether_the_network_can_reach_them() {
        let port = |address: &str| Port {
            protocol: "tcp".into(),
            port: 22,
            address: address.into(),
            process: None,
        };
        let ports = ["127.0.0.53%lo", "::1", "::ffff:127.0.0.1", "0.0.0.0", "*"].map(port);
        let page = network(&Interfaces(Vec::new()), &Ports(ports.into()));
        let reach: Vec<&str> = page.rows.iter().map(|r| r.cells[3].text.as_str()).collect();
        assert_eq!(
            reach,
            ["this host", "this host", "this host", "network", "network"]
        );
    }
}

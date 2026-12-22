use std::fmt;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::exec;
use crate::format;

const APT_LISTS: &str = "/var/lib/apt/lists";
const REBOOT_REQUIRED: &str = "/var/run/reboot-required";
const REBOOT_REQUIRED_PKGS: &str = "/var/run/reboot-required.pkgs";

#[derive(Serialize)]
pub struct Report {
    pub package_manager: &'static str,
    pub installed_packages: usize,
    pub lists_newest_index_at: Option<String>,
    pub lists_newest_index_age_seconds: Option<u64>,
    pub upgradable: Vec<Upgrade>,
    pub autoremovable: Vec<Package>,
    pub reboot_required: bool,
    pub reboot_required_packages: Vec<String>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Upgrade {
    pub name: String,
    /// `None` for a package the upgrade would newly install as a dependency.
    pub current: Option<String>,
    pub candidate: String,
    pub security: bool,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Package {
    pub name: String,
    pub version: String,
}

/// Simulates apt operations only (`-s`, no locking); nothing on the system is changed and
/// package lists are not refreshed, so results are as current as the last `apt update`.
fn apt_get_simulate(action: &str) -> Result<String, String> {
    exec::run(
        "apt-get",
        &["--simulate", "-o", "Debug::NoLocking=true", action],
        "apt",
    )
}

pub fn reboot_required() -> bool {
    Path::new(REBOOT_REQUIRED).exists()
}

pub fn check() -> Result<Report, String> {
    if !exec::exists("apt-get") || !exec::exists("dpkg-query") {
        return Err(
            "maintenance check supports apt-based systems (Debian, Ubuntu) only".to_string(),
        );
    }
    let status = exec::run(
        "dpkg-query",
        &["--show", "--showformat=${db:Status-Abbrev}\n"],
        "dpkg",
    )?;
    let lists_newest = lists_mtime();
    let now = SystemTime::now();
    let reboot_required_packages = fs::read_to_string(REBOOT_REQUIRED_PKGS)
        .map(|text| unique_lines(&text))
        .unwrap_or_default();
    Ok(Report {
        package_manager: "apt",
        installed_packages: status.lines().filter(|l| l.starts_with("ii")).count(),
        lists_newest_index_at: lists_newest
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| format::utc_time(d.as_micros() as u64)),
        lists_newest_index_age_seconds: lists_newest
            .and_then(|t| now.duration_since(t).ok())
            .map(|d| d.as_secs()),
        upgradable: parse_upgrades(&apt_get_simulate("dist-upgrade")?)?,
        autoremovable: parse_removals(&apt_get_simulate("autoremove")?)?,
        reboot_required: reboot_required(),
        reboot_required_packages,
    })
}

/// apt sets each list file's mtime to the repository's publication time, not the download
/// time, so this dates the newest index data rather than the last `apt update` run.
fn lists_mtime() -> Option<SystemTime> {
    fs::read_dir(APT_LISTS)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()) && e.file_name() != "lock")
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .max()
}

fn unique_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    lines.sort();
    lines.dedup();
    lines
}

/// Parses `Inst name [current] (candidate Origin:Ver/suite, ... [arch])` lines.
fn parse_upgrades(text: &str) -> Result<Vec<Upgrade>, String> {
    text.lines()
        .filter_map(|line| line.strip_prefix("Inst "))
        .map(|rest| {
            let bad = || format!("unexpected apt-get line: Inst {rest}");
            let (name, rest) = rest.split_once(' ').ok_or_else(bad)?;
            let (current, rest) = match rest.strip_prefix('[') {
                Some(r) => {
                    let (version, r) = r.split_once("] ").ok_or_else(bad)?;
                    (Some(version.to_string()), r)
                }
                None => (None, rest),
            };
            let details = rest
                .strip_prefix('(')
                .and_then(|r| r.split_once(')'))
                .ok_or_else(bad)?
                .0;
            let (candidate, origins) = details.split_once(' ').ok_or_else(bad)?;
            Ok(Upgrade {
                name: name.to_string(),
                current,
                candidate: candidate.to_string(),
                security: origins.split(", ").any(|o| o.contains("-security")),
            })
        })
        .collect()
}

/// Parses `Remv name [version]` lines.
fn parse_removals(text: &str) -> Result<Vec<Package>, String> {
    text.lines()
        .filter_map(|line| line.strip_prefix("Remv "))
        .map(|rest| {
            let (name, version) = rest
                .split_once(" [")
                .and_then(|(n, v)| Some((n, v.split_once(']')?.0)))
                .ok_or_else(|| format!("unexpected apt-get line: Remv {rest}"))?;
            Ok(Package {
                name: name.to_string(),
                version: version.to_string(),
            })
        })
        .collect()
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let lists = match self.lists_newest_index_age_seconds {
            Some(age) => format!("newest index is {} old", format::duration(age)),
            None => "none (run 'apt update')".to_string(),
        };
        let security = self.upgradable.iter().filter(|u| u.security).count();
        writeln!(
            f,
            "{:<18}{} ({} installed)",
            "Package manager", self.package_manager, self.installed_packages
        )?;
        writeln!(f, "{:<18}{lists}", "Package lists")?;
        writeln!(
            f,
            "{:<18}{} ({security} security)",
            "Upgradable",
            self.upgradable.len()
        )?;
        let rows: Vec<Vec<String>> = self
            .upgradable
            .iter()
            .map(|u| {
                vec![
                    format!("  {}", u.name),
                    u.current.clone().unwrap_or_else(|| "(new)".into()),
                    format!("-> {}", u.candidate),
                    if u.security {
                        "security".into()
                    } else {
                        String::new()
                    },
                ]
            })
            .collect();
        if !rows.is_empty() {
            f.write_str(table_body(&rows).as_str())?;
        }
        writeln!(f, "{:<18}{}", "Autoremovable", self.autoremovable.len())?;
        let rows: Vec<Vec<String>> = self
            .autoremovable
            .iter()
            .map(|p| vec![format!("  {}", p.name), p.version.clone()])
            .collect();
        if !rows.is_empty() {
            f.write_str(table_body(&rows).as_str())?;
        }
        let reboot = match (
            self.reboot_required,
            self.reboot_required_packages.is_empty(),
        ) {
            (false, _) => "no".to_string(),
            (true, true) => "yes".to_string(),
            (true, false) => format!("yes ({})", self.reboot_required_packages.join(", ")),
        };
        writeln!(f, "{:<18}{reboot}", "Reboot required")
    }
}

/// A table without its header line, for indented sub-lists.
fn table_body(rows: &[Vec<String>]) -> String {
    let headers = vec![""; rows[0].len()];
    let table = format::table(&headers, rows);
    table
        .split_once('\n')
        .map_or(String::new(), |(_, body)| body.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_upgrade_lines() {
        let text = "\
NOTE: This is only a simulation!
Inst dpkg [1.21.1ubuntu2.6] (1.21.1ubuntu2.7 Ubuntu:22.04/jammy-updates, Ubuntu:22.04/jammy-security [amd64])
Conf dpkg (1.21.1ubuntu2.7 Ubuntu:22.04/jammy-updates, Ubuntu:22.04/jammy-security [amd64])
Inst tzdata [2024a-0+deb12u1] (2025b-0+deb12u1 Debian:12.11/stable-updates [all])
Inst linux-image-6.1.0-37-amd64 (6.1.140-1 Debian:12.11/stable, Debian-Security:12/stable-security [amd64]) []
";
        assert_eq!(
            parse_upgrades(text).unwrap(),
            vec![
                Upgrade {
                    name: "dpkg".into(),
                    current: Some("1.21.1ubuntu2.6".into()),
                    candidate: "1.21.1ubuntu2.7".into(),
                    security: true,
                },
                Upgrade {
                    name: "tzdata".into(),
                    current: Some("2024a-0+deb12u1".into()),
                    candidate: "2025b-0+deb12u1".into(),
                    security: false,
                },
                Upgrade {
                    name: "linux-image-6.1.0-37-amd64".into(),
                    current: None,
                    candidate: "6.1.140-1".into(),
                    security: true,
                },
            ]
        );
    }

    #[test]
    fn rejects_malformed_upgrade_line() {
        assert!(parse_upgrades("Inst foo [1.0] 2.0").is_err());
        assert!(parse_upgrades("Inst foo").is_err());
    }

    #[test]
    fn parses_removal_lines() {
        let text =
            "The following packages will be REMOVED:\n  less\nRemv less [590-1ubuntu0.22.04.3]\n";
        assert_eq!(
            parse_removals(text).unwrap(),
            vec![Package {
                name: "less".into(),
                version: "590-1ubuntu0.22.04.3".into()
            }]
        );
        assert!(parse_removals("Remv less").is_err());
    }

    #[test]
    fn reboot_packages_are_unique() {
        assert_eq!(
            unique_lines("linux-base\n\nlinux-base\nlibc6\n"),
            vec!["libc6", "linux-base"]
        );
    }

    #[test]
    fn report_lists_details() {
        let report = Report {
            package_manager: "apt",
            installed_packages: 10,
            lists_newest_index_at: None,
            lists_newest_index_age_seconds: None,
            upgradable: vec![Upgrade {
                name: "openssl".into(),
                current: Some("3.0.1".into()),
                candidate: "3.0.2".into(),
                security: true,
            }],
            autoremovable: vec![],
            reboot_required: true,
            reboot_required_packages: vec!["linux-base".into()],
        };
        let text = report.to_string();
        assert!(text.contains("none (run 'apt update')"), "{text}");
        assert!(text.contains("Upgradable        1 (1 security)"), "{text}");
        assert!(
            text.contains("  openssl  3.0.1  -> 3.0.2  security"),
            "{text}"
        );
        assert!(text.contains("Autoremovable     0"), "{text}");
        assert!(
            text.contains("Reboot required   yes (linux-base)"),
            "{text}"
        );
    }
}

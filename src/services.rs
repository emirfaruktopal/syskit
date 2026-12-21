use std::fmt;

use serde::Serialize;

use crate::exec;
use crate::format;

const STATUS_PROPERTIES: &str = "Id,Description,LoadState,UnitFileState,ActiveState,SubState,\
                                 MainPID,StateChangeTimestamp,FragmentPath";

#[derive(Serialize, Debug, PartialEq)]
pub struct Service {
    pub unit: String,
    pub load: String,
    pub active: String,
    pub sub: String,
    pub description: String,
}

#[derive(Serialize)]
#[serde(transparent)]
pub struct Services(pub Vec<Service>);

#[derive(Serialize, Debug, PartialEq)]
pub struct Status {
    pub unit: String,
    pub description: String,
    pub load_state: String,
    pub unit_file_state: Option<String>,
    pub active_state: String,
    pub sub_state: String,
    pub main_pid: Option<u32>,
    pub since: Option<String>,
    pub unit_file: Option<String>,
}

#[derive(Serialize, Debug, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Start,
    Stop,
    Restart,
}

impl Action {
    pub fn verb(self) -> &'static str {
        match self {
            Action::Start => "start",
            Action::Stop => "stop",
            Action::Restart => "restart",
        }
    }
}

#[derive(Serialize, Debug, PartialEq)]
pub struct State {
    pub active_state: String,
    pub sub_state: String,
    pub main_pid: Option<u32>,
}

impl From<&Status> for State {
    fn from(s: &Status) -> Self {
        State {
            active_state: s.active_state.clone(),
            sub_state: s.sub_state.clone(),
            main_pid: s.main_pid,
        }
    }
}

#[derive(Serialize)]
pub struct Change {
    pub unit: String,
    pub action: Action,
    pub before: State,
    pub after: State,
}

fn systemctl(args: &[&str]) -> Result<String, String> {
    exec::run("systemctl", args, "systemd")
}

/// Without `all`, systemd lists only active, failed or pending units.
pub fn list(all: bool) -> Result<Services, String> {
    let mut args = vec![
        "list-units",
        "--type=service",
        "--plain",
        "--no-legend",
        "--no-pager",
    ];
    if all {
        args.push("--all");
    }
    parse_units(&systemctl(&args)?).map(Services)
}

pub fn failed() -> Result<Services, String> {
    let args = [
        "list-units",
        "--type=service",
        "--state=failed",
        "--plain",
        "--no-legend",
        "--no-pager",
    ];
    parse_units(&systemctl(&args)?).map(Services)
}

/// State of `unit`; an unknown unit has `load_state` "not-found" rather than an error.
pub fn show(unit: &str) -> Result<Status, String> {
    let property = format!("--property={STATUS_PROPERTIES}");
    // "--" stops option parsing, so a unit name starting with "-" is not read as a flag.
    let text = systemctl(&["show", "--no-pager", &property, "--", unit])?;
    parse_show(&text)
}

pub fn status(unit: &str) -> Result<Status, String> {
    let status = show(unit)?;
    if status.load_state == "not-found" {
        return Err(format!("unit '{}' not found", status.unit));
    }
    Ok(status)
}

/// Checks that `action` can be attempted on `unit` and returns its current state, so the
/// caller can show it when asking for confirmation. Nothing is changed here.
pub fn prepare(action: Action, unit: &str) -> Result<Status, String> {
    if !exec::is_root() {
        return Err(format!(
            "'services {}' changes the system and requires root; run it with sudo",
            action.verb()
        ));
    }
    status(unit)
}

pub fn confirmation_question(action: Action, before: &Status) -> String {
    format!(
        "{} {} (currently {} ({}))?",
        action.verb(),
        before.unit,
        before.active_state,
        before.sub_state
    )
}

/// Performs `action` on the unit described by `before` (from [`prepare`]).
pub fn apply(action: Action, before: &Status) -> Result<Change, String> {
    // --no-ask-password: fail instead of waiting for an interactive polkit prompt.
    systemctl(&[action.verb(), "--no-ask-password", "--", &before.unit])?;
    let after = show(&before.unit)?;
    Ok(Change {
        unit: before.unit.clone(),
        action,
        before: before.into(),
        after: (&after).into(),
    })
}

/// Splits off `n` whitespace-separated fields and returns them with the untouched rest
/// of the line, so a free-text last column keeps its inner spacing.
fn split_fields(line: &str, n: usize) -> Option<(Vec<&str>, &str)> {
    let mut rest = line.trim_start();
    let mut fields = Vec::with_capacity(n);
    for _ in 0..n {
        if rest.is_empty() {
            return None;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        fields.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    Some((fields, rest.trim_end()))
}

fn parse_units(text: &str) -> Result<Vec<Service>, String> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let (fields, description) = split_fields(line, 4)
                .ok_or_else(|| format!("unexpected 'systemctl list-units' line: {line}"))?;
            Ok(Service {
                unit: fields[0].to_string(),
                load: fields[1].to_string(),
                active: fields[2].to_string(),
                sub: fields[3].to_string(),
                description: description.to_string(),
            })
        })
        .collect()
}

fn parse_show(text: &str) -> Result<Status, String> {
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(str::to_string)
    };
    let optional = |key: &str| value(key).filter(|v| !v.is_empty());
    let required =
        |key: &str| value(key).ok_or_else(|| format!("'systemctl show' output lacks {key}"));
    Ok(Status {
        unit: required("Id")?,
        description: value("Description").unwrap_or_default(),
        load_state: required("LoadState")?,
        unit_file_state: optional("UnitFileState"),
        active_state: required("ActiveState")?,
        sub_state: value("SubState").unwrap_or_default(),
        main_pid: optional("MainPID")
            .and_then(|p| p.parse().ok())
            .filter(|&p| p != 0),
        since: optional("StateChangeTimestamp"),
        unit_file: optional("FragmentPath"),
    })
}

impl fmt::Display for Services {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rows: Vec<Vec<String>> = self
            .0
            .iter()
            .map(|s| {
                vec![
                    s.unit.clone(),
                    s.load.clone(),
                    s.active.clone(),
                    s.sub.clone(),
                    s.description.clone(),
                ]
            })
            .collect();
        f.write_str(&format::table(
            &["Unit", "Load", "Active", "Sub", "Description"],
            &rows,
        ))
    }
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.active_state, self.sub_state)?;
        if let Some(pid) = self.main_pid {
            write!(f, ", PID {pid}")?;
        }
        Ok(())
    }
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "{} {}: {} -> {}",
            self.action.verb(),
            self.unit,
            self.before,
            self.after
        )
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let or_dash = |v: &Option<String>| v.clone().unwrap_or_else(|| "-".into());
        let loaded = match &self.unit_file_state {
            Some(state) => format!("{} ({state})", self.load_state),
            None => self.load_state.clone(),
        };
        let mut active = format!("{} ({})", self.active_state, self.sub_state);
        if let Some(since) = &self.since {
            active.push_str(&format!(" since {since}"));
        }
        writeln!(f, "{:<13}{}", "Unit", self.unit)?;
        writeln!(f, "{:<13}{}", "Description", self.description)?;
        writeln!(f, "{:<13}{loaded}", "Loaded")?;
        writeln!(f, "{:<13}{active}", "Active")?;
        writeln!(
            f,
            "{:<13}{}",
            "Main PID",
            self.main_pid.map_or("-".into(), |p| p.to_string())
        )?;
        writeln!(f, "{:<13}{}", "Unit file", or_dash(&self.unit_file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unit_lines_keeping_description_spacing() {
        let text = "\
accounts-daemon.service   loaded    active   running Accounts Service
nginx.service             loaded    failed   failed  A high  performance web server
gone.service              not-found inactive dead
";
        let units = parse_units(text).unwrap();
        assert_eq!(units.len(), 3);
        assert_eq!(
            units[1],
            Service {
                unit: "nginx.service".into(),
                load: "loaded".into(),
                active: "failed".into(),
                sub: "failed".into(),
                description: "A high  performance web server".into(),
            }
        );
        assert_eq!(units[2].description, "");
    }

    #[test]
    fn empty_unit_list_is_ok() {
        assert_eq!(parse_units("\n").unwrap(), vec![]);
    }

    #[test]
    fn rejects_short_unit_line() {
        assert!(parse_units("nginx.service loaded active").is_err());
    }

    #[test]
    fn parses_show_output() {
        let text = "Id=ssh.service\nDescription=OpenBSD Secure Shell server\nLoadState=loaded\n\
                    ActiveState=active\nSubState=running\nFragmentPath=/lib/systemd/system/ssh.service\n\
                    UnitFileState=enabled\nStateChangeTimestamp=Mon 2026-12-21 11:36:47 +03\nMainPID=812\n";
        assert_eq!(
            parse_show(text).unwrap(),
            Status {
                unit: "ssh.service".into(),
                description: "OpenBSD Secure Shell server".into(),
                load_state: "loaded".into(),
                unit_file_state: Some("enabled".into()),
                active_state: "active".into(),
                sub_state: "running".into(),
                main_pid: Some(812),
                since: Some("Mon 2026-12-21 11:36:47 +03".into()),
                unit_file: Some("/lib/systemd/system/ssh.service".into()),
            }
        );
    }

    #[test]
    fn show_treats_empty_and_zero_values_as_absent() {
        let text = "Id=x.service\nLoadState=loaded\nActiveState=inactive\nSubState=dead\n\
                    MainPID=0\nStateChangeTimestamp=\nUnitFileState=\n";
        let status = parse_show(text).unwrap();
        assert_eq!(status.main_pid, None);
        assert_eq!(status.since, None);
        assert_eq!(status.unit_file_state, None);
    }

    #[test]
    fn show_requires_core_fields() {
        let err = parse_show("Id=x.service\n").unwrap_err();
        assert!(err.contains("LoadState"), "{err}");
    }
}

use std::fmt;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde::Serialize;

use crate::exec;
use crate::format;
use crate::services;

// Absolute path: /usr/sbin is often missing from non-root users' PATH on Debian.
const SSHD: &str = "/usr/sbin/sshd";
const UFW_CONF: &str = "/etc/ufw/ufw.conf";

#[derive(Serialize, Debug, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Pass,
    Warn,
    Info,
    Skipped,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Check {
    pub id: &'static str,
    pub outcome: Outcome,
    pub detail: String,
}

#[derive(Serialize)]
#[serde(transparent)]
pub struct Audit(Vec<Check>);

fn check(id: &'static str, outcome: Outcome, detail: impl Into<String>) -> Check {
    Check {
        id,
        outcome,
        detail: detail.into(),
    }
}

fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() == 0 }
}

/// Runs read-only checks. Checks whose data only root can read are reported as skipped.
pub fn audit() -> Audit {
    let root = is_root();
    let mut checks = ssh_checks(root);
    checks.push(ufw_check(fs::read_to_string(UFW_CONF).ok().as_deref()));
    checks.push(fail2ban_check(services::show("fail2ban.service")));
    match fs::read_to_string("/etc/passwd") {
        Ok(passwd) => checks.push(uid0_check(&passwd)),
        Err(e) => checks.push(check(
            "users.uid0",
            Outcome::Skipped,
            format!("cannot read /etc/passwd: {e}"),
        )),
    }
    checks.push(match fs::read_to_string("/etc/shadow") {
        Ok(shadow) => empty_password_check(&shadow),
        Err(_) if !root => check(
            "users.empty_passwords",
            Outcome::Skipped,
            "needs root (/etc/shadow)",
        ),
        Err(e) => check(
            "users.empty_passwords",
            Outcome::Skipped,
            format!("cannot read /etc/shadow: {e}"),
        ),
    });
    if let Ok(group) = fs::read_to_string("/etc/group") {
        checks.push(admin_members_check(&group));
    }
    checks.push(mode_check("files.shadow_mode", "/etc/shadow", 0o007));
    checks.push(mode_check("files.passwd_mode", "/etc/passwd", 0o022));
    checks.push(mode_check("files.group_mode", "/etc/group", 0o022));
    Audit(checks)
}

fn ssh_checks(root: bool) -> Vec<Check> {
    let skipped = |detail: String| vec![check("ssh", Outcome::Skipped, detail)];
    if !Path::new(SSHD).exists() {
        return skipped("OpenSSH server not installed".into());
    }
    if !root {
        return skipped("needs root (sshd -T reads host keys)".into());
    }
    // sshd -T prints the effective configuration after all Include files are applied.
    match exec::run(SSHD, &["-T"], "openssh-server") {
        Ok(text) => parse_sshd_config(&text),
        Err(e) => skipped(e),
    }
}

fn parse_sshd_config(text: &str) -> Vec<Check> {
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix(' '))
            .map(str::trim)
            .unwrap_or("unknown")
            .to_string()
    };
    let root_login = value("permitrootlogin");
    let password = value("passwordauthentication");
    let empty = value("permitemptypasswords");
    vec![
        check(
            "ssh.permit_root_login",
            if root_login == "yes" {
                Outcome::Warn
            } else {
                Outcome::Pass
            },
            format!("PermitRootLogin {root_login}"),
        ),
        check(
            "ssh.password_authentication",
            if password == "yes" {
                Outcome::Warn
            } else {
                Outcome::Pass
            },
            format!("PasswordAuthentication {password}"),
        ),
        check(
            "ssh.permit_empty_passwords",
            if empty == "yes" {
                Outcome::Warn
            } else {
                Outcome::Pass
            },
            format!("PermitEmptyPasswords {empty}"),
        ),
    ]
}

/// Reads the configured state from ufw.conf, which unlike `ufw status` needs no root.
fn ufw_check(conf: Option<&str>) -> Check {
    let Some(conf) = conf else {
        return check("firewall.ufw", Outcome::Info, "ufw not installed");
    };
    let enabled = conf
        .lines()
        .find_map(|line| line.trim().strip_prefix("ENABLED="))
        .map(|v| v.trim().trim_matches('"').eq_ignore_ascii_case("yes"))
        .unwrap_or(false);
    if enabled {
        check(
            "firewall.ufw",
            Outcome::Pass,
            "ufw enabled (ENABLED=yes in /etc/ufw/ufw.conf)",
        )
    } else {
        check(
            "firewall.ufw",
            Outcome::Warn,
            "ufw installed but not enabled",
        )
    }
}

fn fail2ban_check(state: Result<services::Status, String>) -> Check {
    match state {
        Err(e) => check("fail2ban", Outcome::Skipped, e),
        Ok(s) if s.load_state == "not-found" => {
            check("fail2ban", Outcome::Info, "fail2ban not installed")
        }
        Ok(s) if s.active_state == "active" => {
            check("fail2ban", Outcome::Pass, "fail2ban service active")
        }
        Ok(s) => check(
            "fail2ban",
            Outcome::Warn,
            format!(
                "fail2ban installed but {} ({})",
                s.active_state, s.sub_state
            ),
        ),
    }
}

fn uid0_check(passwd: &str) -> Check {
    let extra: Vec<&str> = passwd
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            (fields.len() > 2 && fields[2] == "0" && fields[0] != "root").then_some(fields[0])
        })
        .collect();
    if extra.is_empty() {
        check("users.uid0", Outcome::Pass, "only root has UID 0")
    } else {
        check(
            "users.uid0",
            Outcome::Warn,
            format!("other UID 0 accounts: {}", extra.join(", ")),
        )
    }
}

fn empty_password_check(shadow: &str) -> Check {
    let empty: Vec<&str> = shadow
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?;
            fields.next()?.is_empty().then_some(name)
        })
        .collect();
    if empty.is_empty() {
        check(
            "users.empty_passwords",
            Outcome::Pass,
            "no accounts with an empty password",
        )
    } else {
        check(
            "users.empty_passwords",
            Outcome::Warn,
            format!("accounts with an empty password: {}", empty.join(", ")),
        )
    }
}

/// Members of the groups that grant sudo by default on Debian (sudo) and Ubuntu (sudo, admin).
fn admin_members_check(group: &str) -> Check {
    let mut members: Vec<&str> = group
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            (fields.len() == 4 && ["sudo", "admin"].contains(&fields[0])).then_some(fields[3])
        })
        .flat_map(|list| list.split(',').filter(|m| !m.is_empty()))
        .collect();
    members.sort_unstable();
    members.dedup();
    let detail = if members.is_empty() {
        "no members in sudo/admin groups".to_string()
    } else {
        format!("sudo/admin group members: {}", members.join(", "))
    };
    check("users.sudo_members", Outcome::Info, detail)
}

fn mode_check(id: &'static str, path: &str, forbidden: u32) -> Check {
    match fs::metadata(path) {
        Ok(meta) => mode_outcome(id, path, meta.permissions().mode() & 0o7777, forbidden),
        Err(e) => check(id, Outcome::Skipped, format!("cannot stat {path}: {e}")),
    }
}

fn mode_outcome(id: &'static str, path: &str, mode: u32, forbidden: u32) -> Check {
    if mode & forbidden == 0 {
        check(id, Outcome::Pass, format!("{path} mode {mode:04o}"))
    } else {
        check(
            id,
            Outcome::Warn,
            format!("{path} mode {mode:04o} is too permissive"),
        )
    }
}

impl fmt::Display for Audit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = |o: Outcome| match o {
            Outcome::Pass => "PASS",
            Outcome::Warn => "WARN",
            Outcome::Info => "INFO",
            Outcome::Skipped => "SKIP",
        };
        let rows: Vec<Vec<String>> = self
            .0
            .iter()
            .map(|c| {
                vec![
                    label(c.outcome).to_string(),
                    c.id.to_string(),
                    c.detail.clone(),
                ]
            })
            .collect();
        f.write_str(&format::table(&["Status", "Check", "Detail"], &rows))?;
        let count = |o: Outcome| self.0.iter().filter(|c| c.outcome == o).count();
        writeln!(
            f,
            "\n{} passed, {} warnings, {} skipped",
            count(Outcome::Pass),
            count(Outcome::Warn),
            count(Outcome::Skipped)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcomes(checks: &[Check]) -> Vec<(&str, Outcome)> {
        checks.iter().map(|c| (c.id, c.outcome)).collect()
    }

    #[test]
    fn sshd_config_flags_risky_settings() {
        let text =
            "port 22\npermitrootlogin yes\npasswordauthentication yes\npermitemptypasswords no\n";
        assert_eq!(
            outcomes(&parse_sshd_config(text)),
            vec![
                ("ssh.permit_root_login", Outcome::Warn),
                ("ssh.password_authentication", Outcome::Warn),
                ("ssh.permit_empty_passwords", Outcome::Pass),
            ]
        );
    }

    #[test]
    fn sshd_config_accepts_key_only_root_login() {
        let checks =
            parse_sshd_config("permitrootlogin prohibit-password\npasswordauthentication no\n");
        assert_eq!(checks[0].outcome, Outcome::Pass);
        assert_eq!(checks[0].detail, "PermitRootLogin prohibit-password");
        assert_eq!(checks[1].outcome, Outcome::Pass);
        assert_eq!(checks[2].detail, "PermitEmptyPasswords unknown");
    }

    #[test]
    fn ufw_states() {
        assert_eq!(ufw_check(None).outcome, Outcome::Info);
        assert_eq!(
            ufw_check(Some("# comment\nENABLED=yes\n")).outcome,
            Outcome::Pass
        );
        assert_eq!(ufw_check(Some("ENABLED=no\n")).outcome, Outcome::Warn);
        assert_eq!(ufw_check(Some("LOGLEVEL=low\n")).outcome, Outcome::Warn);
    }

    fn unit(load: &str, active: &str) -> services::Status {
        services::Status {
            unit: "fail2ban.service".into(),
            description: String::new(),
            load_state: load.into(),
            unit_file_state: None,
            active_state: active.into(),
            sub_state: "dead".into(),
            main_pid: None,
            since: None,
            unit_file: None,
        }
    }

    #[test]
    fn fail2ban_states() {
        assert_eq!(
            fail2ban_check(Ok(unit("not-found", "inactive"))).outcome,
            Outcome::Info
        );
        assert_eq!(
            fail2ban_check(Ok(unit("loaded", "active"))).outcome,
            Outcome::Pass
        );
        assert_eq!(
            fail2ban_check(Ok(unit("loaded", "inactive"))).outcome,
            Outcome::Warn
        );
        assert_eq!(
            fail2ban_check(Err("no systemd".into())).outcome,
            Outcome::Skipped
        );
    }

    #[test]
    fn detects_extra_uid0_accounts() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\ntoor:x:0:0::/root:/bin/sh\nalice:x:1000:1000::/home/alice:/bin/bash\n";
        let result = uid0_check(passwd);
        assert_eq!(result.outcome, Outcome::Warn);
        assert_eq!(result.detail, "other UID 0 accounts: toor");
        assert_eq!(
            uid0_check("root:x:0:0::/root:/bin/bash\n").outcome,
            Outcome::Pass
        );
    }

    #[test]
    fn detects_empty_passwords_but_not_locked_accounts() {
        let shadow = "root:$y$hash:19000:0:99999:7:::\ndaemon:*:19000::::::\nbob::19000::::::\nlocked:!:19000::::::\n";
        let result = empty_password_check(shadow);
        assert_eq!(result.outcome, Outcome::Warn);
        assert_eq!(result.detail, "accounts with an empty password: bob");
    }

    #[test]
    fn lists_sudo_and_admin_members() {
        let group = "root:x:0:\nsudo:x:27:alice,bob\nadmin:x:116:bob\nusers:x:100:carol\n";
        assert_eq!(
            admin_members_check(group).detail,
            "sudo/admin group members: alice, bob"
        );
        assert_eq!(
            admin_members_check("sudo:x:27:\n").detail,
            "no members in sudo/admin groups"
        );
    }

    #[test]
    fn mode_outcomes() {
        assert_eq!(
            mode_outcome("x", "/etc/shadow", 0o640, 0o007).outcome,
            Outcome::Pass
        );
        assert_eq!(
            mode_outcome("x", "/etc/shadow", 0o644, 0o007).outcome,
            Outcome::Warn
        );
        assert_eq!(
            mode_outcome("x", "/etc/passwd", 0o644, 0o022).outcome,
            Outcome::Pass
        );
        let result = mode_outcome("x", "/etc/passwd", 0o666, 0o022);
        assert_eq!(result.detail, "/etc/passwd mode 0666 is too permissive");
    }
}

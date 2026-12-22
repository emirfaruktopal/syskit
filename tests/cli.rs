use std::process::Command;

fn syskit(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_syskit"))
        .args(args)
        .output()
        .expect("failed to run syskit")
}

#[test]
fn help_lists_modules() {
    let out = syskit(&["--help"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("system"));
}

#[test]
fn module_help_lists_commands() {
    let out = syskit(&["system", "--help"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("info"));
}

#[test]
fn unknown_command_fails_with_usage_error() {
    let out = syskit(&["system", "nope"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn system_info_human_output() {
    let out = syskit(&["system", "info"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    for label in ["Hostname", "Kernel", "Uptime", "Memory"] {
        assert!(text.contains(label), "missing {label} in:\n{text}");
    }
}

#[test]
fn system_info_json_output() {
    let out = syskit(&["system", "info", "--json"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
    assert!(value["kernel"].is_string());
    assert!(value["memory"]["total_bytes"].as_u64().unwrap() > 0);
    assert_eq!(value["load_average"].as_array().unwrap().len(), 3);
}

fn json(args: &[&str]) -> serde_json::Value {
    let out = syskit(args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("valid JSON")
}

fn has_root(value: &serde_json::Value) -> bool {
    value
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["mount_point"] == "/")
}

#[test]
fn disk_usage_all_includes_root() {
    let value = json(&["disk", "usage", "--all", "--json"]);
    assert!(has_root(&value), "{value}");
    let root = value
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["mount_point"] == "/")
        .unwrap();
    assert!(root["size_bytes"].as_u64().unwrap() > 0);
}

#[test]
fn disk_inodes_all_includes_root() {
    assert!(has_root(&json(&["disk", "inodes", "--all", "--json"])));
}

#[test]
fn disk_mounts_all_includes_root_and_proc() {
    let value = json(&["disk", "mounts", "--all", "--json"]);
    assert!(has_root(&value));
    assert!(
        value
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["fstype"] == "proc")
    );
}

#[test]
fn disk_mounts_hides_pseudo_by_default() {
    let value = json(&["disk", "mounts", "--json"]);
    assert!(
        !value
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["fstype"] == "proc")
    );
}

#[test]
fn disk_usage_human_output_has_header() {
    let out = syskit(&["disk", "usage"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("Filesystem"));
}

/// `ip` and `ss` come from iproute2, which minimal systems and containers may lack. Without
/// it the command must fail with a clear message instead of output.
fn json_or_missing_iproute2(args: &[&str]) -> Option<serde_json::Value> {
    if Command::new("ip").arg("-V").output().is_ok() {
        return Some(json(args));
    }
    let out = syskit(args);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("install package 'iproute2'"), "{stderr}");
    None
}

#[test]
fn network_interfaces_include_loopback() {
    let Some(value) = json_or_missing_iproute2(&["network", "interfaces", "--json"]) else {
        return;
    };
    let lo = value
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "lo")
        .expect("lo interface");
    assert!(lo["mtu"].as_u64().unwrap() > 0);
}

#[test]
fn network_ports_returns_list() {
    let Some(value) = json_or_missing_iproute2(&["network", "ports", "--json"]) else {
        return;
    };
    for port in value.as_array().unwrap() {
        assert!(
            port["protocol"] == "tcp" || port["protocol"] == "udp",
            "{port}"
        );
        assert!(port["port"].is_u64());
    }
}

/// Without `systemctl`, or in a container not booted with systemd, services commands must
/// fail with an error instead of output.
fn json_or_no_systemd(args: &[&str]) -> Option<serde_json::Value> {
    let has_systemctl = Command::new("systemctl").arg("--version").output().is_ok();
    if has_systemctl && std::path::Path::new("/run/systemd/system").exists() {
        return Some(json(args));
    }
    let out = syskit(args);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.starts_with("syskit: error:"), "{stderr}");
    if !has_systemctl {
        assert!(stderr.contains("install package 'systemd'"), "{stderr}");
    }
    None
}

#[test]
fn services_list_returns_service_units() {
    let Some(value) = json_or_no_systemd(&["services", "list", "--json"]) else {
        return;
    };
    let units = value.as_array().unwrap();
    assert!(!units.is_empty());
    for unit in units {
        assert!(
            unit["unit"].as_str().unwrap().ends_with(".service"),
            "{unit}"
        );
    }
}

#[test]
fn services_failed_returns_list() {
    if let Some(value) = json_or_no_systemd(&["services", "failed", "--json"]) {
        for unit in value.as_array().unwrap() {
            assert_eq!(unit["active"], "failed");
        }
    }
}

#[test]
fn services_status_of_journald() {
    let Some(value) = json_or_no_systemd(&["services", "status", "systemd-journald", "--json"])
    else {
        return;
    };
    assert_eq!(value["unit"], "systemd-journald.service");
    assert_eq!(value["load_state"], "loaded");
}

#[test]
fn services_status_of_unknown_unit_fails() {
    let out = syskit(&["services", "status", "syskit-no-such-unit"]);
    assert_eq!(out.status.code(), Some(1));
    if std::path::Path::new("/run/systemd/system").exists() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("unit 'syskit-no-such-unit.service' not found"),
            "{stderr}"
        );
    }
}

fn json_or_no_journalctl(args: &[&str]) -> Option<serde_json::Value> {
    if Command::new("journalctl").arg("--version").output().is_ok() {
        return Some(json(args));
    }
    let out = syskit(args);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("install package 'systemd'"), "{stderr}");
    None
}

#[test]
fn logs_errors_only_contain_error_priorities() {
    let Some(value) = json_or_no_journalctl(&["logs", "errors", "-n", "20", "--json"]) else {
        return;
    };
    let entries = value.as_array().unwrap();
    assert!(entries.len() <= 20);
    for entry in entries {
        let priority = entry["priority"].as_str().unwrap();
        assert!(
            ["emerg", "alert", "crit", "err"].contains(&priority),
            "{entry}"
        );
        assert!(entry["time"].as_str().unwrap().ends_with('Z'));
    }
}

#[test]
fn logs_service_of_unknown_unit_is_empty() {
    if let Some(value) =
        json_or_no_journalctl(&["logs", "service", "syskit-no-such-unit", "--json"])
    {
        assert_eq!(value, serde_json::json!([]));
    }
}

#[test]
fn logs_rejects_zero_lines() {
    assert_eq!(
        syskit(&["logs", "errors", "-n", "0"]).status.code(),
        Some(2)
    );
}

#[test]
fn maintenance_check_reports_or_rejects_non_apt_systems() {
    let apt = std::path::Path::new("/usr/bin/apt-get").exists();
    if !apt {
        let out = syskit(&["maintenance", "check"]);
        assert_eq!(out.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("apt-based systems"), "{stderr}");
        return;
    }
    let value = json(&["maintenance", "check", "--json"]);
    assert_eq!(value["package_manager"], "apt");
    assert!(value["installed_packages"].as_u64().unwrap() > 0);
    assert!(value["upgradable"].is_array());
    assert!(value["autoremovable"].is_array());
    assert!(value["reboot_required"].is_boolean());
}

#[test]
fn closed_stdout_pipe_is_not_an_error() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_syskit"))
        .args(["disk", "mounts", "--all", "--json"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("failed to run syskit");
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

#[test]
fn security_audit_reports_known_checks() {
    let value = json(&["security", "audit", "--json"]);
    let checks = value.as_array().unwrap();
    for check in checks {
        let outcome = check["outcome"].as_str().unwrap();
        assert!(
            ["pass", "warn", "info", "skipped"].contains(&outcome),
            "{check}"
        );
    }
    let ids: Vec<&str> = checks.iter().map(|c| c["id"].as_str().unwrap()).collect();
    for id in [
        "users.uid0",
        "files.shadow_mode",
        "files.passwd_mode",
        "firewall.ufw",
    ] {
        assert!(ids.contains(&id), "missing {id} in {ids:?}");
    }
}

#[test]
fn service_changes_require_root_and_change_nothing_otherwise() {
    let is_root = Command::new("id")
        .arg("-u")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "0")
        .unwrap_or(false);
    if is_root {
        return;
    }
    for action in ["start", "stop", "restart"] {
        let out = syskit(&["services", action, "syskit-no-such-unit", "--yes"]);
        assert_eq!(out.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("requires root"), "{stderr}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn service_change_help_marks_it_as_changing_the_system() {
    let out = syskit(&["services", "--help"]);
    let text = String::from_utf8_lossy(&out.stdout);
    for action in ["start", "stop", "restart"] {
        let line = text
            .lines()
            .find(|l| l.trim_start().starts_with(action))
            .unwrap();
        assert!(line.contains("changes the system"), "{line}");
    }
}

/// Every command listed by `--help` must be documented in the man page.
#[test]
fn processes_list_sorts_and_limits() {
    let list = json(&["--json", "processes", "list", "--sort", "memory", "-n", "3"]);
    let list = list.as_array().unwrap();
    assert!(!list.is_empty() && list.len() <= 3, "{list:?}");
    let memory: Vec<u64> = list
        .iter()
        .map(|p| p["memory_bytes"].as_u64().unwrap())
        .collect();
    assert!(memory.windows(2).all(|w| w[0] >= w[1]), "{memory:?}");
    for key in ["pid", "user", "state", "cpu_percent", "command"] {
        assert!(list[0].get(key).is_some(), "missing {key}");
    }
    let text = String::from_utf8(syskit(&["processes", "list", "-n", "1"]).stdout).unwrap();
    assert!(text.starts_with("PID"), "{text}");
    assert_eq!(
        syskit(&["processes", "list", "-n", "0"]).status.code(),
        Some(2)
    );
}

#[test]
fn man_page_documents_every_command() {
    let man = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/man/syskit.1"))
        .expect("man/syskit.1");
    let commands = |args: &[&str]| -> Vec<String> {
        let help = String::from_utf8(syskit(args).stdout).unwrap();
        help.split("Commands:\n")
            .nth(1)
            .unwrap_or("")
            .lines()
            .take_while(|l| l.starts_with("  "))
            .filter_map(|l| l.split_whitespace().next())
            .filter(|c| *c != "help")
            .map(String::from)
            .collect()
    };
    let modules = commands(&["--help"]);
    assert!(modules.len() >= 7, "{modules:?}");
    for module in modules {
        let subcommands = commands(&[&module, "--help"]);
        if subcommands.is_empty() {
            let entry = format!("syskit {module}");
            assert!(man.contains(&entry), "man page lacks '{entry}'");
        }
        for command in subcommands {
            let entry = format!("syskit {module} {command}");
            assert!(man.contains(&entry), "man page lacks '{entry}'");
        }
    }
}

#[test]
fn ui_needs_a_terminal_and_no_args_keeps_usage_error_in_scripts() {
    let out = syskit(&["ui"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("needs a terminal"));
    assert!(out.stdout.is_empty());

    let out = syskit(&[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Usage"));
}

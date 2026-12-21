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

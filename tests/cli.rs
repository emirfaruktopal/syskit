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

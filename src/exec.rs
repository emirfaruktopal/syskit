use std::io;
use std::process::Command;

/// Runs `program` with `args` passed as separate argv entries (never through a shell) and
/// returns stdout. `package` names the Debian package to suggest when the tool is missing.
/// Stderr of a successful run is forwarded as warnings (e.g. journalctl's notice that the
/// caller cannot see system logs), so partial results are never shown as complete.
pub fn run(program: &str, args: &[&str], package: &str) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => {
                format!("required command '{program}' not found (install package '{package}')")
            }
            _ => format!("cannot run '{program}': {e}"),
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "'{program}' failed ({}): {}",
            output.status,
            stderr.trim()
        ));
    }
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        if !line.trim().is_empty() {
            eprintln!("syskit: warning: {program}: {line}");
        }
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() == 0 }
}

/// Whether `program` is an executable file in some `PATH` directory.
pub fn exists(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| {
            std::fs::metadata(dir.join(program))
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_programs_on_path() {
        assert!(exists("sh"));
        assert!(!exists("syskit-no-such-command"));
    }

    #[test]
    fn returns_stdout_and_passes_args_verbatim() {
        assert_eq!(
            run("printf", &["%s|", "a b", "$HOME;x"], "coreutils"),
            Ok("a b|$HOME;x|".into())
        );
    }

    #[test]
    fn reports_missing_command_with_package() {
        let err = run("syskit-no-such-command", &[], "some-pkg").unwrap_err();
        assert!(
            err.contains("not found") && err.contains("some-pkg"),
            "{err}"
        );
    }

    #[test]
    fn reports_failure_with_stderr() {
        let err = run("ls", &["/nonexistent/syskit-test"], "coreutils").unwrap_err();
        assert!(
            err.contains("'ls' failed") && err.contains("No such file"),
            "{err}"
        );
    }
}

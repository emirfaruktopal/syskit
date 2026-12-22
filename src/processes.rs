use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::format;

/// CPU use is measured between two readings this far apart.
const SAMPLE_TIME: Duration = Duration::from_millis(500);

#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct Process {
    pub pid: u32,
    pub parent_pid: u32,
    pub user: String,
    pub state: char,
    /// Share of one CPU, as in `top`: a process busy on two CPUs shows 200.
    pub cpu_percent: f64,
    pub memory_bytes: u64,
    pub threads: u32,
    /// Clock ticks after boot; with `pid` it identifies a process even if the PID is reused.
    pub start_ticks: u64,
    pub name: String,
    pub command: String,
}

#[derive(Serialize)]
#[serde(transparent)]
pub struct Processes(pub Vec<Process>);

#[derive(Clone, Copy, PartialEq, clap::ValueEnum)]
pub enum Sort {
    Cpu,
    Memory,
}

#[derive(Debug, PartialEq)]
struct Stat {
    name: String,
    state: char,
    parent_pid: u32,
    cpu_ticks: u64,
    threads: u32,
    start_ticks: u64,
    rss_pages: u64,
}

struct Reading {
    pid: u32,
    user: String,
    stat: Stat,
    command: String,
}

/// Keeps the previous CPU counters, so each `sample` reports use since the one before.
pub struct Sampler {
    ticks: HashMap<(u32, u64), u64>,
    at: Instant,
}

impl Sampler {
    pub fn new() -> Result<Self, String> {
        Ok(Sampler {
            ticks: counters(&read_all()?),
            at: Instant::now(),
        })
    }

    pub fn sample(&mut self) -> Result<Vec<Process>, String> {
        let readings = read_all()?;
        let now = Instant::now();
        let elapsed_ticks = now.duration_since(self.at).as_secs_f64() * sysconf(libc::_SC_CLK_TCK);
        let page_size = sysconf(libc::_SC_PAGESIZE) as u64;
        let ticks = counters(&readings);
        let processes = readings
            .into_iter()
            .map(|r| {
                // A process missing from the last reading started since then.
                let before = self.ticks.get(&(r.pid, r.stat.start_ticks)).unwrap_or(&0);
                Process {
                    pid: r.pid,
                    parent_pid: r.stat.parent_pid,
                    user: r.user,
                    state: r.stat.state,
                    cpu_percent: cpu_percent(
                        r.stat.cpu_ticks.saturating_sub(*before),
                        elapsed_ticks,
                    ),
                    memory_bytes: r.stat.rss_pages * page_size,
                    threads: r.stat.threads,
                    start_ticks: r.stat.start_ticks,
                    name: r.stat.name,
                    command: r.command,
                }
            })
            .collect();
        self.ticks = ticks;
        self.at = now;
        Ok(processes)
    }
}

fn sysconf(name: libc::c_int) -> f64 {
    // SAFETY: sysconf has no preconditions; both names used here always have a value.
    unsafe { libc::sysconf(name) as f64 }
}

/// One decimal, so JSON output has no long fractions.
fn cpu_percent(ticks: u64, elapsed_ticks: f64) -> f64 {
    if elapsed_ticks <= 0.0 {
        return 0.0;
    }
    (ticks as f64 / elapsed_ticks * 1000.0).round() / 10.0
}

fn counters(readings: &[Reading]) -> HashMap<(u32, u64), u64> {
    readings
        .iter()
        .map(|r| ((r.pid, r.stat.start_ticks), r.stat.cpu_ticks))
        .collect()
}

fn read_all() -> Result<Vec<Reading>, String> {
    let users = fs::read_to_string("/etc/passwd")
        .map(|text| parse_users(&text))
        .unwrap_or_default();
    let entries = fs::read_dir("/proc").map_err(|e| format!("cannot read /proc: {e}"))?;
    Ok(entries
        .flatten()
        .filter_map(|entry| {
            let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
            // A process may exit while it is being read; it is then left out.
            read_one(pid, &users)
        })
        .collect())
}

fn read_one(pid: u32, users: &HashMap<u32, String>) -> Option<Reading> {
    let dir = format!("/proc/{pid}");
    let uid = fs::metadata(&dir).ok()?.uid();
    let stat = read_stat(pid)?;
    let cmdline = fs::read(format!("{dir}/cmdline")).unwrap_or_default();
    Some(Reading {
        pid,
        user: users.get(&uid).cloned().unwrap_or_else(|| uid.to_string()),
        command: command(&cmdline, &stat.name),
        stat,
    })
}

fn read_stat(pid: u32) -> Option<Stat> {
    let bytes = fs::read(format!("/proc/{pid}/stat")).ok()?;
    parse_stat(&String::from_utf8_lossy(&bytes))
}

fn parse_users(passwd: &str) -> HashMap<u32, String> {
    passwd
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?;
            Some((fields.nth(1)?.parse().ok()?, name.to_string()))
        })
        .collect()
}

/// The name is in parentheses and may itself contain spaces and parentheses.
fn parse_stat(text: &str) -> Option<Stat> {
    let (_, rest) = text.split_once('(')?;
    let (name, rest) = rest.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let number = |i: usize| fields.get(i)?.parse::<u64>().ok();
    Some(Stat {
        name: name.to_string(),
        state: fields.first()?.chars().next()?,
        parent_pid: number(1)? as u32,
        cpu_ticks: number(11)? + number(12)?,
        threads: number(17)? as u32,
        start_ticks: number(19)?,
        rss_pages: number(21)?,
    })
}

/// Kernel threads have no command line; they are shown as `[name]`, as in `ps`.
fn command(cmdline: &[u8], name: &str) -> String {
    let text = String::from_utf8_lossy(cmdline).replace('\0', " ");
    match text.trim() {
        "" => format!("[{name}]"),
        text => text.to_string(),
    }
}

pub fn sort(processes: &mut [Process], by: Sort) {
    processes.sort_by(|a, b| match by {
        Sort::Cpu => b
            .cpu_percent
            .total_cmp(&a.cpu_percent)
            .then(b.memory_bytes.cmp(&a.memory_bytes)),
        Sort::Memory => b.memory_bytes.cmp(&a.memory_bytes),
    });
}

/// The `lines` processes using the most CPU or memory.
pub fn list(by: Sort, lines: u32) -> Result<Processes, String> {
    let mut sampler = Sampler::new()?;
    std::thread::sleep(SAMPLE_TIME);
    let mut processes = sampler.sample()?;
    sort(&mut processes, by);
    processes.truncate(lines as usize);
    Ok(Processes(processes))
}

/// Asks a process to exit (SIGTERM), unless its PID now belongs to another process.
pub fn terminate(pid: u32, start_ticks: u64) -> Result<(), String> {
    if pid == 1 {
        return Err("PID 1 is the init system; it is not terminated from here".into());
    }
    if read_stat(pid).is_none_or(|s| s.start_ticks != start_ticks) {
        return Err(format!("process {pid} has already exited"));
    }
    // SAFETY: kill has no memory preconditions; pid is a positive PID read from /proc.
    if unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) } != 0 {
        let e = io::Error::last_os_error();
        return Err(match e.kind() {
            io::ErrorKind::PermissionDenied => {
                format!("process {pid} belongs to another user; run syskit with sudo")
            }
            _ => format!("cannot terminate process {pid}: {e}"),
        });
    }
    Ok(())
}

impl fmt::Display for Processes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rows: Vec<Vec<String>> = self
            .0
            .iter()
            .map(|p| {
                vec![
                    p.pid.to_string(),
                    p.user.clone(),
                    p.state.to_string(),
                    format!("{:.1}", p.cpu_percent),
                    format::bytes(p.memory_bytes),
                    // Any user chooses their processes' names, so terminal codes are removed.
                    p.command.replace(char::is_control, " "),
                ]
            })
            .collect();
        f.write_str(&format::table(
            &["PID", "User", "State", "CPU%", "Memory", "Command"],
            &rows,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_name_may_contain_spaces_and_parentheses() {
        let text = "42 (a) b (c) S 7 42 42 0 -1 4194304 1 0 0 0 30 12 0 0 20 0 5 0 9000 1000 250 0";
        assert_eq!(
            parse_stat(text),
            Some(Stat {
                name: "a) b (c".into(),
                state: 'S',
                parent_pid: 7,
                cpu_ticks: 42,
                threads: 5,
                start_ticks: 9000,
                rss_pages: 250,
            })
        );
        assert_eq!(parse_stat("42 (short) S 1"), None);
    }

    #[test]
    fn cpu_percent_is_relative_to_one_cpu() {
        assert_eq!(cpu_percent(50, 200.0), 25.0);
        assert_eq!(cpu_percent(400, 200.0), 200.0);
        assert_eq!(cpu_percent(1, 0.0), 0.0);
    }

    #[test]
    fn command_joins_arguments_or_uses_the_kernel_thread_name() {
        assert_eq!(command(b"/bin/sh\0-c\0x y\0", "sh"), "/bin/sh -c x y");
        assert_eq!(command(b"", "kworker/0:1"), "[kworker/0:1]");
    }

    #[test]
    fn users_map_uid_to_name() {
        let users = parse_users("root:x:0:0::/root:/bin/sh\nbroken\nana:x:1000:1000::/:/bin/sh\n");
        assert_eq!(users.get(&1000).map(String::as_str), Some("ana"));
        assert_eq!(users.len(), 2);
    }

    #[test]
    fn terminate_ends_the_process_only_when_it_is_the_same_one() {
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let start = read_stat(child.id()).unwrap().start_ticks;
        assert!(
            terminate(child.id(), start + 1)
                .unwrap_err()
                .contains("exited")
        );
        assert!(child.try_wait().unwrap().is_none(), "still running");
        terminate(child.id(), start).unwrap();
        assert!(!child.wait().unwrap().success());
        assert!(terminate(1, 0).is_err());
    }

    #[test]
    fn display_removes_terminal_codes() {
        let mut sampler = Sampler::new().unwrap();
        let mut process = sampler.sample().unwrap().remove(0);
        process.command = "evil\u{1b}[2J".into();
        assert!(!Processes(vec![process]).to_string().contains('\u{1b}'));
    }
}

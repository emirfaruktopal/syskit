use std::fmt;
use std::fs;

use serde::Serialize;

use crate::format;

#[derive(Serialize)]
pub struct SystemInfo {
    pub hostname: String,
    pub os: Option<String>,
    pub kernel: String,
    pub architecture: &'static str,
    pub uptime_seconds: u64,
    pub load_average: [f64; 3],
    pub cpu_model: Option<String>,
    pub cpu_threads: usize,
    pub memory: Memory,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Memory {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub swap_total_bytes: u64,
    pub swap_free_bytes: u64,
}

fn read(path: &str) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))
}

pub fn collect() -> Result<SystemInfo, String> {
    // /etc/os-release takes precedence; /usr/lib/os-release is the documented fallback.
    let os = fs::read_to_string("/etc/os-release")
        .or_else(|_| fs::read_to_string("/usr/lib/os-release"))
        .ok()
        .and_then(|text| parse_os_release(&text));

    Ok(SystemInfo {
        hostname: read("/proc/sys/kernel/hostname")?.trim().to_string(),
        os,
        kernel: read("/proc/sys/kernel/osrelease")?.trim().to_string(),
        architecture: std::env::consts::ARCH,
        uptime_seconds: parse_uptime(&read("/proc/uptime")?)?,
        load_average: parse_loadavg(&read("/proc/loadavg")?)?,
        cpu_model: parse_cpu_model(&read("/proc/cpuinfo")?),
        cpu_threads: std::thread::available_parallelism()
            .map_err(|e| format!("cannot determine CPU count: {e}"))?
            .get(),
        memory: parse_meminfo(&read("/proc/meminfo")?)?,
    })
}

fn parse_os_release(text: &str) -> Option<String> {
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(|v| v.trim().trim_matches('"').to_string())
            .filter(|v| !v.is_empty())
    };
    value("PRETTY_NAME").or_else(|| value("NAME"))
}

fn parse_uptime(text: &str) -> Result<u64, String> {
    text.split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .map(|s| s as u64)
        .ok_or_else(|| "unexpected /proc/uptime format".to_string())
}

fn parse_loadavg(text: &str) -> Result<[f64; 3], String> {
    let values: Vec<f64> = text
        .split_whitespace()
        .take(3)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .map_err(|_| "unexpected /proc/loadavg format".to_string())?;
    values
        .try_into()
        .map_err(|_| "unexpected /proc/loadavg format".to_string())
}

fn parse_cpu_model(text: &str) -> Option<String> {
    text.lines()
        .find(|line| line.starts_with("model name"))
        .and_then(|line| line.split_once(':'))
        .map(|(_, v)| v.trim().to_string())
}

fn parse_meminfo(text: &str) -> Result<Memory, String> {
    let kib = |key: &str| -> Result<u64, String> {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
            .map(|v| v * 1024)
            .ok_or_else(|| format!("missing {key} in /proc/meminfo"))
    };
    Ok(Memory {
        total_bytes: kib("MemTotal")?,
        available_bytes: kib("MemAvailable")?,
        swap_total_bytes: kib("SwapTotal")?,
        swap_free_bytes: kib("SwapFree")?,
    })
}

fn usage(used: u64, total: u64) -> String {
    let percent = (used * 100).checked_div(total).unwrap_or(0);
    format!(
        "{} / {} used ({percent}%)",
        format::bytes(used),
        format::bytes(total)
    )
}

impl fmt::Display for SystemInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = &self.memory;
        let [l1, l5, l15] = self.load_average;
        writeln!(f, "{:<14}{}", "Hostname", self.hostname)?;
        writeln!(f, "{:<14}{}", "OS", self.os.as_deref().unwrap_or("unknown"))?;
        writeln!(f, "{:<14}{}", "Kernel", self.kernel)?;
        writeln!(f, "{:<14}{}", "Architecture", self.architecture)?;
        writeln!(
            f,
            "{:<14}{}",
            "Uptime",
            format::duration(self.uptime_seconds)
        )?;
        writeln!(f, "{:<14}{l1:.2} {l5:.2} {l15:.2}", "Load average")?;
        writeln!(
            f,
            "{:<14}{} ({} threads)",
            "CPU",
            self.cpu_model.as_deref().unwrap_or("unknown"),
            self.cpu_threads
        )?;
        writeln!(
            f,
            "{:<14}{}",
            "Memory",
            usage(m.total_bytes - m.available_bytes, m.total_bytes)
        )?;
        writeln!(
            f,
            "{:<14}{}",
            "Swap",
            usage(m.swap_total_bytes - m.swap_free_bytes, m.swap_total_bytes)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_release_prefers_pretty_name() {
        let text = "NAME=\"Debian GNU/Linux\"\nPRETTY_NAME=\"Debian GNU/Linux 12 (bookworm)\"\n";
        assert_eq!(
            parse_os_release(text).as_deref(),
            Some("Debian GNU/Linux 12 (bookworm)")
        );
    }

    #[test]
    fn os_release_falls_back_to_name() {
        assert_eq!(parse_os_release("NAME=Alpine\n").as_deref(), Some("Alpine"));
        assert_eq!(parse_os_release("ID=foo\n"), None);
    }

    #[test]
    fn os_release_does_not_match_key_prefixes() {
        assert_eq!(
            parse_os_release("NAME_EXTRA=x\nNAME=Real\n").as_deref(),
            Some("Real")
        );
    }

    #[test]
    fn parses_uptime() {
        assert_eq!(parse_uptime("12345.67 54321.00\n"), Ok(12345));
        assert!(parse_uptime("").is_err());
    }

    #[test]
    fn parses_loadavg() {
        assert_eq!(
            parse_loadavg("0.52 0.40 0.31 2/1234 5678\n"),
            Ok([0.52, 0.40, 0.31])
        );
        assert!(parse_loadavg("0.52 0.40").is_err());
        assert!(parse_loadavg("a b c").is_err());
    }

    #[test]
    fn parses_cpu_model() {
        let text = "processor\t: 0\nmodel name\t: AMD Ryzen 7 5800X 8-Core Processor\n";
        assert_eq!(
            parse_cpu_model(text).as_deref(),
            Some("AMD Ryzen 7 5800X 8-Core Processor")
        );
        assert_eq!(parse_cpu_model("processor\t: 0\nCPU part\t: 0xd08\n"), None);
    }

    #[test]
    fn parses_meminfo() {
        let text = "MemTotal:       16000 kB\nMemFree:  1 kB\nMemAvailable:    8000 kB\n\
                    SwapCached: 0 kB\nSwapTotal:       2000 kB\nSwapFree:        1500 kB\n";
        assert_eq!(
            parse_meminfo(text),
            Ok(Memory {
                total_bytes: 16000 * 1024,
                available_bytes: 8000 * 1024,
                swap_total_bytes: 2000 * 1024,
                swap_free_bytes: 1500 * 1024,
            })
        );
    }

    #[test]
    fn meminfo_reports_missing_field() {
        let err = parse_meminfo("MemTotal: 1 kB\n").unwrap_err();
        assert!(err.contains("MemAvailable"), "{err}");
    }

    #[test]
    fn usage_handles_zero_total() {
        assert_eq!(usage(0, 0), "0 B / 0 B used (0%)");
    }
}

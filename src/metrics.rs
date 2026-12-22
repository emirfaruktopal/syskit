use std::fs;
use std::path::Path;
use std::time::Instant;

use crate::processes::{self, Process};
use crate::system::{self, SystemInfo};

/// Live values for the UI; rates cover the time since the previous sample.
pub struct Sample {
    pub info: SystemInfo,
    /// Percent of all CPUs together.
    pub cpu: f64,
    pub cores: Vec<f64>,
    pub received_per_second: u64,
    pub sent_per_second: u64,
    pub processes: Vec<Process>,
}

#[derive(Debug, PartialEq, Clone, Copy)]
struct CpuTimes {
    busy: u64,
    total: u64,
}

pub struct Sampler {
    cpu: Vec<CpuTimes>,
    network: (u64, u64),
    at: Instant,
    processes: processes::Sampler,
}

impl Sampler {
    pub fn new() -> Result<Self, String> {
        Ok(Sampler {
            cpu: read_cpu()?,
            network: read_network()?,
            at: Instant::now(),
            processes: processes::Sampler::new()?,
        })
    }

    pub fn sample(&mut self) -> Result<Sample, String> {
        let cpu = read_cpu()?;
        let network = read_network()?;
        let now = Instant::now();
        let seconds = now.duration_since(self.at).as_secs_f64();
        let mut usage = cpu.iter().zip(&self.cpu).map(|(n, p)| cpu_usage(*p, *n));
        let sample = Sample {
            info: system::collect()?,
            cpu: usage.next().unwrap_or(0.0),
            cores: usage.collect(),
            received_per_second: rate(self.network.0, network.0, seconds),
            sent_per_second: rate(self.network.1, network.1, seconds),
            processes: self.processes.sample()?,
        };
        self.cpu = cpu;
        self.network = network;
        self.at = now;
        Ok(sample)
    }
}

/// Zero when a counter went backwards, e.g. because an interface was removed.
fn rate(before: u64, now: u64, seconds: f64) -> u64 {
    if seconds <= 0.0 {
        return 0;
    }
    (now.saturating_sub(before) as f64 / seconds) as u64
}

fn cpu_usage(before: CpuTimes, now: CpuTimes) -> f64 {
    let total = now.total.saturating_sub(before.total);
    if total == 0 {
        return 0.0;
    }
    (now.busy.saturating_sub(before.busy) as f64 / total as f64 * 100.0).min(100.0)
}

fn read_cpu() -> Result<Vec<CpuTimes>, String> {
    let text =
        fs::read_to_string("/proc/stat").map_err(|e| format!("cannot read /proc/stat: {e}"))?;
    let times = parse_cpu(&text);
    if times.is_empty() {
        return Err("unexpected /proc/stat format".into());
    }
    Ok(times)
}

/// The first entry is the total of all CPUs, the rest are single CPUs.
fn parse_cpu(text: &str) -> Vec<CpuTimes> {
    text.lines()
        .take_while(|line| line.starts_with("cpu"))
        .filter_map(|line| {
            // user nice system idle iowait irq softirq steal; the guest times that follow
            // are already part of user and nice.
            let values: Vec<u64> = line
                .split_whitespace()
                .skip(1)
                .take(8)
                .map(|v| v.parse().ok())
                .collect::<Option<_>>()?;
            let total: u64 = values.iter().sum();
            let idle = values.get(3)? + values.get(4).unwrap_or(&0);
            Some(CpuTimes {
                busy: total - idle,
                total,
            })
        })
        .collect()
}

fn read_network() -> Result<(u64, u64), String> {
    let text = fs::read_to_string("/proc/net/dev")
        .map_err(|e| format!("cannot read /proc/net/dev: {e}"))?;
    Ok(sum_network(&parse_network(&text), |name| {
        Path::new("/sys/class/net")
            .join(name)
            .join("device")
            .exists()
    }))
}

/// Bridges, VPNs and container links carry traffic that also passes a hardware interface,
/// so only hardware is counted. Without any (e.g. in a container) all but `lo` are.
fn sum_network(interfaces: &[(&str, u64, u64)], is_hardware: impl Fn(&str) -> bool) -> (u64, u64) {
    let any_hardware = interfaces.iter().any(|(name, ..)| is_hardware(name));
    interfaces
        .iter()
        .filter(|(name, ..)| {
            if any_hardware {
                is_hardware(name)
            } else {
                *name != "lo"
            }
        })
        .fold((0, 0), |(r, s), (_, rx, tx)| (r + rx, s + tx))
}

fn parse_network(text: &str) -> Vec<(&str, u64, u64)> {
    text.lines()
        .filter_map(|line| {
            let (name, counters) = line.split_once(':')?;
            let counters: Vec<&str> = counters.split_whitespace().collect();
            Some((
                name.trim(),
                counters.first()?.parse().ok()?,
                counters.get(8)?.parse().ok()?,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_counts_iowait_as_idle_and_ignores_guest_time() {
        let times = parse_cpu("cpu  10 0 10 70 10 0 0 0 9 9\ncpu0 1 1 1 1 1 1 1 1 0 0\nintr 5\n");
        assert_eq!(
            times[0],
            CpuTimes {
                busy: 20,
                total: 100
            }
        );
        assert_eq!(times[1], CpuTimes { busy: 6, total: 8 });
        assert_eq!(times.len(), 2);
    }

    #[test]
    fn cpu_usage_is_the_busy_share_of_the_interval() {
        let at = |busy, total| CpuTimes { busy, total };
        assert_eq!(cpu_usage(at(10, 100), at(35, 200)), 25.0);
        assert_eq!(cpu_usage(at(10, 100), at(10, 100)), 0.0);
    }

    #[test]
    fn network_counts_hardware_interfaces_once() {
        let text = "Inter-|   Receive  |  Transmit\n face |bytes packets|bytes packets\n\
                    \x20   lo: 5 1 0 0 0 0 0 0 5 1 0 0 0 0 0 0\n\
                    \x20 eth0:100 1 0 0 0 0 0 0 40 1 0 0 0 0 0 0\n\
                    \x20 br0: 100 1 0 0 0 0 0 0 40 1 0 0 0 0 0 0\n";
        let interfaces = parse_network(text);
        assert_eq!(interfaces.len(), 3);
        assert_eq!(sum_network(&interfaces, |n| n == "eth0"), (100, 40));
        assert_eq!(sum_network(&interfaces, |_| false), (200, 80));
    }

    #[test]
    fn rate_never_goes_negative() {
        assert_eq!(rate(100, 300, 2.0), 100);
        assert_eq!(rate(300, 100, 2.0), 0);
    }
}

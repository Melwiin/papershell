//! System numbers: CPU, memory and network from /proc (cheap, sampled every
//! second), GPU from a `nvidia-smi` stream while the dashboard is open.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Instant;

pub const HISTORY: usize = 90;

/// A rolling series for sparklines.
#[derive(Clone, Debug, Default)]
pub struct Series(pub VecDeque<f64>);

impl Series {
    pub fn push(&mut self, v: f64) {
        if self.0.len() >= HISTORY {
            self.0.pop_front();
        }
        self.0.push_back(v);
    }
    pub fn max(&self) -> f64 {
        self.0.iter().copied().fold(0.0, f64::max)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Cpu {
    pub usage: f64,
    pub temp: Option<f64>,
    pub mhz: Option<f64>,
    pub load1: f64,
    pub threads: usize,
    pub model: String,
}

#[derive(Clone, Debug, Default)]
pub struct Memory {
    pub used: u64,
    pub total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub cached: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Network {
    pub iface: String,
    pub rx_rate: f64,
    pub tx_rate: f64,
    pub rx_total: u64,
    pub tx_total: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub usage: f64,
    pub temp: f64,
    pub mem_used: f64,
    pub mem_total: f64,
    pub power: f64,
    pub clock: f64,
    pub fan: f64,
}

pub struct Sampler {
    prev_cpu: Option<(u64, u64)>,
    prev_net: Option<(u64, u64, Instant)>,
    cpu_temp_path: Option<PathBuf>,
    model: String,
    threads: usize,
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// The CPU package temperature sensor (AMD k10temp/zenpower, Intel coretemp).
fn find_cpu_temp() -> Option<PathBuf> {
    let rd = std::fs::read_dir("/sys/class/hwmon").ok()?;
    for e in rd.flatten() {
        let name = std::fs::read_to_string(e.path().join("name")).unwrap_or_default();
        if matches!(name.trim(), "k10temp" | "zenpower" | "coretemp") {
            let p = e.path().join("temp1_input");
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

fn default_iface() -> String {
    read("/proc/net/route")
        .lines()
        .skip(1)
        .find_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.get(1) == Some(&"00000000")).then(|| f[0].to_owned())
        })
        .unwrap_or_default()
}

impl Sampler {
    pub fn new() -> Self {
        let cpuinfo = read("/proc/cpuinfo");
        let model = cpuinfo
            .lines()
            .find_map(|l| l.strip_prefix("model name").and_then(|r| r.split(':').nth(1)))
            .map(|s| s.trim().replace(" Processor", "").replace("AMD ", "").replace("Intel(R) Core(TM) ", ""))
            .unwrap_or_default();
        let threads = cpuinfo.lines().filter(|l| l.starts_with("processor")).count();
        Sampler { prev_cpu: None, prev_net: None, cpu_temp_path: find_cpu_temp(), model, threads }
    }

    pub fn cpu(&mut self) -> Cpu {
        let stat = read("/proc/stat");
        let usage = stat
            .lines()
            .next()
            .map(|l| {
                let v: Vec<u64> = l.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
                let idle = v.get(3).copied().unwrap_or(0) + v.get(4).copied().unwrap_or(0);
                let total: u64 = v.iter().take(8).sum();
                let u = match self.prev_cpu {
                    Some((pi, pt)) if total > pt => 100.0 * (1.0 - (idle - pi.min(idle)) as f64 / (total - pt) as f64),
                    _ => 0.0,
                };
                self.prev_cpu = Some((idle, total));
                u.clamp(0.0, 100.0)
            })
            .unwrap_or(0.0);
        let temp = self
            .cpu_temp_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|m| m / 1000.0);
        let freqs: Vec<f64> = (0..self.threads)
            .filter_map(|i| {
                read(&format!("/sys/devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq")).trim().parse::<f64>().ok()
            })
            .collect();
        let mhz = (!freqs.is_empty()).then(|| freqs.iter().sum::<f64>() / freqs.len() as f64 / 1000.0);
        let load1 = read("/proc/loadavg").split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
        Cpu { usage, temp, mhz, load1, threads: self.threads, model: self.model.clone() }
    }

    pub fn memory(&self) -> Memory {
        let info = read("/proc/meminfo");
        let kb = |key: &str| -> u64 {
            info.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
                * 1024
        };
        let total = kb("MemTotal:");
        Memory {
            used: total.saturating_sub(kb("MemAvailable:")),
            total,
            swap_used: kb("SwapTotal:").saturating_sub(kb("SwapFree:")),
            swap_total: kb("SwapTotal:"),
            cached: kb("Cached:"),
        }
    }

    pub fn network(&mut self) -> Network {
        let iface = default_iface();
        let dev = read("/proc/net/dev");
        let (rx, tx) = dev
            .lines()
            .find_map(|l| {
                let (name, rest) = l.split_once(':')?;
                (name.trim() == iface).then(|| {
                    let v: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                    (v.first().copied().unwrap_or(0), v.get(8).copied().unwrap_or(0))
                })
            })
            .unwrap_or((0, 0));
        let now = Instant::now();
        let (rx_rate, tx_rate) = match self.prev_net {
            Some((prx, ptx, t)) => {
                let dt = now.duration_since(t).as_secs_f64().max(0.001);
                (rx.saturating_sub(prx) as f64 / dt, tx.saturating_sub(ptx) as f64 / dt)
            }
            None => (0.0, 0.0),
        };
        self.prev_net = Some((rx, tx, now));
        Network { iface, rx_rate, tx_rate, rx_total: rx, tx_total: tx }
    }
}

/// Fields asked from nvidia-smi, in order.
pub const NVIDIA_QUERY: &str = "name,utilization.gpu,temperature.gpu,memory.used,memory.total,power.draw,clocks.gr,fan.speed";

/// Parse one `nvidia-smi --format=csv,noheader,nounits` line.
pub fn parse_nvidia(line: &str) -> Option<Gpu> {
    let f: Vec<&str> = line.split(',').map(str::trim).collect();
    if f.len() < 8 {
        return None;
    }
    let n = |i: usize| f[i].parse::<f64>().unwrap_or(0.0);
    Some(Gpu {
        name: f[0].replace("NVIDIA GeForce ", "").replace("NVIDIA ", ""),
        usage: n(1),
        temp: n(2),
        mem_used: n(3),
        mem_total: n(4),
        power: n(5),
        clock: n(6),
        fan: n(7),
    })
}

pub fn bytes(n: f64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n;
    let mut i = 0;
    while v >= 1000.0 && i < units.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 { format!("{v:.0} {}", units[i]) } else if v >= 100.0 { format!("{v:.0} {}", units[i]) } else { format!("{v:.1} {}", units[i]) }
}

pub fn gib(n: u64) -> String {
    format!("{:.1}", n as f64 / 1_073_741_824.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvidia_smi() {
        let g = parse_nvidia("NVIDIA GeForce RTX 3060 Ti, 20, 39, 974, 8192, 21.56, 225, 0").unwrap();
        assert_eq!(g.name, "RTX 3060 Ti");
        assert_eq!(g.usage, 20.0);
        assert_eq!(g.mem_total, 8192.0);
        assert!(parse_nvidia("garbage").is_none());
    }

    #[test]
    fn formats_rates() {
        assert_eq!(bytes(512.0), "512 B");
        assert_eq!(bytes(2_400_000.0), "2.4 MB");
        assert_eq!(bytes(125_000.0), "125 KB");
    }

    #[test]
    fn series_rolls() {
        let mut s = Series::default();
        for i in 0..200 {
            s.push(i as f64);
        }
        assert_eq!(s.0.len(), HISTORY);
        assert_eq!(s.0.back().copied(), Some(199.0));
    }

    #[test]
    fn samples_this_machine() {
        let mut s = Sampler::new();
        s.cpu();
        let m = s.memory();
        assert!(m.total > 0 && m.used <= m.total);
        assert!(s.cpu().usage >= 0.0);
    }
}

//! CPU, memory and disk have no change notifications, so they are sampled on an interval.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::io::BufRead;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::Instant;

use futures::Stream;

use super::DataSource;
use super::Result;

const INTERVAL: Duration = Duration::from_secs(2);

pub struct System;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemStats {
    pub cpu: u32,
    /// Degrees Celsius, if a CPU sensor was found.
    pub cpu_temperature: Option<i32>,
    pub memory: u32,
    /// Bytes.
    pub memory_used: u64,
    pub memory_total: u64,
    pub disk: u32,
    pub disk_free: u64,
    /// Visible inotify watches and the per-user limit.
    pub watches: Option<(u64, u64)>,
    /// Combined upload and download bytes per second.
    pub bandwidth: Option<u64>,
}

pub fn rate_label(rate: u64) -> String {
    let mut value = rate as f64;
    for unit in ["B/s", "KB/s", "MB/s", "GB/s"] {
        if value < 1000. {
            return if value < 10. && unit != "B/s" {
                format!("{value:.1} {unit}")
            } else {
                format!("{value:.0} {unit}")
            };
        }
        value /= 1000.;
    }
    format!("{value:.1} TB/s")
}

// As in scripts/inotify-watchers.nu, count watches, not open inotify instances.
// Ignore processes and descriptors that exit mid-scan.
fn file_watches() -> Option<(u64, u64)> {
    let uid = fs::metadata("/proc/self").ok()?.uid();
    let limit = fs::read_to_string("/proc/sys/fs/inotify/max_user_watches")
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let mut total = 0;
    for process in fs::read_dir("/proc").ok()?.flatten() {
        if !process
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
            || !process.metadata().is_ok_and(|m| m.uid() == uid)
        {
            continue;
        }
        let Ok(fds) = fs::read_dir(process.path().join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            if !fs::read_link(fd.path()).is_ok_and(|p| p == Path::new("anon_inode:inotify")) {
                continue;
            }
            let Ok(info) = fs::File::open(process.path().join("fdinfo").join(fd.file_name()))
            else {
                continue;
            };
            let mut reader = io::BufReader::new(info);
            let mut line = String::new();
            while let Ok(1..) = reader.read_line(&mut line) {
                total += u64::from(line.starts_with("inotify wd:"));
                line.clear();
            }
        }
    }
    Some((total, limit))
}

struct Traffic {
    at: Instant,
    bytes: HashMap<String, u64>,
}

impl Traffic {
    fn read() -> Option<Self> {
        let mut bytes = HashMap::new();
        for line in fs::read_to_string("/proc/net/dev").ok()?.lines().skip(2) {
            let (name, fields) = line.split_once(':')?;
            let name = name.trim();
            // Counting bridges and tunnels as well would double-count VPN traffic.
            if !Path::new("/sys/class/net")
                .join(name)
                .join("device")
                .exists()
            {
                continue;
            }
            let mut fields = fields.split_whitespace();
            let rx = fields.next()?.parse::<u64>().ok()?;
            let tx = fields.nth(7)?.parse::<u64>().ok()?;
            bytes.insert(name.to_owned(), rx + tx);
        }
        Some(Self {
            at: Instant::now(),
            bytes,
        })
    }

    fn rate(&self, previous: &Self) -> u64 {
        let delta: u64 = self
            .bytes
            .iter()
            .filter_map(|(name, bytes)| bytes.checked_sub(*previous.bytes.get(name)?))
            .sum();
        (delta as f64 / (self.at - previous.at).as_secs_f64()).round() as u64
    }
}

impl SystemStats {
    pub fn memory_label(&self) -> String {
        let gb = |bytes: u64| bytes as f64 / f64::from(1 << 30);
        format!(
            "{:.1} GB / {:.1} GB",
            gb(self.memory_used),
            gb(self.memory_total)
        )
    }

    pub fn cpu_temperature_label(&self) -> String {
        self.cpu_temperature
            .map_or_else(|| "Temperature unavailable".into(), |t| format!("{t}°C"))
    }

    pub fn disk_free_label(&self) -> String {
        let gib = self.disk_free as f64 / f64::from(1 << 30);
        match gib {
            1024.0.. => format!("{:.1}T", gib / 1024.),
            10.0.. => format!("{gib:.0}G"),
            _ => format!("{gib:.1}G"),
        }
    }
}

impl DataSource for System {
    type Value = SystemStats;

    fn stream(self) -> impl Stream<Item = Result<SystemStats>> + Send + 'static {
        async_stream::stream! {
            // The first CPU value is the average since boot; later ones cover one interval.
            let mut previous = (0, 0);
            let mut traffic = None;
            let mut watches = None;
            let mut scan_at = Instant::now();
            let sensor = cpu_sensor();
            loop {
                // Scanning /proc costs more than reading the aggregate counters.
                if Instant::now() >= scan_at {
                    watches = file_watches();
                    scan_at = Instant::now() + Duration::from_secs(10);
                }
                let current = Traffic::read();
                let bandwidth = current.as_ref().zip(traffic.as_ref()).map(|(new, old)| new.rate(old));
                traffic = current;
                yield sample(&mut previous, sensor.as_ref(), watches, bandwidth);
                async_io::Timer::after(INTERVAL).await;
            }
        }
    }
}

/// The CPU package sensor: k10temp/zenpower (AMD) or coretemp (Intel). Their first sensor is the
/// package (Tctl/Tdie on AMD, "Package id 0" on Intel).
fn cpu_sensor() -> Option<PathBuf> {
    std::fs::read_dir("/sys/class/hwmon")
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            std::fs::read_to_string(path.join("name"))
                .is_ok_and(|name| matches!(name.trim(), "k10temp" | "zenpower" | "coretemp"))
        })
        .map(|path| path.join("temp1_input"))
}

fn sample(
    previous: &mut (u64, u64),
    sensor: Option<&PathBuf>,
    watches: Option<(u64, u64)>,
    bandwidth: Option<u64>,
) -> Result<SystemStats> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "unexpected /proc format");

    let stat = std::fs::read_to_string("/proc/stat")?;
    // user nice system idle iowait irq softirq steal (guest time is already in user/nice)
    let times = stat
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("cpu "))
        .ok_or_else(invalid)?
        .split_whitespace()
        .take(8)
        .map(str::parse)
        .collect::<std::result::Result<Vec<u64>, _>>()?;
    let total: u64 = times.iter().sum();
    let idle = times.get(3).ok_or_else(invalid)? + times.get(4).ok_or_else(invalid)?;
    let (previous_total, previous_idle) = std::mem::replace(previous, (total, idle));
    let elapsed = total.saturating_sub(previous_total);
    let cpu = percent(
        elapsed.saturating_sub(idle.saturating_sub(previous_idle)),
        elapsed,
    );

    let meminfo = std::fs::read_to_string("/proc/meminfo")?;
    let field = |name: &str| {
        meminfo
            .lines()
            .find_map(|line| {
                line.strip_prefix(name)?
                    .strip_suffix("kB")?
                    .trim()
                    .parse()
                    .ok()
            })
            .ok_or_else(invalid)
    };
    let (total_memory, available): (u64, u64) = (field("MemTotal:")?, field("MemAvailable:")?);

    let disk = rustix::fs::statvfs("/")?;
    // Like df: blocks reserved for root count as neither used nor available.
    let used = disk.f_blocks.saturating_sub(disk.f_bfree);
    // Millidegrees.
    let cpu_temperature = sensor
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|value| value.trim().parse::<i32>().ok())
        .map(|millidegrees| (millidegrees + 500) / 1000);
    let used_memory = total_memory.saturating_sub(available);
    Ok(SystemStats {
        cpu,
        cpu_temperature,
        memory: percent(used_memory, total_memory),
        memory_used: used_memory * 1024,
        memory_total: total_memory * 1024,
        disk: percent(used, used + disk.f_bavail),
        disk_free: disk.f_bavail * disk.f_frsize,
        watches,
        bandwidth,
    })
}

fn percent(part: u64, whole: u64) -> u32 {
    if whole == 0 {
        return 0;
    }
    ((part * 100 + whole / 2) / whole) as u32
}

#[test]
fn traffic_ignores_new_removed_and_reset_interfaces() {
    let at = Instant::now();
    let old = Traffic {
        at,
        bytes: HashMap::from([("eth".into(), 10), ("wifi".into(), 500), ("old".into(), 42)]),
    };
    let new = Traffic {
        at: at + Duration::from_millis(1500),
        bytes: HashMap::from([
            ("eth".into(), 3010),
            ("wifi".into(), 20),
            ("new".into(), 2000),
        ]),
    };
    assert_eq!(new.rate(&old), 2000);
    assert_eq!(rate_label(new.rate(&old)), "2.0 KB/s");
}

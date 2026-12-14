//! Measuring the phone: CPU layout, threads to use, peak memory.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The CPU, as Linux describes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CpuInfo {
    pub cores: u32,
    /// Highest speed of each core in MHz (0 when Linux does not say).
    pub max_mhz: Vec<u32>,
    pub dotprod: bool,
    pub fp16: bool,
    pub i8mm: bool,
    pub sve: bool,
}

impl CpuInfo {
    pub fn read() -> Self {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
        let max_mhz = (0..cores)
            .map(|i| {
                std::fs::read_to_string(format!(
                    "/sys/devices/system/cpu/cpu{i}/cpufreq/cpuinfo_max_freq"
                ))
                .ok()
                .and_then(|t| t.trim().parse::<u32>().ok())
                .map_or(0, |khz| khz / 1000)
            })
            .collect();
        let features = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        Self::from_parts(cores, max_mhz, &features)
    }

    pub fn from_parts(cores: u32, max_mhz: Vec<u32>, cpuinfo: &str) -> Self {
        let flags: Vec<&str> = cpuinfo
            .lines()
            .filter(|l| l.starts_with("Features") || l.starts_with("flags"))
            .flat_map(|l| l.split(':').nth(1).unwrap_or("").split_whitespace())
            .collect();
        let has = |f: &str| flags.contains(&f);
        Self {
            cores,
            max_mhz,
            dotprod: has("asimddp"),
            fp16: has("fphp") && has("asimdhp"),
            i8mm: has("i8mm"),
            sve: has("sve"),
        }
    }

    /// "2×3.0 GHz + 6×2.0 GHz".
    pub fn clusters(&self) -> String {
        let mut speeds: Vec<u32> = self.max_mhz.iter().copied().filter(|&m| m > 0).collect();
        if speeds.is_empty() {
            return format!("{} cores", self.cores);
        }
        speeds.sort_unstable_by(|a, b| b.cmp(a));
        let mut parts: Vec<(u32, u32)> = Vec::new();
        for s in speeds {
            match parts.last_mut() {
                Some((speed, n)) if *speed == s => *n += 1,
                _ => parts.push((s, 1)),
            }
        }
        parts
            .iter()
            .map(|(s, n)| format!("{n}×{:.1} GHz", f64::from(*s) / 1000.0))
            .collect::<Vec<_>>()
            .join(" + ")
    }

    /// Threads for the AI engines: the fast cores only. Slow "little"
    /// cores hold the others back, and leaving them free keeps the screen
    /// smooth.
    pub fn engine_threads(&self) -> u32 {
        let known: Vec<u32> = self.max_mhz.iter().copied().filter(|&m| m > 0).collect();
        let fallback = self.cores.clamp(1, 4);
        if known.len() < 2 {
            return fallback;
        }
        let slowest = *known.iter().min().unwrap_or(&0);
        let fast = known.iter().filter(|&&m| m > slowest).count() as u32;
        if fast == 0 {
            // All cores alike: use half, at least 2.
            return (self.cores / 2).clamp(2, 4);
        }
        fast.clamp(2, 8)
    }
}

/// Resident memory of this app now, in bytes.
pub fn rss_bytes() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|t| {
            t.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        })
        .map_or(0, |kb| kb * 1024)
}

/// Samples memory use in the background and keeps the highest value.
pub struct MemoryWatch {
    peak: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl MemoryWatch {
    pub fn start() -> Self {
        let peak = Arc::new(AtomicU64::new(rss_bytes()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (peak, stop) = (peak.clone(), stop.clone());
            std::thread::Builder::new()
                .name("memory-watch".into())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        peak.fetch_max(rss_bytes(), Ordering::Relaxed);
                        std::thread::sleep(Duration::from_millis(200));
                    }
                })
                .ok()
        };
        Self { peak, stop, thread }
    }

    /// Highest memory use seen, in bytes.
    pub fn finish(mut self) -> u64 {
        self.halt();
        self.peak.fetch_max(rss_bytes(), Ordering::Relaxed);
        self.peak.load(Ordering::Relaxed)
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for MemoryWatch {
    fn drop(&mut self) {
        self.halt();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARM: &str = "processor\t: 0\nFeatures\t: fp asimd evtstrm aes pmull sha1 sha2 crc32 atomics fphp asimdhp cpuid asimdrdm lrcpc dcpop asimddp\n";

    #[test]
    fn reads_arm_features() {
        let c = CpuInfo::from_parts(8, vec![2000; 8], ARM);
        assert!(c.dotprod && c.fp16);
        assert!(!c.i8mm && !c.sve);
    }

    #[test]
    fn uses_the_fast_cores() {
        // 2 big + 6 little (e.g. MediaTek Helio G99).
        let c = CpuInfo::from_parts(8, vec![2000, 2000, 2000, 2000, 2000, 2000, 2200, 2200], "");
        assert_eq!(c.engine_threads(), 2);
        assert_eq!(c.clusters(), "2×2.2 GHz + 6×2.0 GHz");
        // 1 + 3 + 4 (e.g. Dimensity 7200 style).
        let c = CpuInfo::from_parts(8, vec![1800, 1800, 1800, 1800, 2600, 2600, 2600, 3050], "");
        assert_eq!(c.engine_threads(), 4);
        // All the same, and unknown.
        assert_eq!(
            CpuInfo::from_parts(8, vec![2000; 8], "").engine_threads(),
            4
        );
        assert_eq!(CpuInfo::from_parts(6, vec![], "").engine_threads(), 4);
        assert_eq!(CpuInfo::from_parts(2, vec![0, 0], "").engine_threads(), 2);
    }

    #[test]
    fn memory_watch_sees_this_process() {
        let w = MemoryWatch::start();
        let v = vec![1u8; 8 << 20];
        std::thread::sleep(Duration::from_millis(300));
        assert!(w.finish() > 8 << 20);
        drop(v);
    }
}

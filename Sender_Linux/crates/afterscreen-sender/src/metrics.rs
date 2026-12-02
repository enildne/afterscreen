//! Own CPU share and memory, as the Mac sender reports them in SenderStats.

use std::time::Instant;

pub struct ProcessMetrics {
    last_cpu: f64,
    last_wall: Instant,
    last_engines: Option<std::collections::HashMap<String, u64>>,
    last_gpu_wall: Instant,
}

/// One DRM client's engine counters from `/proc/<pid>/fdinfo/<fd>` (i915): busy time in ns per engine
/// and how many units the engine has (the two video decode/encode engines count 2).
#[derive(Debug, Default, PartialEq)]
pub struct DrmClient {
    pub id: u64,
    pub busy_ns: Vec<(String, u64)>,
    pub capacity: Vec<(String, u64)>,
}

pub fn parse_drm_fdinfo(text: &str) -> Option<DrmClient> {
    let mut c = DrmClient::default();
    let mut driver = false;
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim();
        if k == "drm-driver" { driver = true; }
        else if k == "drm-client-id" { c.id = v.parse().ok()?; }
        else if let Some(e) = k.strip_prefix("drm-engine-capacity-") { c.capacity.push((e.to_string(), v.parse().ok()?)); }
        else if let Some(e) = k.strip_prefix("drm-engine-") {
            c.busy_ns.push((e.to_string(), v.trim_end_matches(" ns").parse().ok()?));
        }
    }
    (driver && !c.busy_ns.is_empty()).then_some(c)
}

/// Engine busy time of this process, summed over its DRM clients (each client once).
fn drm_busy() -> Option<std::collections::HashMap<String, (u64, u64)>> {
    let mut seen = std::collections::HashSet::new();
    let mut total: std::collections::HashMap<String, (u64, u64)> = Default::default();
    for e in std::fs::read_dir("/proc/self/fdinfo").ok()?.flatten() {
        let Some(c) = std::fs::read_to_string(e.path()).ok().and_then(|t| parse_drm_fdinfo(&t)) else { continue };
        if !seen.insert(c.id) { continue; }
        for (name, ns) in &c.busy_ns {
            let cap = c.capacity.iter().find(|(n, _)| n == name).map_or(1, |(_, v)| (*v).max(1));
            let t = total.entry(name.clone()).or_insert((0, cap));
            t.0 += ns;
        }
    }
    (!total.is_empty()).then_some(total)
}

/// Busiest engine's share of the interval, from the busy-time deltas (capacity-aware).
pub fn busiest_engine_percent(prev: &std::collections::HashMap<String, u64>, now: &std::collections::HashMap<String, (u64, u64)>, wall_s: f64) -> f64 {
    if wall_s <= 0.0 { return 0.0; }
    now.iter().map(|(name, (ns, cap))| {
        let d = ns.saturating_sub(*prev.get(name).unwrap_or(ns)) as f64;
        d / (wall_s * 1e9 * *cap as f64) * 100.0
    }).fold(0.0, f64::max).min(100.0)
}

fn cpu_seconds() -> f64 {
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    let s = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    s(u.ru_utime) + s(u.ru_stime)
}

/// Resident set size in bytes (0 if unreadable).
fn resident_bytes() -> u64 {
    let pages: u64 = std::fs::read_to_string("/proc/self/statm").ok()
        .and_then(|s| s.split_whitespace().nth(1).and_then(|v| v.parse().ok())).unwrap_or(0);
    pages * unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(0) as u64
}

impl Default for ProcessMetrics {
    fn default() -> Self { Self::new() }
}

impl ProcessMetrics {
    pub fn new() -> Self { Self { last_cpu: cpu_seconds(), last_wall: Instant::now(), last_engines: None, last_gpu_wall: Instant::now() } }

    /// CPU % since the previous sample (can exceed 100 on several cores) and resident memory.
    pub fn sample(&mut self) -> (f64, u64) {
        let (cpu, wall) = (cpu_seconds(), Instant::now());
        let dt = wall.duration_since(self.last_wall).as_secs_f64();
        let pct = if dt > 0.0 { ((cpu - self.last_cpu) / dt * 100.0).max(0.0) } else { 0.0 };
        self.last_cpu = cpu;
        self.last_wall = wall;
        (pct, resident_bytes())
    }
}

impl ProcessMetrics {
    /// How busy the GPU was with this process's work since the previous call: the busiest engine
    /// (render, copy, video, video-enhance) from the kernel's per-process counters. `None` where the
    /// driver does not publish them (the caller then falls back to a time estimate).
    pub fn gpu_percent(&mut self) -> Option<f64> {
        let now = drm_busy()?;
        let wall = Instant::now();
        let dt = wall.duration_since(self.last_gpu_wall).as_secs_f64();
        let pct = self.last_engines.as_ref().map(|p| busiest_engine_percent(p, &now, dt));
        self.last_engines = Some(now.iter().map(|(k, (ns, _))| (k.clone(), *ns)).collect());
        self.last_gpu_wall = wall;
        pct
    }
}

/// CPU share per thread group (threads grouped by name without trailing digits), since the last sample.
pub struct ThreadCpu {
    last: std::collections::HashMap<u64, (String, f64)>,
    wall: Instant,
}

fn tick_secs() -> f64 { 1.0 / unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64 }

impl Default for ThreadCpu {
    fn default() -> Self { Self::new() }
}

impl ThreadCpu {
    pub fn new() -> Self {
        let mut t = Self { last: Default::default(), wall: Instant::now() };
        t.read();
        t
    }

    fn read(&mut self) -> std::collections::HashMap<u64, (String, f64)> {
        let mut now = std::collections::HashMap::new();
        if let Ok(dir) = std::fs::read_dir("/proc/self/task") {
            for e in dir.flatten() {
                let Some(tid) = e.file_name().to_str().and_then(|s| s.parse::<u64>().ok()) else { continue };
                let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else { continue };
                // "pid (comm) state ..." : comm may contain spaces, so cut at the last ')'.
                let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else { continue };
                let comm = stat[open + 1..close].to_string();
                let f: Vec<&str> = stat[close + 2..].split_whitespace().collect();
                let (ut, st): (f64, f64) = (f.get(11).and_then(|v| v.parse().ok()).unwrap_or(0.0), f.get(12).and_then(|v| v.parse().ok()).unwrap_or(0.0));
                now.insert(tid, (comm, (ut + st) * tick_secs()));
            }
        }
        now
    }

    /// (group name, CPU %) sorted by CPU, highest first.
    pub fn sample(&mut self) -> Vec<(String, f64)> {
        let now = self.read();
        let dt = self.wall.elapsed().as_secs_f64().max(0.001);
        let mut groups: std::collections::BTreeMap<String, f64> = Default::default();
        for (tid, (comm, cpu)) in &now {
            let prev = self.last.get(tid).map(|(_, c)| *c).unwrap_or(0.0);
            let name = comm.trim_end_matches(|c: char| c.is_ascii_digit() || c == '-').to_string();
            *groups.entry(name).or_default() += (cpu - prev).max(0.0) / dt * 100.0;
        }
        self.last = now;
        self.wall = Instant::now();
        let mut v: Vec<_> = groups.into_iter().collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FDINFO: &str = "pos:\t0\ndrm-driver:\ti915\ndrm-client-id:\t660\ndrm-engine-render:\t4599207340 ns\ndrm-engine-copy:\t0 ns\ndrm-engine-video:\t1000 ns\ndrm-engine-capacity-video:\t2\ndrm-total-system0:\t5 KiB\n";

    #[test]
    fn reads_engine_counters_from_fdinfo() {
        let c = parse_drm_fdinfo(FDINFO).unwrap();
        assert_eq!(c.id, 660);
        assert_eq!(c.busy_ns[0], ("render".to_string(), 4599207340));
        assert_eq!(c.capacity, vec![("video".to_string(), 2)]);
        assert!(parse_drm_fdinfo("pos:\t0\nflags:\t02\n").is_none(), "not a DRM file");
    }

    #[test]
    fn busiest_engine_share_respects_capacity() {
        let prev = [("render".to_string(), 0u64), ("video".to_string(), 0u64)].into_iter().collect();
        let now = [("render".to_string(), (200_000_000u64, 1u64)), ("video".to_string(), (800_000_000u64, 2u64))].into_iter().collect();
        // render 20%, video 800 ms over 2 units in 1 s = 40%
        assert!((busiest_engine_percent(&prev, &now, 1.0) - 40.0).abs() < 1e-9);
        // a counter that went backwards (client closed) is not negative
        let now2 = [("render".to_string(), (0u64, 1u64))].into_iter().collect();
        let prev2 = [("render".to_string(), 5u64)].into_iter().collect();
        assert_eq!(busiest_engine_percent(&prev2, &now2, 1.0), 0.0);
    }

    #[test]
    fn busy_loop_shows_cpu_and_memory_is_nonzero() {
        let mut m = ProcessMetrics::new();
        let t = Instant::now();
        let mut x = 0u64;
        while t.elapsed().as_millis() < 200 { x = x.wrapping_add(1); std::hint::black_box(x); }
        let (cpu, mem) = m.sample();
        assert!(cpu > 50.0, "cpu {cpu}");
        assert!(mem > 1 << 20, "mem {mem}");
    }
}

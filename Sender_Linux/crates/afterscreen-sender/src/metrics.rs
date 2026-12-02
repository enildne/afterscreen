//! Own CPU share and memory, as the Mac sender reports them in SenderStats.

use std::time::Instant;

pub struct ProcessMetrics {
    last_cpu: f64,
    last_wall: Instant,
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
    pub fn new() -> Self { Self { last_cpu: cpu_seconds(), last_wall: Instant::now() } }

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

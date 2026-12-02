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

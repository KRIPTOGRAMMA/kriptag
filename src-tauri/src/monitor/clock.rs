// A clock for measuring presence: it never jumps and keeps counting while the machine
// sleeps. The wall clock fails the first condition (a correction by five hours looked
// like five hours of work), Instant on Linux fails the second.
use std::sync::OnceLock;
use std::time::Instant;

pub fn now_ms() -> i64 {
    #[cfg(target_os = "linux")]
    if let Some(ms) = uptime_ms() {
        return ms;
    }
    // On Windows Instant counts the time asleep as well.
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as i64
}

#[cfg(target_os = "linux")]
fn uptime_ms() -> Option<i64> {
    let text = std::fs::read_to_string("/proc/uptime").ok()?;
    let secs: f64 = text.split_whitespace().next()?.parse().ok()?;
    Some((secs * 1000.0) as i64)
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_runs_forward_at_the_right_speed() {
        let a = super::now_ms();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let passed = super::now_ms() - a;
        assert!((80..1000).contains(&passed), "{passed}");
    }
}

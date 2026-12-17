//! Resource counters for owned children. Platforms without Linux procfs report no sample.

use tokio::process::Child;

#[derive(Debug, Clone, Copy)]
pub struct Sample {
    pub rss_kib: u64,
    pub cpu_ms: u64,
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone)]
pub struct Source {
    stat: std::sync::Arc<std::fs::File>,
    page_kib: u64,
    ticks_per_second: u64,
}

#[cfg(target_os = "linux")]
impl Source {
    pub fn attach(child: &Child) -> Option<Self> {
        // Open before the supervisor can reap the child. The procfs descriptor
        // stays bound to this process even if its numeric PID is later reused.
        let pid = child.id()?;
        let stat = std::fs::File::open(format!("/proc/{pid}/stat")).ok()?;
        // SAFETY: both sysconf selectors are valid and take no pointers.
        let page_bytes = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        Some(Self {
            stat: stat.into(),
            page_kib: u64::try_from(page_bytes).ok()? / 1024,
            ticks_per_second: u64::try_from(ticks).ok()?,
        })
    }

    pub async fn sample(&self) -> Option<Sample> {
        use std::os::unix::fs::FileExt;

        let stat = self.stat.clone();
        let page_kib = self.page_kib;
        let ticks_per_second = self.ticks_per_second;
        tokio::task::spawn_blocking(move || {
            let mut buf = [0; 4096];
            let len = stat.read_at(&mut buf, 0).ok()?;
            parse(&buf[..len], page_kib, ticks_per_second)
        })
        .await
        .ok()?
    }
}

#[cfg(any(target_os = "linux", test))]
fn parse(stat: &[u8], page_kib: u64, ticks_per_second: u64) -> Option<Sample> {
    let stat = stat.strip_suffix(b"\n")?;
    // Field 2 (comm) may contain spaces, parentheses, newlines and non-UTF-8 bytes.
    let end = stat.iter().rposition(|&b| b == b')')?;
    let tail = str::from_utf8(&stat[end + 1..]).ok()?;
    let mut fields = tail.split_ascii_whitespace();
    if matches!(fields.next()?, "Z" | "X" | "x") {
        return None;
    }
    let user: u64 = fields.nth(10)?.parse().ok()?; // 14: utime
    let system: u64 = fields.next()?.parse().ok()?; // 15: stime
    let pages: u64 = fields.nth(8)?.parse().ok()?; // 24: rss
    let ticks = user.checked_add(system)?;
    Some(Sample {
        rss_kib: pages.checked_mul(page_kib)?,
        cpu_ms: ticks.checked_mul(1000)?.checked_div(ticks_per_second)?,
    })
}

#[cfg(not(target_os = "linux"))]
#[derive(Debug, Clone)]
pub struct Source;

#[cfg(not(target_os = "linux"))]
impl Source {
    pub fn attach(_: &Child) -> Option<Self> {
        None
    }

    pub async fn sample(&self) -> Option<Sample> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_the_child_despite_an_unusual_process_name() {
        let stat = b"42 (a )\xff\nb) S 1 2 3 4 5 6 7 8 9 10 7 5 80 90 0 0 1 0 12 34 37 99\n";
        let sample = parse(stat, 16, 250).unwrap();
        assert_eq!(sample.rss_kib, 592);
        assert_eq!(sample.cpu_ms, 48);
    }

    #[test]
    fn dead_or_incomplete_records_are_not_zero_activity() {
        let zombie = b"42 (node) Z 1 2 3 4 5 6 7 8 9 10 0 0 0 0 0 0 1 0 12 0 0 0\n";
        assert!(parse(zombie, 4, 100).is_none());
        let short = b"42 (node) R 1 2 3 4 5 6 7 8 9 10 0 0 0 0 0 0 1 0 12 34 3";
        assert!(parse(short, 4, 100).is_none());
    }
}

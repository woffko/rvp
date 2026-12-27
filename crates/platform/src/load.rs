//! The processors' time for the log's seconds of playback (Linux, from
//! `/proc`): the time all processors were busy, their whole time, and the
//! time RVP's own process took, all in the kernel's clock ticks; and RVP's
//! memory.

/// All processors' busy and whole time, and this process's, so far.
#[must_use]
pub fn times() -> Option<[u64; 3]> {
    parse(
        &std::fs::read_to_string("/proc/stat").ok()?,
        &std::fs::read_to_string("/proc/self/stat").ok()?,
    )
}

/// The times from `/proc/stat` and `/proc/self/stat`.
fn parse(stat: &str, own: &str) -> Option<[u64; 3]> {
    // cpu  user nice system idle iowait irq softirq steal guest guest_nice;
    // the guests' time is in user and nice already.
    let fields: Vec<u64> = stat
        .lines()
        .next()?
        .strip_prefix("cpu ")?
        .split_whitespace()
        .take(8)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let total: u64 = fields.iter().sum();
    let waiting = fields.get(3)? + fields.get(4).copied().unwrap_or(0);
    // The fields after the command's name, which may hold spaces and
    // parentheses: state is the first, utime the 12th and stime the 13th.
    let after_name = own.rsplit_once(')')?.1;
    let mut own_fields = after_name.split_whitespace().skip(11);
    let user: u64 = own_fields.next()?.parse().ok()?;
    let system: u64 = own_fields.next()?.parse().ok()?;
    Some([total.saturating_sub(waiting), total, user + system])
}

/// This process's memory: the bytes in RAM, all of its own (in RAM or
/// swapped out) and its page faults so far.
#[must_use]
pub fn memory() -> Option<[u64; 3]> {
    parse_memory(
        &std::fs::read_to_string("/proc/self/status").ok()?,
        &std::fs::read_to_string("/proc/self/stat").ok()?,
    )
}

/// The memory from `/proc/self/status` and the faults (minor and major)
/// from `/proc/self/stat`.
fn parse_memory(status: &str, own: &str) -> Option<[u64; 3]> {
    let bytes = |name: &str| -> Option<u64> {
        let line = status.lines().find_map(|line| line.strip_prefix(name))?;
        let kib: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
        Some(kib * 1024)
    };
    // After the command's name: minflt is the 8th field, majflt the 10th.
    let mut fields = own.rsplit_once(')')?.1.split_whitespace().skip(7);
    let minor: u64 = fields.next()?.parse().ok()?;
    let major: u64 = fields.nth(1)?.parse().ok()?;
    Some([
        bytes("VmRSS:")?,
        bytes("RssAnon:")? + bytes("VmSwap:")?,
        minor + major,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_files_give_the_memory() {
        let status = "Name:\trvp\nVmRSS:\t  2048 kB\nRssAnon:\t    1000 kB\nVmSwap:\t      24 kB\n";
        let own = "4242 (rvp (main)) S 1 4242 4242 0 -1 4194560 900 5 7 0 31 9 0 0 20 0 30 0 100";
        assert_eq!(
            parse_memory(status, own),
            Some([2048 * 1024, 1024 * 1024, 907])
        );
        assert!(memory().is_some_and(|[resident, own, _]| resident > 0 && own > 0));
    }

    #[test]
    fn proc_files_give_the_times() {
        let stat = "cpu  100 5 50 800 40 3 2 0 7 0\ncpu0 50 2 25 400 20 1 1 0 0 0\n";
        let own =
            "4242 (rvp (main)) S 1 4242 4242 0 -1 4194560 900 0 0 0 31 9 0 0 20 0 30 0 100 0 0\n";
        assert_eq!(parse(stat, own), Some([160, 1000, 40]));
        assert_eq!(parse("intr 1 2 3\n", own), None);
        assert!(times().is_some_and(|[busy, total, _]| busy <= total));
    }
}

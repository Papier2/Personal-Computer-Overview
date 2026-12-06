//! CPU affinity for the user's own processes. Applies to every thread
//! (`/proc/<pid>/task/*`), since `sched_setaffinity` on a pid only changes
//! its main thread. Refuses other users' processes up front.

use std::os::unix::fs::MetadataExt;

use anyhow::{Result, bail};

/// Logical CPUs to allow. Empty = all.
pub fn set(pid: u32, cpus: &[usize]) -> Result<usize> {
    let meta = std::fs::metadata(format!("/proc/{pid}"))?;
    // SAFETY: getuid has no preconditions.
    if meta.uid() != unsafe { libc::getuid() } {
        bail!("not your process (would need root): refused");
    }
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    // SAFETY: cpu_set_t is plain data; CPU_ZERO/CPU_SET only touch it.
    let mut set: libc::cpu_set_t = unsafe { std::mem::zeroed() };
    let wanted: Vec<usize> = if cpus.is_empty() { (0..n).collect() } else { cpus.to_vec() };
    for &c in &wanted {
        if c < libc::CPU_SETSIZE as usize {
            unsafe { libc::CPU_SET(c, &mut set) };
        }
    }
    let mut changed = 0;
    let tids: Vec<i32> = std::fs::read_dir(format!("/proc/{pid}/task"))?
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().parse().ok())
        .collect();
    for tid in tids {
        // SAFETY: valid pointer + size for the duration of the call.
        let rc = unsafe { libc::sched_setaffinity(tid, std::mem::size_of::<libc::cpu_set_t>(), &set) };
        if rc == 0 {
            changed += 1;
        }
    }
    if changed == 0 {
        bail!("{}", std::io::Error::last_os_error());
    }
    Ok(changed)
}

/// Simple presets: all cores, first half, second half. On dual-CCD Ryzen
/// (e.g. 7950X3D) the halves are the two CCDs when SMT siblings are
/// numbered after physical cores (the Linux default on AMD): unverified
/// per-CPU, so the UI labels them "first/second half".
pub fn halves(n: usize) -> (Vec<usize>, Vec<usize>) {
    let phys = n / 2; // logical 0..phys are first threads of each core
    let half = phys.max(1) / 2;
    let first: Vec<usize> = (0..half).chain(phys..phys + half).filter(|&c| c < n).collect();
    let second: Vec<usize> = (half..phys).chain(phys + half..n).filter(|&c| c < n).collect();
    (first, second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_own_child() {
        let mut child = std::process::Command::new("sleep").arg("5").spawn().unwrap();
        assert!(set(child.id(), &[0]).unwrap() >= 1);
        assert!(set(child.id(), &[]).is_ok());
        child.kill().ok();
        child.wait().ok();
    }

    #[test]
    fn halves_split_ccds() {
        let (a, b) = halves(32);
        assert_eq!(a.len(), 16);
        assert_eq!(b.len(), 16);
        assert!(a.contains(&0) && a.contains(&16) && b.contains(&8) && b.contains(&31));
    }

    #[test]
    fn refuses_other_users() {
        // pid 1 is root's.
        if unsafe { libc::getuid() } != 0 {
            assert!(set(1, &[0]).is_err());
        }
    }
}

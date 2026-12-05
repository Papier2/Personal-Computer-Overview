//! Process actions for the user's **own** processes: terminate, kill, renice.
//!
//! No privilege escalation, ever. We check ownership first and refuse with a
//! clear message instead of letting the kernel say "Operation not permitted";
//! raising priority (lower nice) needs `CAP_SYS_NICE`, so normal users can
//! only make their processes *nicer*, and we say so.

use std::fmt;
use std::os::unix::fs::MetadataExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// SIGTERM: ask the process to quit.
    Terminate,
    /// SIGKILL: force it.
    Kill,
    /// Set the nice value (-20..=19). Users may only raise it.
    Renice(i32),
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Action::Terminate => write!(f, "terminate"),
            Action::Kill => write!(f, "kill"),
            Action::Renice(n) => write!(f, "set nice {n}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcError {
    Gone,
    NotOwned,
    Protected,
    NeedsPrivilege,
    Os(String),
}

impl fmt::Display for ProcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProcError::Gone => write!(f, "process already exited"),
            ProcError::NotOwned => write!(f, "not your process (needs root, refused)"),
            ProcError::Protected => write!(f, "refusing to signal this process"),
            ProcError::NeedsPrivilege => write!(f, "raising priority needs root (refused)"),
            ProcError::Os(e) => write!(f, "{e}"),
        }
    }
}

/// The current user's uid.
pub fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

/// Owner uid of a live process, from `/proc/<pid>`.
pub fn owner_uid(pid: u32) -> Option<u32> {
    std::fs::metadata(format!("/proc/{pid}")).ok().map(|m| m.uid())
}

/// Validates an action without performing it. Separate so the UI can grey
/// out buttons and so it's unit-testable.
pub fn check(
    pid: u32,
    owner: Option<u32>,
    me: u32,
    action: Action,
    current_nice: Option<i32>,
) -> Result<(), ProcError> {
    // pid 0/1 and ourselves are never valid targets.
    if pid <= 1 || pid == std::process::id() {
        return Err(ProcError::Protected);
    }
    let owner = owner.ok_or(ProcError::Gone)?;
    if owner != me {
        return Err(ProcError::NotOwned);
    }
    if let (Action::Renice(n), Some(cur)) = (action, current_nice)
        && n < cur
        && me != 0
    {
        return Err(ProcError::NeedsPrivilege);
    }
    Ok(())
}

/// Performs `action` on `pid` if it belongs to the current user.
pub fn apply(pid: u32, action: Action, current_nice: Option<i32>) -> Result<(), ProcError> {
    check(pid, owner_uid(pid), current_uid(), action, current_nice)?;
    let pid_t = pid as libc::pid_t;
    // SAFETY: plain syscalls on a pid we verified we own; no memory is shared.
    let rc = unsafe {
        match action {
            Action::Terminate => libc::kill(pid_t, libc::SIGTERM),
            Action::Kill => libc::kill(pid_t, libc::SIGKILL),
            Action::Renice(n) => libc::setpriority(libc::PRIO_PROCESS, pid as libc::id_t, n.clamp(-20, 19)),
        }
    };
    if rc == 0 {
        log::info!("sysmon: {action} pid {pid}");
        Ok(())
    } else {
        let err = std::io::Error::last_os_error();
        Err(match err.raw_os_error() {
            Some(libc::ESRCH) => ProcError::Gone,
            Some(libc::EPERM) => ProcError::NotOwned,
            Some(libc::EACCES) => ProcError::NeedsPrivilege,
            _ => ProcError::Os(err.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_other_users_and_protected() {
        assert_eq!(check(1, Some(0), 1000, Action::Terminate, None), Err(ProcError::Protected));
        assert_eq!(check(500, Some(0), 1000, Action::Kill, None), Err(ProcError::NotOwned));
        assert_eq!(check(500, None, 1000, Action::Kill, None), Err(ProcError::Gone));
        assert_eq!(
            check(std::process::id(), Some(1000), 1000, Action::Kill, None),
            Err(ProcError::Protected)
        );
        assert_eq!(check(500, Some(1000), 1000, Action::Terminate, None), Ok(()));
    }

    #[test]
    fn renice_only_upward_for_users() {
        assert_eq!(check(500, Some(1000), 1000, Action::Renice(5), Some(0)), Ok(()));
        assert_eq!(check(500, Some(1000), 1000, Action::Renice(-1), Some(0)), Err(ProcError::NeedsPrivilege));
        assert_eq!(check(500, Some(0), 0, Action::Renice(-5), Some(0)), Ok(()));
    }

    #[test]
    fn terminates_own_child() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().expect("spawn sleep");
        let pid = child.id();
        apply(pid, Action::Renice(10), Some(0)).expect("renice own child");
        assert_eq!(crate::linux::read_nice(std::path::Path::new("/proc"), pid), Some(10));
        apply(pid, Action::Terminate, None).expect("terminate own child");
        let status = child.wait().unwrap();
        assert!(!status.success());
    }
}

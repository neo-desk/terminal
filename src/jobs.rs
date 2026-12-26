//! Whether a command is running in one of this app's own terminals, as
//! against a shell waiting at its prompt: what a restart would cut short.
//!
//! A terminal's shell starts as the leader of a session of its own, with
//! the terminal as that session's controlling terminal. A shell with job
//! control hands the terminal to each command it runs in the foreground,
//! and takes it back when the command ends. So the terminal is in use while
//! the group in its foreground is not the shell's own. A job sent to the
//! background, or a shell with no job control, does not count.
//!
//! On macOS the session is led by `login`, which starts the shell as a
//! child in a group of its own: there the shell's group is that child's.
//!
//! Linux and macOS can tell; elsewhere (Windows) no command is counted as
//! running, since it cannot be told from a shell at its prompt.

/// One of this app's own child processes, as much of it as tells whether a
/// command is running in its terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    /// Its process group.
    pub group: u32,
    /// Whether it leads a session of its own, as a terminal's shell does.
    pub session_leader: bool,
    /// The group in the foreground of its controlling terminal, if it has one.
    pub foreground: Option<u32>,
    /// The group that has the terminal while the shell waits at its prompt:
    /// its own, or that of the shell it started if it is `login`.
    pub prompt: u32,
}

impl Proc {
    /// Whether this is a terminal's shell that has handed the terminal to
    /// a command of its own.
    fn running_a_command(&self) -> bool {
        self.session_leader && self.group == self.pid && self.foreground.is_some_and(|f| f != self.group && f != self.prompt)
    }
}

/// Whether a command is running in the terminal of any of `children`.
pub fn running_in(children: &[Proc]) -> bool {
    children.iter().any(Proc::running_a_command)
}

/// Whether a command is running in any of this app's own terminals now.
#[cfg_attr(not(test), allow(dead_code))]
pub fn command_running() -> bool {
    running_in(&children())
}

/// A process as `/proc/PID/stat` describes it: its pid, its name in
/// brackets (which may hold spaces and brackets of its own), its state, its
/// parent, group, session, terminal and the terminal's foreground group.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_stat(stat: &str) -> Option<Proc> {
    let (pid, rest) = stat.split_once(" (")?;
    let (_, after) = rest.rsplit_once(") ")?;
    let fields: Vec<&str> = after.split_whitespace().collect();
    let number = |i: usize| fields.get(i).and_then(|f| f.parse::<i64>().ok());
    let pid: u32 = pid.trim().parse().ok()?;
    let (group, session, tty, foreground) = (number(2)?, number(3)?, number(4)?, number(5)?);
    let group = u32::try_from(group).ok()?;
    Some(Proc { pid, group, session_leader: session == i64::from(pid), foreground: (tty != 0 && foreground > 0).then_some(foreground as u32), prompt: group })
}

/// The program's name a `/proc/PID/stat` gives.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn stat_name(stat: &str) -> Option<&str> {
    Some(stat.split_once(" (")?.1.rsplit_once(") ")?.0)
}

/// This app's own child processes.
#[cfg(target_os = "linux")]
pub fn children() -> Vec<Proc> {
    let me = std::process::id();
    let stat = |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/stat")).ok();
    // Each thread lists the children it started.
    let children_of = |pid: u32| -> Vec<u32> {
        std::fs::read_dir(format!("/proc/{pid}/task"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|task| std::fs::read_to_string(task.path().join("children")).ok())
            .flat_map(|list| list.split_whitespace().filter_map(|p| p.parse().ok()).collect::<Vec<u32>>())
            .collect()
    };
    let read = |pid: u32| {
        let text = stat(pid)?;
        let mut proc = parse_stat(&text)?;
        if stat_name(&text) == Some("login")
            && let Some(shell) = children_of(pid).into_iter().find_map(|c| stat(c).and_then(|t| parse_stat(&t)))
        {
            proc.prompt = shell.group;
        }
        Some(proc)
    };
    let mut pids = children_of(me);
    if pids.is_empty() && !std::path::Path::new(&format!("/proc/{me}/task/{me}/children")).exists() {
        // A kernel that does not list children: every process's parent is read instead.
        pids = std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()))
            .filter(|pid| std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|s| parent(&s)) == Some(me))
            .collect();
    }
    pids.into_iter().filter_map(read).collect()
}

/// The parent a `/proc/PID/stat` names.
#[cfg(target_os = "linux")]
fn parent(stat: &str) -> Option<u32> {
    stat.rsplit_once(") ")?.1.split_whitespace().nth(1)?.parse().ok()
}

/// This app's own child processes.
#[cfg(target_os = "macos")]
pub fn children() -> Vec<Proc> {
    // From the system's proc_info.h.
    const SESSION_LEADER: u32 = 0x20;
    const HAS_TERMINAL: u32 = 0x40;
    let children_of = |pid: libc::pid_t| -> Vec<libc::pid_t> {
        let mut pids = vec![0 as libc::pid_t; 256];
        let size = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
        // SAFETY: the buffer is as long as said, and holds pids.
        let got = unsafe { libc::proc_listchildpids(pid, pids.as_mut_ptr().cast(), size) };
        // It answers with a count of pids on some versions and of bytes on
        // others; the rest of the buffer is still zero, so the pids are
        // read whichever it is.
        if got <= 0 { vec![] } else { pids.into_iter().filter(|&p| p > 0).collect() }
    };
    let info = |pid: libc::pid_t| -> Option<libc::proc_bsdinfo> {
        // SAFETY: an all-zero proc_bsdinfo is valid, and it is as big as said.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let read = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
        (read == size).then_some(info)
    };
    let is_login = |info: &libc::proc_bsdinfo| {
        let name: Vec<u8> = info.pbi_comm.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
        name == b"login"
    };
    children_of(std::process::id() as libc::pid_t)
        .into_iter()
        .filter_map(|pid| {
            let me = info(pid)?;
            let shell = if is_login(&me) { children_of(pid).into_iter().find_map(info) } else { None };
            Some(Proc {
                pid: me.pbi_pid,
                group: me.pbi_pgid,
                session_leader: me.pbi_flags & SESSION_LEADER != 0,
                foreground: (me.pbi_flags & HAS_TERMINAL != 0 && me.e_tpgid > 0).then_some(me.e_tpgid),
                prompt: shell.map_or(me.pbi_pgid, |s| s.pbi_pgid),
            })
        })
        .collect()
}

/// This app's own child processes: none that can be told apart.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn children() -> Vec<Proc> {
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(foreground: Option<u32>) -> Proc {
        Proc { pid: 40, group: 40, session_leader: true, foreground, prompt: 40 }
    }

    #[test]
    fn a_shell_at_its_prompt_is_not_running_a_command() {
        assert!(!running_in(&[shell(Some(40))]));
        assert!(!running_in(&[]));
    }

    #[test]
    fn a_shell_that_handed_its_terminal_to_a_command_is() {
        assert!(running_in(&[shell(Some(41))]));
        assert!(running_in(&[shell(Some(40)), Proc { pid: 50, group: 50, session_leader: true, foreground: Some(57), prompt: 50 }]));
    }

    #[test]
    fn under_login_the_shell_it_started_has_the_terminal_at_its_prompt() {
        let login = |foreground| Proc { pid: 70, group: 70, session_leader: true, foreground: Some(foreground), prompt: 71 };
        assert!(!running_in(&[login(71)]), "the shell login started, at its prompt");
        assert!(!running_in(&[login(70)]), "before the shell has taken the terminal");
        assert!(running_in(&[login(75)]), "a command the shell started");
    }

    #[test]
    fn a_child_that_is_not_a_terminals_shell_does_not_count() {
        // Started in a group of its own, but no session: a language server,
        // say, run from an app that has a terminal of its own.
        assert!(!running_in(&[Proc { pid: 60, group: 60, session_leader: false, foreground: Some(7), prompt: 60 }]));
        // In the app's own group, with the app's own terminal.
        assert!(!running_in(&[Proc { pid: 61, group: 9, session_leader: false, foreground: Some(7), prompt: 9 }]));
        // A session of its own with no terminal.
        assert!(!running_in(&[Proc { pid: 62, group: 62, session_leader: true, foreground: None, prompt: 62 }]));
    }

    #[test]
    fn proc_stat_is_read_however_the_program_is_named() {
        let stat = "4242 (my (odd) sh) S 4000 4242 4242 34817 4300 4194304 120 0 0 0 1 0 0 0 20 0 1 0 999 1 1 18446744073709551615";
        assert_eq!(parse_stat(stat), Some(Proc { pid: 4242, group: 4242, session_leader: true, foreground: Some(4300), prompt: 4242 }));
        assert_eq!(stat_name(stat), Some("my (odd) sh"));
        // No terminal: no foreground group, whatever the field says.
        let stat = "77 (rust-analyzer) S 4000 77 4000 0 -1 4194304";
        assert_eq!(parse_stat(stat), Some(Proc { pid: 77, group: 77, session_leader: false, foreground: None, prompt: 77 }));
        assert_eq!(parse_stat("garbage"), None);
    }
}

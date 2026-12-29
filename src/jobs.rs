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
//! Windows has no such thing. There a command counts as running while a
//! console program the shell started, directly or through another, is
//! still there: `cargo`, `ping`, `git`. Work a shell does itself, as
//! PowerShell does for its own commands (`Start-Sleep`, `Copy-Item`), and
//! commands inside WSL cannot be seen, so NeoTerm warns of a restart there.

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

#[cfg_attr(not(any(test, target_os = "linux", target_os = "macos")), allow(dead_code))]
impl Proc {
    /// Whether this is a terminal's shell that has handed the terminal to
    /// a command of its own.
    fn running_a_command(&self) -> bool {
        self.session_leader && self.group == self.pid && self.foreground.is_some_and(|f| f != self.group && f != self.prompt)
    }
}

/// Whether a command is running in the terminal of any of `children`.
#[cfg_attr(not(any(test, target_os = "linux", target_os = "macos")), allow(dead_code))]
pub fn running_in(children: &[Proc]) -> bool {
    children.iter().any(Proc::running_a_command)
}

/// Whether a command is running in any of this app's own terminals now.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn command_running() -> bool {
    running_in(&children())
}

/// Elsewhere, no command is seen running.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn command_running() -> bool {
    false
}

/// Whether a command is running in any of this app's own terminals now, as
/// far as Windows shows: see the top of this file.
#[cfg(windows)]
pub fn command_running() -> bool {
    windows::table().is_some_and(|t| windows_running_in(std::process::id(), &t))
}

/// A process as Windows lists it, as much as tells whether it is a command
/// running in one of NeoTerm's terminals.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct WinProc {
    pub pid: u32,
    pub parent: u32,
    /// Its program's file name, `pwsh.exe`.
    pub name: String,
    /// Whether its program is a console program, as against one with
    /// windows (Notepad), which a restart leaves running.
    pub console: bool,
    /// When it started, in any unit that orders; 0 if not known.
    pub started: u64,
}

/// Programs that wait at a prompt, or keep a console, rather than being a
/// command: a shell started from the shell, Git's `bash.exe` that starts
/// the real one, the console host Windows starts beside each terminal.
#[cfg_attr(not(windows), allow(dead_code))]
const SHELLS: &[&str] = &[
    "cmd.exe", "powershell.exe", "pwsh.exe", "bash.exe", "sh.exe", "zsh.exe", "fish.exe", "nu.exe", "elvish.exe", "xonsh.exe", "wsl.exe", "wslhost.exe", "conhost.exe", "openconsole.exe",
];

/// Whether, among `table`, a command is running in a terminal of the app
/// whose process is `app`: a console program, other than a shell, that one
/// of the app's shells started, directly or through others.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn windows_running_in(app: u32, table: &[WinProc]) -> bool {
    // A child started after its parent: Windows reuses the numbers of
    // processes that ended, so a process whose parent ended can name one
    // that started later.
    let born_of = |child: &WinProc, parent: &WinProc| child.parent == parent.pid && child.pid != parent.pid && (child.started == 0 || parent.started == 0 || child.started >= parent.started);
    let Some(me) = table.iter().find(|p| p.pid == app) else { return false };
    let mut seen = vec![app];
    let mut next: Vec<&WinProc> = table.iter().filter(|p| born_of(p, me)).collect();
    while let Some(p) = next.pop() {
        if seen.contains(&p.pid) {
            continue;
        }
        seen.push(p.pid);
        // The app's own children are its shells and console hosts.
        if p.parent != app && p.console && !SHELLS.contains(&p.name.to_ascii_lowercase().as_str()) {
            return true;
        }
        // Not below a window program the shell opened: what it runs is
        // its own, and a restart leaves it alone.
        if p.console {
            next.extend(table.iter().filter(|c| born_of(c, p)));
        }
    }
    false
}

/// The subsystem a program's file says it runs in, read from the start of
/// the file: 3 for a console program, 2 for one with windows.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn subsystem(header: &[u8]) -> Option<u16> {
    let at = |i: usize, n: usize| header.get(i..i + n);
    if at(0, 2)? != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(at(0x3c, 4)?.try_into().ok()?) as usize;
    if at(pe, 4)? != b"PE\0\0" {
        return None;
    }
    // After the signature, the 20-byte file header; the subsystem is 68
    // bytes into the optional header, for 32- and 64-bit programs alike.
    Some(u16::from_le_bytes(at(pe + 4 + 20 + 68, 2)?.try_into().ok()?))
}

#[cfg(windows)]
mod windows {
    use super::{WinProc, subsystem};
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};

    /// Every process there is, with what [`WinProc`] holds. Finding out a
    /// program's kind and start takes opening it, so that is done only for
    /// processes under this app: the rest are left console and unknown.
    pub fn table() -> Option<Vec<WinProc>> {
        let mut all = vec![];
        // SAFETY: a snapshot of processes, read with an entry of the size
        // it says, and closed after.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut e) != 0;
            while ok {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                all.push(WinProc { pid: e.th32ProcessID, parent: e.th32ParentProcessID, name: String::from_utf16_lossy(&e.szExeFile[..len]), console: true, started: 0 });
                ok = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
        }
        // Only what is under this app needs looking at closely.
        let me = std::process::id();
        let mut under = vec![me];
        let mut grew = true;
        while grew {
            grew = false;
            for p in &all {
                if under.contains(&p.parent) && !under.contains(&p.pid) {
                    under.push(p.pid);
                    grew = true;
                }
            }
        }
        for p in all.iter_mut().filter(|p| under.contains(&p.pid)) {
            let (path, started) = look_at(p.pid);
            p.started = started;
            // A program that cannot be read is taken as a console one: a
            // restart then waits for it, rather than stopping it.
            p.console = path.and_then(|path| header(&path)).and_then(|h| subsystem(&h)).is_none_or(|s| s != 2);
        }
        Some(all)
    }

    /// A process's program and when it started.
    fn look_at(pid: u32) -> (Option<std::path::PathBuf>, u64) {
        // SAFETY: the handle is checked, read from with buffers of the
        // sizes said, and closed.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return (None, 0);
            }
            let mut name = vec![0u16; 32768];
            let mut len = name.len() as u32;
            let path = (QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut len) != 0).then(|| std::path::PathBuf::from(String::from_utf16_lossy(&name[..len as usize])));
            let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
            let started = if GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) != 0 { (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime) } else { 0 };
            CloseHandle(h);
            (path, started)
        }
    }

    /// The start of a program's file, enough to hold its headers.
    fn header(path: &std::path::Path) -> Option<Vec<u8>> {
        use std::io::Read;
        let mut buf = vec![0u8; 1024];
        let n = std::fs::File::open(path).ok()?.read(&mut buf).ok()?;
        buf.truncate(n);
        Some(buf)
    }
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

    fn win(pid: u32, parent: u32, name: &str, console: bool) -> WinProc {
        WinProc { pid, parent, name: name.into(), console, started: u64::from(pid) }
    }

    /// NeoTerm with PowerShell at its prompt, in the console host that
    /// Windows starts beside it.
    fn at_prompt() -> Vec<WinProc> {
        vec![win(10, 1, "neo-terminal.exe", false), win(20, 10, "pwsh.exe", true), win(21, 10, "OpenConsole.exe", true)]
    }

    #[test]
    fn a_windows_shell_at_its_prompt_runs_no_program() {
        assert!(!windows_running_in(10, &at_prompt()));
        assert!(!windows_running_in(10, &[]));
    }

    #[test]
    fn a_program_a_windows_shell_started_is_a_command_running() {
        let mut t = at_prompt();
        t.push(win(30, 20, "cargo.exe", true));
        assert!(windows_running_in(10, &t));
        // Started by a batch file the shell runs.
        let mut t = at_prompt();
        t.extend([win(30, 20, "cmd.exe", true), win(31, 30, "PING.EXE", true)]);
        assert!(windows_running_in(10, &t));
    }

    #[test]
    fn shells_window_programs_and_strangers_are_not_commands_running() {
        let with = |more: Vec<WinProc>| {
            let mut t = at_prompt();
            t.extend(more);
            windows_running_in(10, &t)
        };
        assert!(!with(vec![win(30, 20, "notepad.exe", false)]), "a window program it opened, which a restart leaves open");
        assert!(!with(vec![win(30, 20, "cmd.exe", true)]), "another shell, at its prompt");
        assert!(!with(vec![win(30, 20, "bash.exe", true), win(31, 30, "bash.exe", true)]), "Git's bash, which starts the real one");
        assert!(!with(vec![win(50, 99, "ping.exe", true)]), "someone else's");
        assert!(!with(vec![win(30, 20, "Code.exe", false), win(31, 30, "git.exe", true)]), "what a window program it opened runs, which a restart leaves alone");
        let mut stranger = win(30, 20, "ping.exe", true);
        stranger.started = 5;
        assert!(!with(vec![stranger]), "started before the shell: its parent was another process that had the same number");
    }

    #[test]
    fn a_programs_header_says_whether_it_is_a_console_program() {
        let header = |subsystem: u16| {
            let mut h = vec![0u8; 0x200];
            h[0..2].copy_from_slice(b"MZ");
            h[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
            h[0x80..0x84].copy_from_slice(b"PE\0\0");
            h[0x80 + 0x5c..0x80 + 0x5e].copy_from_slice(&subsystem.to_le_bytes());
            h
        };
        assert_eq!(subsystem(&header(3)), Some(3), "console");
        assert_eq!(subsystem(&header(2)), Some(2), "window");
        assert_eq!(subsystem(b"MZ"), None);
        assert_eq!(subsystem(&[0u8; 0x200]), None);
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

//! NeoTerm: a GPU-drawn terminal emulator.
//!
//! Terminal emulation and the pty come from `alacritty_terminal`; Neo draws
//! the grid and handles input.
//!
//!     cargo run -p neo-terminal [folder]
//!     cargo run -p neo-terminal -- --snapshot target/snapshots
//!
//! Copy and paste with Command+C and Command+V on macOS, Ctrl+Shift+C and
//! Ctrl+Shift+V elsewhere. Shift+Page Up and Page Down scroll the history.

// Release builds on Windows open no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod jobs;
mod shells;

use std::path::PathBuf;

use neo::frp::{Behavior, Mut};
use neo::prelude::*;
use neo::{Image, Inputs, Outputs, Reactive, Size};
use neo_desktop::control::{Commands, Effect, Reply};
use neo_desktop::fs::home_dir;
use neo_desktop::reactive::Shared;
use neo_desktop::{Desktop, DesktopMsg};
use neo_term::{Program, Shell, TermMsg};
use serde_json::json;

#[derive(Clone)]
enum Msg {
    /// Something that happened in the terminal.
    Term(TermMsg),
    /// The shells found on this computer.
    Shells(Vec<Found>),
    /// Run this one of them in place of what is running.
    Run(usize),
    /// `terminal.status`, answered with the shell as it stands.
    Status(Reply),
    /// The Settings entry and panel every Neo app has.
    Desktop(DesktopMsg),
}

/// What NeoTerm can be asked to do by name: from a key in its settings
/// file, a hook, or `neo run terminal.…`. The terminal takes most keys for
/// the shell, so a key binding counts only for a press it leaves alone.
fn commands() -> Commands<Msg> {
    Commands::new("neo-terminal", "terminal")
        // What is typed runs in the shell, and what it does can't be taken back.
        .with("type", "text: text", "Types TEXT into the shell, as if at the keyboard; end it with a new line to run it.", |a| Ok(Msg::Term(TermMsg::Reply(a.text(0)?))))
        .effect(Effect::Outward)
        // Ends the shell there, and any command running in it.
        .add("restart", "Starts a new shell in place of the one there, as New session does.", || Msg::Term(TermMsg::Restart))
        .effect(Effect::Outward)
        .query("status", "", "{title: text, shell: text, running: bool, command_running: bool, started_in: path, exit_code?: integer}", "The terminal's title, the shell chosen, whether it runs and runs a command (on Windows, not one PowerShell runs itself), the folder it started in, and how it ended if it has.", |_, reply| Ok(Msg::Status(reply)))
        .effect(Effect::Read)
        .event("title", "title: text", "The program in the terminal set its title, or took it back; an empty title for that.")
        .event("exited", "code?: integer", "The shell ended, with its exit code if it gave one.")
        .event("restarted", "path: path", "A new shell was started, in the folder at path.")
        .desktop(Msg::Desktop)
}

/// What a restart waits for, if anything: a command running in the
/// terminal, which restarting would cut short. A shell waiting at its
/// prompt does not hold a restart, or the terminal could never be
/// restarted while it is open.
fn restart_hold(shell_running: bool, command_running: bool) -> Option<&'static str> {
    (shell_running && command_running).then_some("the command running in the terminal finishes")
}

/// Said before a restart on Windows, where a command can run unseen.
const WINDOWS_WARNING: &str = "On Windows, NeoTerm can't always tell whether a command is still running in its terminal, and restarting would stop it.";

/// What a restart warns of, if anything: on Windows (`windows`), while the
/// shell runs and no command is seen that the restart waits for (`held`),
/// since PowerShell's own commands and those inside WSL can't be seen.
fn restart_warning(windows: bool, shell_running: bool, held: bool) -> Option<&'static str> {
    (windows && shell_running && !held).then_some(WINDOWS_WARNING)
}

/// A shell this computer has, with its icon where it has one.
type Found = (shells::Kind, Option<Image>);

/// The shells there are, and which of them is running.
struct Choice {
    /// Those found on this computer, once they have been looked for.
    found: Vec<Found>,
    /// What the one running is called.
    running: String,
    /// Whether a choice of shell is written down: not when one is given to run.
    keeps: bool,
}

impl Choice {
    /// Beside File, the shell that is running: its menu lists the others.
    /// The system's menu bar on macOS calls it Shell, as every app's menu
    /// there keeps its name.
    fn menus(&self) -> Vec<Menu<Msg>> {
        let mut shells = Menu::new(if cfg!(target_os = "macos") { "Shell".to_owned() } else { self.running.clone() });
        if self.found.is_empty() {
            shells = shells.push(MenuEntry::disabled("Looking for shells…"));
        }
        for (i, (kind, picture)) in self.found.iter().enumerate() {
            let entry = MenuEntry::new(kind.name.clone(), Msg::Run(i));
            shells = shells.push(match picture {
                Some(picture) => entry.icon(picture.clone()),
                None => entry,
            });
        }
        vec![Menu::new("File").push(MenuEntry::new("New Session", Msg::Term(TermMsg::Restart))), shells]
    }
}

/// The shells on this computer, each with its icon.
fn look_for_shells() -> Vec<Found> {
    shells::found().into_iter().map(|kind| (shells::icon(&kind), kind)).map(|(icon, kind)| (kind, icon)).collect()
}

/// NeoTerm, as it starts.
struct Terminal {
    desktop: Desktop,
    shell: Shell,
    choice: Choice,
}

impl Terminal {
    /// A terminal in `cwd`, running `program` or else the shell chosen
    /// last, or else the user's own.
    fn new(cwd: PathBuf, program: Option<Program>) -> Self {
        let keeps = program.is_none() && !cfg!(test);
        let chosen = if keeps { shells::chosen(&neo_desktop::config::File::app("neo-terminal")) } else { None };
        let running = chosen.as_ref().map_or_else(shells::default_name, |k| k.name.clone());
        let program = program.or_else(|| chosen.map(|k| Program::new(k.program, k.args)));
        Self { desktop: Desktop::load(), shell: Shell::new(cwd, program), choice: Choice { found: vec![], running, keeps } }
    }
}

/// What a running NeoTerm holds, for tests to look at.
#[cfg_attr(not(test), allow(dead_code))]
struct Running {
    /// The shell and its screen: a pty and a thread, so changed in place by
    /// what the terminal says happened.
    shell: Mut<Shell>,
    title: Behavior<String>,
    choice: Mut<Choice>,
    shared: Shared<Msg>,
}

impl Reactive for Terminal {
    type Message = Msg;
    type Handle = Running;

    fn build(self, io: Inputs<Msg>) -> (Outputs<Msg>, Running) {
        let shared = Shared::with(&io, self.desktop, commands(), io.ui.filter_map(|m| if let Msg::Desktop(d) = m { Some(d) } else { None }));
        let term = io.ui.filter_map(|m| if let Msg::Term(t) = m { Some(t) } else { None });

        // Looking for shells can take a moment; the terminal does not wait for it.
        io.started
            .listen(|proxy| {
                std::thread::spawn(move || proxy.send(Msg::Shells(look_for_shells())));
            })
            .forever();
        let choice = Mut::new(self.choice);
        choice.on(&io.ui.filter_map(|m| if let Msg::Shells(found) = m { Some(found) } else { None }), |c, found| {
            c.found = found;
            true
        });
        // The shell chosen from the menu, if it is one of those there.
        let chosen = io.ui.filter_map(|m| if let Msg::Run(i) = m { Some(i) } else { None }).snapshot(&choice.map(|c| c.found.clone()), |i, found| found.get(i).map(|(kind, _)| kind.clone())).filter_map(|kind| kind);
        choice.on(&chosen, |c, kind| {
            if c.keeps {
                let _ = shells::keep(&kind);
            }
            c.running = kind.name;
            true
        });

        // The shell starts with the app, and says what happens in it from
        // the pty's thread, through the proxy, as the app's own messages.
        let shell = Mut::new(self.shell);
        shell
            .on(&io.started, |s, proxy| {
                s.start(move |m| {
                    proxy.send(Msg::Term(m));
                });
                true
            })
            // Every message changes what the screen shows, a wakeup most of all.
            .on(&term, |s, m| {
                s.update(m);
                true
            })
            .on(&chosen, |s, kind| {
                s.run(Some(Program::new(kind.program, kind.args)));
                s.focus();
                true
            });

        // The title is what the program last set, until a new shell starts.
        let titles = term
            .filter_map(|m| match m {
                TermMsg::Title(t) => Some(t),
                TermMsg::Restart => Some(None),
                _ => None,
            })
            .merge(&chosen.map(|_| None));
        let title = titles.hold(None).map(|t| t.filter(|t| !t.is_empty()).unwrap_or_else(|| "NeoTerm".into()));

        // What happened, for `neo watch` and hooks.
        let set = term.filter_map(|m| if let TermMsg::Title(t) = m { Some(t) } else { None });
        shared.emit(&set, "title", |t| json!({ "title": t.unwrap_or_default() }));
        let exited = term.filter_map(|m| if let TermMsg::Exited(code) = m { Some(code) } else { None });
        shared.emit(&exited, "exited", |code| json!({ "code": code }));
        // A restart is said to have happened once the new shell is there:
        // in the moment after it was asked for, if it is running.
        let restarted = term.filter(|m| matches!(m, TermMsg::Restart)).map(|_| ()).merge(&chosen.map(|_| ())).delay().snapshot(&shell.map(|s| s.running().then(|| s.cwd.display().to_string())), |_, path| path);
        shared.emit(&restarted.filter_map(|path| path), "restarted", |path| json!({ "path": path }));

        // A restart from NeoToolbox, or after an update, waits while a
        // command runs in the terminal; looked at as often as the settings.
        // On Windows, where some can't be seen, it warns while none is.
        {
            let shell = shell.clone();
            shared
                .poll
                .listen(move |()| {
                    let running = shell.with(Shell::running);
                    let hold = restart_hold(running, running && jobs::command_running());
                    neo_desktop::update::hold_restart(hold);
                    neo_desktop::update::warn_restart(restart_warning(cfg!(windows), running, hold.is_some()));
                })
                .forever();
        }

        // `terminal.status`: the shell, its title and the shell chosen, as they stand.
        let asked = io.ui.filter_map(|m| if let Msg::Status(r) = m { Some(r) } else { None });
        let status = shell.map(|s| (s.running(), s.cwd.clone(), s.exited)).zip(&title, |s, t| (s, t)).zip(&choice.map(|c| c.running.clone()), |(s, t), name| (s, t, name));
        shared.answer(&asked, &status, |((running, cwd, exited), title, shell)| {
            let mut a = json!({ "title": title, "shell": shell, "running": running, "command_running": *running && jobs::command_running(), "started_in": cwd });
            if let Some(Some(code)) = exited {
                a["exit_code"] = json!(code);
            }
            a
        });

        let content = shell.map(|s| s.view(Msg::Term));
        let mut out = Outputs::new(shared.with_settings(&content, "NeoTerm Settings", Msg::Desktop));
        out.title = title.clone();
        out.menus = choice.map(Choice::menus);
        out.window = WindowSettings { size: Size::new(900.0, 580.0), min_size: Some(Size::new(360.0, 200.0)), app_id: Some("org.neo.Terminal".into()), ..Default::default() };
        out.on_key = shared.on_key(|_| None);
        shared.dress(&mut out, &io, Msg::Desktop);
        (out, Running { shell, title, choice, shared })
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--snapshot") {
        snapshots(PathBuf::from(args.get(i + 1).cloned().unwrap_or_else(|| "target/snapshots".into())));
        return;
    }
    let cwd = args.first().map(PathBuf::from).unwrap_or_else(home_dir);
    if let Err(e) = neo::run_reactive(Terminal::new(cwd, None)) {
        eprintln!("neo-terminal: {e}");
        std::process::exit(1);
    }
}

fn harness(app: Terminal) -> neo::testing::ReactiveHarness<Terminal> {
    neo::testing::reactive(app, Size::new(900.0, 580.0)).expect("GPU")
}

fn snapshots(dir: PathBuf) {
    use std::time::Duration;
    std::fs::create_dir_all(&dir).expect("create snapshot dir");
    // A fixed script, so the snapshot does not depend on the user's shell setup.
    let script = r#"printf '\033]0;neo@aurora: ~/neo\007'
printf '\033[1;32mneo@aurora\033[0m:\033[1;34m~/neo\033[0m$ ls\n'
printf '\033[1;34mapps\033[0m  \033[1;34mcrates\033[0m  Cargo.lock  Cargo.toml  README.md\n'
printf '\033[1;32mneo@aurora\033[0m:\033[1;34m~/neo\033[0m$ cargo test -q\n'
printf 'running 52 tests\n'
printf '\033[32m....................................................\033[0m\n'
printf 'test result: \033[32mok\033[0m. 52 passed; 0 failed\n\n'
for i in 0 1 2 3 4 5 6 7; do printf "\033[4${i}m  \033[0m"; done; printf '\n'
for i in 0 1 2 3 4 5 6 7; do printf "\033[10${i}m  \033[0m"; done; printf '\n\n'
printf '\033[1mbold\033[0m \033[3mitalic\033[0m \033[4munderline\033[0m \033[7minverse\033[0m \033[2mdim\033[0m \033[9mstrike\033[0m\n'
printf '\033[38;2;255;97;136mtrue\033[38;2;169;220;118mcolour\033[0m 你好 ✓ → λ\n\n'
printf '\033[1;32mneo@aurora\033[0m:\033[1;34m~/neo\033[0m$ '
sleep 5"#;
    for (name, scheme) in [("terminal-dark", neo_desktop::SchemePref::Dark), ("terminal-light", neo_desktop::SchemePref::Light)] {
        let shell = Program::new("/bin/sh".into(), vec!["-c".into(), script.into()]);
        let mut app = Terminal::new(home_dir(), Some(shell));
        app.desktop.appearance.scheme = scheme;
        let mut h = harness(app);
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(40));
            h.advance(Duration::from_millis(40));
        }
        let path = dir.join(format!("{name}.png"));
        h.save_png(&path, 1.0).expect("write png");
        println!("wrote {}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neo_desktop::control::Invocation;

    #[test]
    fn every_command_that_takes_nothing_resolves() {
        let c = commands();
        for info in c.commands().filter(|i| i.args.is_empty()) {
            assert!(c.resolve(&Invocation::new(&info.name)).is_ok(), "{} did not resolve", info.name);
        }
    }

    #[test]
    fn type_hands_its_text_to_the_shell() {
        let c = commands();
        let run = Invocation { name: "terminal.type".into(), args: vec![json!("ls\n")] };
        assert!(matches!(c.resolve(&run), Ok(Msg::Term(TermMsg::Reply(t))) if t == "ls\n"));
        assert!(c.resolve(&Invocation::new("terminal.type")).is_err_and(|e| e.contains("needs text")));
    }

    #[test]
    fn a_typed_command_refuses_a_bad_argument() {
        let c = commands();
        let e = c.resolve(&Invocation { name: "terminal.type".into(), args: vec![json!("ls"), json!("-la")] }).err().unwrap();
        assert!(e.contains("at most 1 argument"), "{e}");
        let e = c.resolve(&Invocation { name: "terminal.restart".into(), args: vec![json!("now")] }).err().unwrap();
        assert!(e.contains("takes no arguments"), "{e}");
        // A number typed is typed as its text.
        assert!(matches!(c.resolve(&Invocation { name: "terminal.type".into(), args: vec![json!(42)] }), Ok(Msg::Term(TermMsg::Reply(t))) if t == "42"));
    }

    #[test]
    fn every_command_says_what_it_does_and_takes_typed_arguments() {
        for c in commands().commands() {
            assert!(c.effect.is_some(), "{} has no effect", c.name);
            assert!(c.params.is_some(), "{} is untyped", c.name);
        }
        for e in commands().events() {
            assert!(e.params.iter().all(|p| p.ty != neo_desktop::control::Type::Any), "{} has an untyped field", e.name);
        }
    }

    #[test]
    fn status_answers_with_the_shell_as_it_stands() {
        let mut h = waiting();
        let ask = |h: &mut neo::testing::ReactiveHarness<Terminal>| {
            let (m, answer) = h.app().handle().shared.control.with(|c| c.commands().resolve_asking(&Invocation::new("terminal.status"))).unwrap();
            h.app_mut().send(m);
            answer.unwrap().wait().unwrap()
        };
        h.app_mut().send(Msg::Term(TermMsg::Title(Some("make".into()))));
        let got = ask(&mut h);
        let folder = std::env::temp_dir().display().to_string();
        assert_eq!((got["title"].clone(), got["running"].clone(), got["started_in"].clone()), (json!("make"), json!(true), json!(folder)), "{got}");
        assert!(got["shell"].is_string() && got["command_running"].is_boolean() && got.get("exit_code").is_none(), "{got}");
        h.app_mut().send(Msg::Term(TermMsg::Exited(Some(2))));
        let got = ask(&mut h);
        assert_eq!((got["running"].clone(), got["command_running"].clone(), got["exit_code"].clone()), (json!(false), json!(false), json!(2)), "{got}");
    }

    /// A terminal running a program that only waits, so nothing it prints
    /// gets in the way.
    fn waiting() -> neo::testing::ReactiveHarness<Terminal> {
        let program = if cfg!(windows) { Program::new("cmd.exe".into(), vec![]) } else { Program::new("/bin/sh".into(), vec!["-c".into(), "sleep 5".into()]) };
        harness(Terminal::new(std::env::temp_dir(), Some(program)))
    }

    #[test]
    fn the_title_is_what_the_program_last_set_until_a_new_shell() {
        let mut h = waiting();
        let title = |h: &neo::testing::ReactiveHarness<Terminal>| h.app().handle().title.sample();
        assert_eq!(title(&h), "NeoTerm");
        h.app_mut().send(Msg::Term(TermMsg::Title(Some("vim notes.md".into()))));
        assert_eq!(title(&h), "vim notes.md");
        assert_eq!(h.title(), "vim notes.md");
        h.app_mut().send(Msg::Term(TermMsg::Title(None)));
        assert_eq!(title(&h), "NeoTerm");
        h.app_mut().send(Msg::Term(TermMsg::Title(Some("top".into()))));
        h.app_mut().send(Msg::Term(TermMsg::Restart));
        assert_eq!(title(&h), "NeoTerm");
        assert!(h.app().handle().shell.with(|s| s.running()));
    }

    #[test]
    fn the_shells_are_in_a_menu_beside_file_and_choosing_one_runs_it() {
        let mut h = waiting();
        let found = look_for_shells();
        assert!(!found.is_empty());
        if cfg!(windows) {
            assert!(found.iter().all(|(_, icon)| icon.is_some()), "every shell on Windows has an icon of its own");
        }
        h.app_mut().send(Msg::Shells(found.clone()));
        let menus = h.app().handle().choice.with(Choice::menus);
        assert_eq!((menus[0].title.as_str(), menus[1].entries.len()), ("File", found.len()), "one entry to a shell, after File");
        assert_eq!(menus[1].entries.iter().map(|e| e.icon.is_some()).collect::<Vec<_>>(), found.iter().map(|(_, icon)| icon.is_some()).collect::<Vec<_>>());
        // Choosing one names the menu after it, and the title is its own
        // again. Nothing is written down: this terminal was given what to run.
        h.app_mut().send(Msg::Term(TermMsg::Title(Some("vim".into()))));
        let last = found.len() - 1;
        h.app_mut().send(Msg::Run(last));
        assert_eq!(h.app().handle().choice.with(|c| c.running.clone()), found[last].0.name);
        assert_eq!(h.app().handle().title.sample(), "NeoTerm");
        assert!(h.app().handle().shell.with(|s| s.running()));
        // One that is not there is not run.
        h.app_mut().send(Msg::Run(found.len()));
        assert_eq!(h.app().handle().choice.with(|c| c.running.clone()), found[last].0.name);
    }

    #[test]
    fn a_restart_waits_while_a_command_runs_in_the_terminal() {
        assert_eq!(restart_hold(true, false), None, "a shell at its prompt does not hold a restart");
        assert_eq!(restart_hold(true, true), Some("the command running in the terminal finishes"));
        assert_eq!(restart_hold(false, true), None, "nothing is running once the shell has ended");
    }

    #[test]
    fn on_windows_a_restart_warns_unless_it_waits_for_a_command_it_sees() {
        assert_eq!(restart_warning(true, true, false), Some(WINDOWS_WARNING), "nothing seen running, which is not to say nothing is");
        assert_eq!(restart_warning(true, true, true), None, "a command it sees: it waits for it instead");
        assert_eq!(restart_warning(true, false, false), None, "the shell has ended: nothing to stop");
        assert_eq!(restart_warning(false, true, false), None, "Linux and macOS can tell");
    }

    /// A real shell, with job control, running a real command: it is seen
    /// running, and seen ending.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_command_typed_into_the_shell_is_seen_running_until_it_ends() {
        use std::time::{Duration, Instant};
        let until = |what: &str, want: bool, within: Duration| {
            let start = Instant::now();
            while jobs::command_running() != want {
                assert!(start.elapsed() < within, "{what}");
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        let mut h = harness(Terminal::new(std::env::temp_dir(), Some(Program::new("/bin/sh".into(), vec!["-i".into()]))));
        assert!(h.app().handle().shell.with(|s| s.running()));
        std::thread::sleep(Duration::from_millis(300));
        until("the shell at its prompt", false, Duration::from_secs(5));
        h.app_mut().send(Msg::Term(TermMsg::Reply("sleep 2\n".into())));
        until("sleep running in the foreground", true, Duration::from_secs(5));
        assert_eq!(restart_hold(true, jobs::command_running()), Some("the command running in the terminal finishes"));
        until("the shell back at its prompt", false, Duration::from_secs(10));
        assert_eq!(restart_hold(true, jobs::command_running()), None);
    }

    #[test]
    fn what_happens_in_the_shell_is_said_to_have_happened() {
        let mut h = waiting();
        let (tx, rx) = std::sync::mpsc::channel();
        h.app().handle().shared.control.with(|c| c.watch(tx));
        h.app_mut().send(Msg::Term(TermMsg::Title(Some("make".into()))));
        h.app_mut().send(Msg::Term(TermMsg::Exited(Some(2))));
        assert!(h.app().handle().shell.with(|s| !s.running()));
        h.app_mut().send(Msg::Term(TermMsg::Restart));
        let said: Vec<String> = rx.try_iter().collect();
        let at = |name: &str| said.iter().position(|e| e.contains(&format!("\"terminal.{name}\"")));
        assert!(said.iter().any(|e| e.contains("\"title\":\"make\"")), "{said:?}");
        assert!(said.iter().any(|e| e.contains("\"code\":2")), "{said:?}");
        // The restart is said once the new shell is running, after the rest.
        let path = std::env::temp_dir().display().to_string();
        assert!(said.iter().any(|e| e.contains("restarted") && e.contains(&json!(path).to_string())), "{said:?}");
        assert!(at("restarted") > at("exited"), "{said:?}");
    }
}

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

use std::path::PathBuf;

use neo::frp::{Behavior, Mut};
use neo::prelude::*;
use neo::{Inputs, Outputs, Reactive, Size};
use neo_desktop::control::Commands;
use neo_desktop::fs::home_dir;
use neo_desktop::reactive::Shared;
use neo_desktop::{Desktop, DesktopMsg};
use neo_term::{Program, Shell, TermMsg};
use serde_json::json;

#[derive(Clone)]
enum Msg {
    /// Something that happened in the terminal.
    Term(TermMsg),
    /// The Settings entry and panel every Neo app has.
    Desktop(DesktopMsg),
}

/// What NeoTerm can be asked to do by name: from a key in its settings
/// file, a hook, or `neo run terminal.…`. The terminal takes most keys for
/// the shell, so a key binding counts only for a press it leaves alone.
fn commands() -> Commands<Msg> {
    Commands::new("neo-terminal", "terminal")
        .with("type", "TEXT", "Types TEXT into the shell, as if at the keyboard; end it with a new line to run it.", |a| Ok(Msg::Term(TermMsg::Reply(a.text(0)?))))
        .add("restart", "Starts a new shell in place of the one there, as New session does.", || Msg::Term(TermMsg::Restart))
        .event("title", "title", "The program in the terminal set its title, or took it back; an empty title for that.")
        .event("exited", "code", "The shell ended, with its exit code if it gave one.")
        .event("restarted", "path", "A new shell was started, in the folder at path.")
        .desktop(Msg::Desktop)
}

/// NeoTerm, as it starts.
struct Terminal {
    desktop: Desktop,
    shell: Shell,
}

impl Terminal {
    fn new(cwd: PathBuf, program: Option<Program>) -> Self {
        Self { desktop: Desktop::load(), shell: Shell::new(cwd, program) }
    }
}

/// What a running NeoTerm holds, for tests to look at.
#[cfg_attr(not(test), allow(dead_code))]
struct Running {
    /// The shell and its screen: a pty and a thread, so changed in place by
    /// what the terminal says happened.
    shell: Mut<Shell>,
    title: Behavior<String>,
    shared: Shared<Msg>,
}

impl Reactive for Terminal {
    type Message = Msg;
    type Handle = Running;

    fn build(self, io: Inputs<Msg>) -> (Outputs<Msg>, Running) {
        let shared = Shared::with(&io, self.desktop, commands(), io.ui.filter_map(|m| if let Msg::Desktop(d) = m { Some(d) } else { None }));
        let term = io.ui.filter_map(|m| if let Msg::Term(t) = m { Some(t) } else { None });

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
            });

        // The title is what the program last set, until a new shell starts.
        let titles = term.filter_map(|m| match m {
            TermMsg::Title(t) => Some(t),
            TermMsg::Restart => Some(None),
            _ => None,
        });
        let title = titles.hold(None).map(|t| t.filter(|t| !t.is_empty()).unwrap_or_else(|| "NeoTerm".into()));

        // What happened, for `neo watch` and hooks.
        let set = term.filter_map(|m| if let TermMsg::Title(t) = m { Some(t) } else { None });
        shared.emit(&set, "title", |t| json!({ "title": t.unwrap_or_default() }));
        let exited = term.filter_map(|m| if let TermMsg::Exited(code) = m { Some(code) } else { None });
        shared.emit(&exited, "exited", |code| json!({ "code": code }));
        // A restart is said to have happened once the new shell is there:
        // in the moment after it was asked for, if it is running.
        let restarted = term.filter(|m| matches!(m, TermMsg::Restart)).delay().snapshot(&shell.map(|s| s.running().then(|| s.cwd.display().to_string())), |_, path| path);
        shared.emit(&restarted.filter_map(|path| path), "restarted", |path| json!({ "path": path }));

        let content = shell.map(|s| s.view(Msg::Term));
        let mut out = Outputs::new(shared.with_settings(&content, "NeoTerm Settings", Msg::Desktop));
        out.title = title.clone();
        out.window = WindowSettings { size: Size::new(900.0, 580.0), min_size: Some(Size::new(360.0, 200.0)), app_id: Some("org.neo.Terminal".into()), ..Default::default() };
        out.on_key = shared.on_key(|_| None);
        shared.dress(&mut out, &io, Msg::Desktop);
        (out, Running { shell, title, shared })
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

    /// A terminal running a program that only waits, so nothing it prints
    /// gets in the way.
    fn waiting() -> neo::testing::ReactiveHarness<Terminal> {
        let program = Program::new("/bin/sh".into(), vec!["-c".into(), "sleep 5".into()]);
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

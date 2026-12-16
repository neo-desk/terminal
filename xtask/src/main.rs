//! Project tasks for NeoTerm: `cargo xtask install`, `install --from stable`,
//! `uninstall`, `icons`, `package` and `manifest`. See `neo_xtask`.

use std::process::ExitCode;

use neo_theme::{Color, icons};
use neo_xtask::{AppInfo, Project};

const APPS: &[AppInfo] = &[
    AppInfo { bin: "neo-terminal", id: "org.neo.Terminal", name: "NeoTerm", former: "Neo Terminal", glyph: icons::SQUARE_TERMINAL, top: Color::hex(0x3A383B), bottom: Color::hex(0x161516), ink: Color::hex(0xA9DC76), background: false },
];

fn main() -> ExitCode {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives in the workspace").to_path_buf();
    neo_xtask::main(Project { root, apps: APPS, repository: env!("CARGO_PKG_REPOSITORY") })
}

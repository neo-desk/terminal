# NeoTerm

A GPU-drawn terminal using `alacritty_terminal` for emulation and the pty: 256 and true colour, bold, underline, inverse, wide characters, scrollback, mouse selection, copy and paste, bracketed paste and window titles. **Shell** in the menu bar opens any of the shells this computer has in place of the one running: on Windows PowerShell, the Command Prompt, Git Bash and each Linux there is under WSL, and elsewhere those listed in `/etc/shells`.

Part of [Neo](https://github.com/neo-desk/toolkit), whose toolkit and shared parts it takes at the revision named in `Cargo.toml`.

```sh
cargo run                         # run it from here
cargo xtask install               # build it and add it to this computer's app launcher, following stable
cargo xtask install --from stable # or install the newest release (or --from nightly)
cargo xtask uninstall
cargo test
```

## Releases and updates

A tag `vX.Y.Z` matching the version in `Cargo.toml` releases that version on the **stable** channel; `main` is released every night it changes on the **nightly** channel, as the pre-release tagged `nightly` (`.github/workflows/release.yml`). An installed NeoTerm looks at its channel when it starts, and installs anything newer to run from the next time it opens; while it runs, a notification says when something new is out. Its settings (⌘, or Ctrl+,) choose the channel, or Settings ▸ Updates does for every Neo app. A restart asked for from NeoToolbox, or after an update, waits while a command is running in the terminal, so it is not cut short; a shell at its prompt does not hold it. Linux and macOS can tell; on Windows a restart goes ahead at once.

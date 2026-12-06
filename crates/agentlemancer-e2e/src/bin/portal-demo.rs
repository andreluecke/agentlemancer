//! **A human-eyeball demo of the shipped portal** — draws one portal into a tty device you name.
//!
//! ```text
//! # in a THROWAWAY pane you just opened, and only there:
//! tty                       # -> /dev/ttys015
//! # in another pane:
//! cargo run -p agentlemancer-e2e --bin portal-demo -- /dev/ttys015
//! cargo run -p agentlemancer-e2e --bin portal-demo -- /dev/ttys015 --ansi256
//! ```
//!
//! It **refuses to run without an explicit tty argument**, and refuses anything that is not a
//! character device under `/dev/tty*` or `/dev/pts/*`. There is no discovery, no "current pane"
//! default and no `--all`: the only pane it can ever touch is one a human typed the name of.
//! That is the whole safety story, and it is deliberately cruder than agentlemancer's own — a demo
//! that guessed which pane you meant is exactly the accident this spike existed to avoid.
//! agentlemancer itself never takes a tty from a human: it uses the one `wezterm cli list` reported
//! for the pane the user designated, and only when `[portal] animation = true`.
//!
//! What it leaves behind: a rectangle of blank cells in the middle of the pane (see
//! `agentlemancer_system::portal::Portal::blanked`). In a shell, press `Ctrl-L`. In a full-screen TUI,
//! anything that makes it repaint clears it. Nothing is written to the harness's input.

use std::path::{Path, PathBuf};

use agentlemancer_system::portal::{MIN_COLS, MIN_ROWS, Palette, Portal, play_on_tty};

/// The pane size used when the terminal's own size could not be read — announced, never silent.
const FALLBACK_SIZE: (u16, u16) = (80, 24);

fn main() -> std::process::ExitCode {
    match run() {
        Ok(message) => {
            println!("{message}");
            std::process::ExitCode::SUCCESS
        }
        Err(refusal) => {
            eprintln!("portal-demo: {refusal}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Parses the command line, checks the target, and plays one portal.
fn run() -> Result<String, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut target: Option<PathBuf> = None;
    let mut palette = Palette::TrueColor;
    for arg in &args {
        match arg.as_str() {
            "--ansi256" => palette = Palette::Ansi256,
            "--truecolor" => palette = Palette::TrueColor,
            other if other.starts_with('-') => {
                return Err(format!("unknown option {other}; {USAGE}"));
            }
            other if target.is_none() => target = Some(PathBuf::from(other)),
            other => return Err(format!("more than one tty given ({other}); {USAGE}")),
        }
    }
    let Some(target) = target else {
        return Err(format!("no tty given, and there is no default. {USAGE}"));
    };
    check_target(&target)?;

    let (cols, rows) = if let Some(size) = terminal_size(&target) {
        size
    } else {
        eprintln!(
            "portal-demo: could not read {}'s size with `stty`; drawing for {}x{} instead",
            target.display(),
            FALLBACK_SIZE.0,
            FALLBACK_SIZE.1,
        );
        FALLBACK_SIZE
    };
    let Some(portal) = Portal::new(cols, rows, palette) else {
        return Err(format!(
            "{} is {cols}x{rows}, under the {MIN_COLS}x{MIN_ROWS} minimum — a portal is skipped \
             rather than drawn badly",
            target.display(),
        ));
    };
    let took = portal.duration();
    play_on_tty(&target, &portal).map_err(|error| {
        format!(
            "writing to {}: {error}. Nothing was sent to the program's input.",
            target.display()
        )
    })?;
    Ok(format!(
        "drew a {cols}x{rows} portal on {} in {took:?}; the blank box it left is cleared by any \
         repaint (Ctrl-L in a shell)",
        target.display(),
    ))
}

/// How to invoke this, quoted in every refusal.
const USAGE: &str =
    "usage: portal-demo /dev/ttysNNN [--ansi256] — run `tty` in a throwaway pane to find its name";

/// Refuses anything that is not plainly a terminal device.
fn check_target(target: &Path) -> Result<(), String> {
    let shown = target.display();
    let name = target.to_string_lossy();
    if !(name.starts_with("/dev/tty") || name.starts_with("/dev/pts/")) {
        return Err(format!(
            "{shown} is not under /dev/tty* or /dev/pts/*, so it is not a pane's terminal device"
        ));
    }
    let meta = std::fs::metadata(target).map_err(|error| format!("{shown}: {error}"))?;
    if !is_char_device(&meta) {
        return Err(format!("{shown} is not a character device"));
    }
    Ok(())
}

/// Whether a path's metadata describes a character device.
fn is_char_device(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::FileTypeExt as _;
    meta.file_type().is_char_device()
}

/// The target terminal's size, read with `stty` — an ioctl on the device, never a write to it and
/// never a query the host harness could see.
fn terminal_size(target: &Path) -> Option<(u16, u16)> {
    // macOS spells it `-f`, GNU coreutils `-F`; try both rather than branch on the platform.
    for flag in ["-f", "-F"] {
        let output = std::process::Command::new("stty")
            .arg(flag)
            .arg(target)
            .arg("size")
            .output()
            .ok()?;
        if !output.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut parts = text.split_whitespace();
        let rows: u16 = parts.next()?.parse().ok()?;
        let cols: u16 = parts.next()?.parse().ok()?;
        return Some((cols, rows));
    }
    None
}

//! ADR-0058: at 40 columns the footer draws the notice for two Spells claiming one key as a whole
//! form, never its first line alone (journey J75 of `docs/acceptance/spell-files.feature`).
//!
//! The built cockpit 40 columns wide, in each presentation, with `a.toml` and `b.toml` both claiming key 3 and `one.toml`
//! claiming 1. The cockpit runs under util-linux `script` (J51's instrument, `support/frame_record.rs`), which logs
//! **every byte it emits** and every byte it is sent, each with its time. A sampler of `get-text` cannot promise to have
//! seen the first frame after the press; the output log cannot miss it:
//!
//! 1. with no Spell status line in the footer, the first draw after the press that carries R12's words carries its
//!    full form whole — the first line's file names and the second and third lines' words together — and never the
//!    first line alone;
//! 2. once `1` has run (its status line sits in the footer), the first draw after the press that carries R12's words
//!    carries the compact form (`twice`) and never the full form's file names.
//!
//! Every later frame, sampled as fast as the mux answers, is pinned the same way. No defect was found:
//! this oracle passes before the slice and pins it.
//!
//! `#[ignore]`d like every journey.

#[path = "support/frame_record.rs"]
mod frame_record;
#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_keys.rs"]
mod spell_keys;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agentlemancer_e2e::{Harness, Placement, window_cols_lua};
use anyhow::{Context as _, Result, bail, ensure};
use spell_cast::{spell_file, wait_accepted_world, wait_footer};
use spell_keys::keyed;

const COLS: u16 = 40;

/// (config, R12's three full lines at 40 columns, its compact form, the finished line's noun).
type Look = (&'static str, [&'static str; 3], &'static str, &'static str);

const LOOKS: [Look; 2] = [
    (
        "[theme]\nmode = \"immersive\"\n",
        [
            "key 3 is claimed by a.toml, b.toml —",
            "neither is cast; keep key = 3 in one",
            "Spell file",
        ],
        "key 3 is claimed twice — neither is cast",
        "Spell 'One' finished",
    ),
    (
        "[theme]\nmode = \"plain\"\n",
        [
            "key 3 is claimed by a.toml, b.toml —",
            "neither is sent; keep key = 3 in one",
            "script file",
        ],
        "key 3 is claimed twice — neither is sent",
        "script 'One' finished",
    ),
];

/// Every frame for `window` after `send`, as fast as the mux answers.
fn sample(harness: &Harness, pane: u64, send: &str, window: Duration) -> Result<Vec<Vec<String>>> {
    if !send.is_empty() {
        harness.send(pane, send)?;
    }
    let began = Instant::now();
    let mut frames = Vec::new();
    while began.elapsed() < window {
        frames.push(
            harness
                .text(pane)?
                .lines()
                .map(|line| line.trim_end().to_owned())
                .collect(),
        );
    }
    Ok(frames)
}

fn script_program() -> Result<PathBuf> {
    std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .map(|dir| dir.join("script"))
        .find(|path| path.is_file())
        .context("util-linux `script` is not on PATH: the output log needs it")
}

/// The cockpit in a new tab, run under `script` writing its timing, output and input logs into `scratch`.
fn start_logged(harness: &Harness, scratch: &Path) -> Result<(u64, PathBuf, PathBuf)> {
    let (timing, out, input) = (
        scratch.join("timing"),
        scratch.join("out"),
        scratch.join("in"),
    );
    let command = format!("exec '{}'", harness.agentlemancer_bin().display());
    let mut argv = frame_record::script_argv(&timing, &out, &input, &command);
    argv[0] = script_program()?.display().to_string();
    // `script -c` runs `command` with `$SHELL`; the harness's cleared environment has none.
    let argv: Vec<String> = ["/usr/bin/env".to_owned(), "SHELL=/bin/sh".to_owned()]
        .into_iter()
        .chain(argv)
        .collect();
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let pane = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &argv)?;
    // The cockpit under `script` draws after `script` starts: wait for its first frame (the hint) before the
    // accepted world, which an empty screen would satisfy at once.
    harness.wait_for_text(pane, "the cockpit's first frame", |text| {
        text.contains("q quit") || text.contains("Still reading Sessions")
    })?;
    wait_accepted_world(harness, pane)?;
    Ok((pane, timing, out))
}

/// `bytes` as text with every escape sequence (CSI, OSC, a two-byte escape) dropped.
fn stripped(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut kept = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            kept.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    kept
}

/// The cockpit's draws as emitted: each one's time (the output record that completed it) and its bytes, escapes
/// dropped. A draw ends at the `hide cursor` every `ratatui` draw ends with (`frame_record::draws`).
fn emitted_draws(timing: &str, out: &[u8]) -> Result<Vec<(Duration, String)>> {
    let body_start = out
        .iter()
        .position(|byte| *byte == b'\n')
        .map(|at| at + 1)
        .context("the output log has no header line: not a `script` log")?;
    let mut ends = Vec::new();
    let mut end = 0;
    for (kind, at, size) in frame_record::records(timing)? {
        if kind == 'O' {
            end += size;
            ends.push((end, at));
        }
    }
    if body_start + end > out.len() {
        bail!("the timing log claims more output than the output log holds");
    }
    let body = &out[body_start..body_start + end];
    let mut draws = Vec::new();
    let mut from = 0;
    while let Some(found) = body[from..]
        .windows(frame_record::HIDE_CURSOR.len())
        .position(|window| window == frame_record::HIDE_CURSOR)
    {
        let last = from + found + frame_record::HIDE_CURSOR.len();
        let stamp = ends
            .iter()
            .find(|(end, _)| *end >= last)
            .map(|(_, at)| *at)
            .context("a draw past the last output record")?;
        draws.push((stamp, stripped(&body[from..last])));
        from = last;
    }
    Ok(draws)
}

/// The first draw emitted after the `n`-th input record (0-based) that carries R12's words (`claimed`).
fn first_refusal_draw(timing_path: &Path, out_path: &Path, n: usize) -> Result<String> {
    let timing = std::fs::read_to_string(timing_path)?;
    let out = std::fs::read(out_path)?;
    let press = frame_record::inputs(&timing)?
        .get(n)
        .copied()
        .context("the press was logged as an input record")?;
    emitted_draws(&timing, &out)?
        .into_iter()
        .find(|(at, text)| *at >= press && text.contains("claimed"))
        .map(|(_, text)| text)
        .context("a draw after the press carried R12's words")
}

fn inputs_so_far(timing_path: &Path) -> Result<usize> {
    Ok(frame_record::inputs(&std::fs::read_to_string(timing_path)?)?.len())
}

#[test]
#[ignore = "needs a real wezterm and util-linux `script`; run with --ignored"]
fn j75_r12_at_40_columns_is_always_a_whole_form() -> Result<()> {
    for (config, full, compact, finished) in LOOKS {
        let Some(harness) = Harness::start_with_mux_lua(&window_cols_lua(COLS))? else {
            return Ok(());
        };
        harness.write_config(config)?;
        let claim = keyed("Same", Some(3), None, "", "true");
        spell_file(&harness, "a.toml", &claim)?;
        spell_file(&harness, "b.toml", &claim)?;
        spell_file(
            &harness,
            "one.toml",
            &keyed("One", Some(1), None, "", "true"),
        )?;
        let scratch = tempfile::tempdir()?;
        let (pane, timing, out) = start_logged(&harness, scratch.path())?;

        // No status line: the full form, whole — read from the bytes of the first draw that carries it.
        let before = inputs_so_far(&timing)?;
        harness.send(pane, "3")?;
        harness.wait_for_text(pane, "R12's first line", |t| {
            t.contains("claimed by a.toml")
        })?;
        let first = first_refusal_draw(&timing, &out, before)?;
        // The terminal diff writes only the cells that changed from the previous screen, so a word whose cells were
        // already the same letters is not in the bytes: the tokens are the ones the previous screen cannot hold — the
        // first line's file names, the second line's `keep` and the third line's last word.
        let third = full[2].split_whitespace().last().unwrap_or(full[2]);
        ensure!(
            first.contains("b.toml") && first.contains("keep") && first.contains(third),
            "{config}: the first draw after the press shows the full form whole, not its first line alone: {first:?}"
        );
        let frames = sample(&harness, pane, "", Duration::from_millis(1_500))?;
        let mut seen = false;
        for lines in &frames {
            if let Some(at) = lines.iter().position(|line| line == full[0]) {
                seen = true;
                ensure!(
                    lines.get(at + 1).map(String::as_str) == Some(full[1])
                        && lines.get(at + 2).map(String::as_str) == Some(full[2]),
                    "{config}: the full form's first line alone:\n{}",
                    lines.join("\n")
                );
            }
        }
        ensure!(seen, "{config}: the refusal was drawn in its full form");

        // A status line: the compact form, and never the full form's first line.
        harness.send(pane, "\u{1b}")?;
        harness.send(pane, "1")?;
        wait_footer(&harness, pane, "One finished", finished)?;
        let before = inputs_so_far(&timing)?;
        harness.send(pane, "3")?;
        harness.wait_for_text(pane, "R12's compact form", |t| t.contains("claimed twice"))?;
        let first = first_refusal_draw(&timing, &out, before)?;
        ensure!(
            first.contains("twice") && !first.contains("a.toml"),
            "{config}: the first draw after the press beside a status line is the compact form: {first:?}"
        );
        let frames = sample(&harness, pane, "", Duration::from_millis(1_500))?;
        ensure!(
            frames
                .iter()
                .any(|lines| lines.iter().any(|line| line == compact)),
            "{config}: the compact form was drawn"
        );
        for lines in &frames {
            ensure!(
                !lines
                    .iter()
                    .any(|line| line.starts_with("key 3 is claimed by")),
                "{config}: the full form beside a status line:\n{}",
                lines.join("\n")
            );
        }
    }
    Ok(())
}

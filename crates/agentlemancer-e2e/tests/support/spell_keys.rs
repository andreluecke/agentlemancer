//! Shared helpers of the Arc 22 slice 3 journeys (J67–J70):
//! Spell files that claim keys and Glyphs, the approved words in both presentations, a witness per
//! Spell, the cockpit's raw screen lines and the column a name starts at, the help scrolled to its end, and the
//! worked (b) rig's `origin` and `~/bin/pr-branch` (J64's). Included with `#[path]` beside `spell_cast.rs`; not
//! every journey uses every helper.

#![expect(
    dead_code,
    reason = "included with `#[path]` by several tests, and none of them uses every helper"
)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use agentlemancer_e2e::{Harness, per_words};
use agentlemancer_ui::render::display_cells;
use anyhow::{Context as _, Result, bail, ensure};

use crate::spell_cast::{Project, real_git, text};

/// The slot's two cells, the digit's cell and the marker's two, plus the two separating spaces: a Spellbook row's
/// name starts at this column whatever the Glyph.
pub const NAME_COLUMN: u16 = 7;

/// A Spell file named `name` claiming `key` with `glyph` (each optional), one `run` Step running `command`; and
/// `inputs`, whole `[[inputs]]` tables, before it.
#[must_use]
pub fn keyed(
    name: &str,
    key: Option<u8>,
    glyph: Option<&str>,
    inputs: &str,
    command: &str,
) -> String {
    let mut body = format!("version = 1\nname = \"{name}\"\n");
    if let Some(key) = key {
        let _ = writeln!(body, "key = {key}");
    }
    if let Some(glyph) = glyph {
        let _ = writeln!(body, "glyph = \"{glyph}\"");
    }
    body += inputs;
    let _ = write!(
        body,
        "\n[[steps]]\nkind = \"run\"\ncommand = '''{command}'''\n"
    );
    body
}

/// A command that creates `path`.
#[must_use]
pub fn touch(path: &Path) -> String {
    format!("touch {}", sh(&text(path)))
}

/// A command that writes `value` (a shell expression, printed with `%s`) to `path` in one step: the bytes go to a
/// sibling name and are renamed into place, so a reader that waits for `path` to exist never sees it half written
/// (a bare `>` creates the file empty before the bytes land).
#[must_use]
pub fn record(value: &str, path: &Path) -> String {
    let target = sh(&text(path));
    let partial = sh(&format!("{}.partial", text(path)));
    format!("printf %s {value} > {partial} && mv {partial} {target}")
}

/// `text` as one single-quoted shell word.
#[must_use]
pub fn sh(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Waits until `path` exists.
///
/// # Errors
///
/// It never did.
pub fn wait_exists(harness: &Harness, path: &Path, what: &str) -> Result<()> {
    harness.wait_for(what, |_| Ok(path.exists().then_some(())))
}

/// Inserts `key = <key>` and `glyph = "<glyph>"` after the `name = ` line of the Spell file at `path` unless it
/// already claims a key (the reference's examples carry one once slice 3 is built).
///
/// # Errors
///
/// Any filesystem failure, or no `name = ` line.
pub fn ensure_key(path: &Path, key: u8, glyph: &str) -> Result<()> {
    let body =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    if body.lines().any(|line| line.starts_with("key = ")) {
        ensure!(
            body.lines().any(|line| line == format!("key = {key}")),
            "{} claims another key: {body}",
            path.display()
        );
        return Ok(());
    }
    let mut out = String::new();
    let mut done = false;
    for line in body.lines() {
        out.push_str(line);
        out.push('\n');
        if !done && line.starts_with("name = ") {
            let _ = write!(out, "key = {key}\nglyph = \"{glyph}\"\n");
            done = true;
        }
    }
    ensure!(done, "no name line in {}", path.display());
    std::fs::write(path, out).with_context(|| format!("writing {}", path.display()))
}

/// The pane's screen, one string per row, trailing blanks dropped.
///
/// # Errors
///
/// A failed `get-text`.
pub fn lines(harness: &Harness, pane: u64) -> Result<Vec<String>> {
    Ok(harness
        .text(pane)?
        .lines()
        .map(|line| line.trim_end().to_owned())
        .collect())
}

/// The first row holding `needle`.
#[must_use]
pub fn row<'a>(lines: &'a [String], needle: &str) -> Option<&'a str> {
    lines
        .iter()
        .map(String::as_str)
        .find(|line| line.contains(needle))
}

/// The display column `name` starts at in `line` (cells, wide-aware).
///
/// # Errors
///
/// `name` is not in `line`.
pub fn column_of(line: &str, name: &str) -> Result<u16> {
    let Some(at) = line.find(name) else {
        bail!("{name:?} is not in {line:?}");
    };
    Ok(display_cells(&line[..at]))
}

/// The help's position on its keys row (`… j/k scroll  <first>–<last> of <total>`, `render::page_keys`), when it
/// scrolls.
#[must_use]
pub fn help_position(screen: &str) -> Option<(usize, usize, usize)> {
    screen.lines().find_map(|line| {
        let (_, tail) = line.split_once("j/k scroll  ")?;
        let (range, total) = tail.trim_end().split_once(" of ")?;
        let (first, last) = range.split_once('–')?;
        Some((first.parse().ok()?, last.parse().ok()?, total.parse().ok()?))
    })
}

/// Presses `end` in the open help and waits until its last entry is on screen (the position reads `…–N of N`, or
/// the map has no position: it fits); answers that screen.
///
/// # Errors
///
/// The last entry never came into view.
pub fn help_to_end(harness: &Harness, pane: u64) -> Result<String> {
    harness.send(pane, "\x1b[F")?;
    harness.wait_for_text(pane, "the help's last entry", |screen| {
        screen.contains("esc close")
            && help_position(screen).is_none_or(|(_, last, total)| last == total)
    })
}

/// N4.
#[must_use]
pub fn zero_words() -> &'static str {
    per_words(
        "0 casts nothing — a Spell's key is 1-9",
        "0 sends nothing — a script's key is 1-9",
    )
}

/// N5's words for `mods`+`digit`.
#[must_use]
pub fn modified_words(mods: &str, digit: u8) -> String {
    per_words(
        &format!(
            "{mods}+{digit} casts nothing — press {digit} alone to cast the Spell with key {digit}"
        ),
        &format!(
            "{mods}+{digit} sends nothing — press {digit} alone to send the script with key {digit}"
        ),
    )
    .to_owned()
}

/// N6's opening words for `digit`.
#[must_use]
pub fn unbound_words(digit: u8) -> String {
    per_words(
        &format!("no Spell has key {digit}"),
        &format!("no script has key {digit}"),
    )
    .to_owned()
}

/// R12's full words for `digit` claimed by `files`.
#[must_use]
pub fn claimed_words(digit: u8, files: &[&str]) -> String {
    let files = files.join(", ");
    per_words(
        &format!("key {digit} is claimed by {files} — neither is cast; keep key = {digit} in one Spell file"),
        &format!("key {digit} is claimed by {files} — neither is sent; keep key = {digit} in one script file"),
    )
    .to_owned()
}

/// R12's compact words.
#[must_use]
pub fn claimed_compact(digit: u8) -> String {
    per_words(
        &format!("key {digit} is claimed twice — neither is cast"),
        &format!("key {digit} is claimed twice — neither is sent"),
    )
    .to_owned()
}

/// R1's opening words naming `name`.
#[must_use]
pub fn running_words(name: &str) -> String {
    per_words(
        &format!("Spell '{name}' is already running"),
        &format!("script '{name}' is already running"),
    )
    .to_owned()
}

/// The noun before a Spell's quoted name in the footer.
#[must_use]
pub fn spell_noun() -> &'static str {
    per_words("Spell", "script")
}

/// S1's R2 flash opening for the file `file`.
#[must_use]
pub fn cannot_cast_file(file: &str) -> String {
    per_words(
        &format!("Spell '{file}' cannot be cast:"),
        &format!("script '{file}' can't be sent:"),
    )
    .to_owned()
}

/// `repo` gets an `origin` holding `feature-x` that `repo` itself lacks (J64's rig).
///
/// # Errors
///
/// A git failure.
pub fn origin_with_feature(project: &Project) -> Result<PathBuf> {
    let origin = project.sandbox.root().join("origin.git");
    project
        .sandbox
        .git(&project.repo, &["checkout", "--quiet", "-b", "feature-x"])?;
    project
        .sandbox
        .commit_file(&project.repo, "feature.txt", "feature\n", "feature")?;
    project
        .sandbox
        .git(&project.repo, &["checkout", "--quiet", "main"])?;
    project.sandbox.git(
        project.sandbox.root(),
        &[
            "clone",
            "--quiet",
            "--bare",
            &text(&project.repo),
            &text(&origin),
        ],
    )?;
    project
        .sandbox
        .git(&project.repo, &["branch", "--quiet", "-D", "feature-x"])?;
    project
        .sandbox
        .git(&project.repo, &["remote", "add", "origin", &text(&origin)])?;
    Ok(origin)
}

/// The user's own lookup `~/bin/pr-branch` (J64's): PR 42 is `feature-x`, fetched by the real git.
///
/// # Errors
///
/// Any filesystem failure.
pub fn pr_branch(home: &Path, repo: &Path) -> Result<()> {
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).context("~/bin")?;
    let path = bin.join("pr-branch");
    agentlemancer_testkit::write_executable(
        &path,
        &format!(
            "#!/bin/sh\nset -e\ncd {repo}\ncase \"$1\" in\n\
             42) {git} fetch --quiet origin feature-x; printf 'branch=%s\\n' feature-x >> \"$AGENTLEMANCER_OUTPUT\";;\n\
             esac\n",
            repo = sh(&text(repo)),
            git = sh(&text(&real_git()?)),
        ),
    )
    .context("writing ~/bin/pr-branch")
}

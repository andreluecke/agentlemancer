//! Shared helpers of the Arc 22 slice 2 journeys (J61–J65):
//! the mux's panes with their geometry and focus, recording stand-in Harnesses whose
//! argv is kept byte for byte, `make` and `hx` stand-ins that record where they ran (and a `make` held on a
//! FIFO), a recording `wezterm` that can refuse one title or every listing on request, and the reference's
//! worked examples extracted from the built `gentle spell new`. Included with `#[path]` next to
//! `support/spell_cast.rs`; not every journey uses every helper. Nothing here sleeps on time alone.

#![expect(
    dead_code,
    reason = "included with `#[path]` by several tests, and none of them uses every helper"
)]

use std::path::{Path, PathBuf};

use agentlemancer_e2e::Harness;
use anyhow::{Context as _, Result, ensure};
use serde_json::Value;

use crate::spell_cast::{flat, script, text};

/// What each recording stand-in Harness prints once it runs, its token appended.
pub const UP: &str = "S2-UP-";

/// One pane as `wezterm cli list --format json` reports it, with its geometry and focus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Geo {
    pub pane: u64,
    pub tab: u64,
    pub window: u64,
    pub cols: u64,
    pub rows: u64,
    pub left: u64,
    pub top: u64,
    /// Active in its own tab (the one focus fact the listing has).
    pub active: bool,
    pub cwd: PathBuf,
    pub tab_title: String,
    pub workspace: String,
}

/// Every pane of the private mux, read by the harness's own `wezterm` (never a recording shim).
///
/// # Errors
///
/// A listing that failed or did not parse.
pub fn geometry(harness: &Harness) -> Result<Vec<Geo>> {
    let stdout = harness.cli(&["list", "--format", "json"])?;
    let value: Value = serde_json::from_str(&stdout)
        .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
    let panes = value.as_array().context("the pane list is an array")?;
    panes
        .iter()
        .map(|pane| {
            let number = |key: &str| {
                pane.get(key)
                    .and_then(Value::as_u64)
                    .with_context(|| format!("a pane's {key}"))
            };
            let size = |key: &str| {
                pane.get("size")
                    .and_then(|size| size.get(key))
                    .and_then(Value::as_u64)
                    .with_context(|| format!("a pane's size.{key}"))
            };
            let string = |key: &str| {
                pane.get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            Ok(Geo {
                pane: number("pane_id")?,
                tab: number("tab_id")?,
                window: number("window_id")?,
                cols: size("cols")?,
                rows: size("rows")?,
                left: number("left_col")?,
                top: number("top_row")?,
                active: pane
                    .get("is_active")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                cwd: PathBuf::from(agentlemancer_e2e::playground::strip_file_url(&string(
                    "cwd",
                ))),
                tab_title: string("tab_title"),
                workspace: string("workspace"),
            })
        })
        .collect()
}

/// Waits until exactly one pane reports `folder` as its cwd, and returns it.
///
/// # Errors
///
/// None, or more than one, within the deadline.
pub fn pane_in(harness: &Harness, folder: &Path) -> Result<Geo> {
    harness.wait_for(&format!("one pane in {}", folder.display()), |h| {
        let found: Vec<Geo> = geometry(h)?
            .into_iter()
            .filter(|pane| pane.cwd == folder)
            .collect();
        Ok((found.len() == 1).then(|| found[0].clone()))
    })
}

/// Waits until no pane reports `folder` as its cwd.
///
/// # Errors
///
/// One was still there at the deadline.
pub fn none_in(harness: &Harness, folder: &Path) -> Result<()> {
    harness.wait_for(&format!("no pane in {}", folder.display()), |h| {
        Ok((!geometry(h)?.iter().any(|pane| pane.cwd == folder)).then_some(()))
    })
}

/// The pane `pane` as listed now.
///
/// # Errors
///
/// A failed listing, or no such pane.
pub fn geo(harness: &Harness, pane: u64) -> Result<Geo> {
    geometry(harness)?
        .into_iter()
        .find(|found| found.pane == pane)
        .with_context(|| format!("pane {pane} is listed"))
}

/// `share` per cent of `total` cells, as `WezTerm` rounds it (±1).
pub fn about(cells: u64, total: u64, share: u64) -> bool {
    let wanted = total * share / 100;
    cells + 1 >= wanted && cells <= wanted + 1
}

/// Types `line` and Enter into `pane` (the test's own keystrokes, through the real `wezterm`) and waits
/// for `answer` on its screen — what proves an interactive shell is there.
///
/// # Errors
///
/// The answer never appeared.
pub fn shell_answers(harness: &Harness, pane: u64, line: &str, answer: &str) -> Result<()> {
    harness.send(pane, &format!("{line}\r"))?;
    harness.wait_for_text(pane, &format!("pane {pane} to answer {answer}"), |screen| {
        flat(screen).contains(answer)
    })?;
    Ok(())
}

/// A startup file in the private home, so every `/bin/zsh -l -i` starts at once.
///
/// # Errors
///
/// Any filesystem failure.
pub fn quiet_zsh(harness: &Harness) -> Result<PathBuf> {
    let home = harness
        .claude_home()
        .parent()
        .context("Claude Code's home sits in HOME")?
        .to_path_buf();
    std::fs::write(home.join(".zshrc"), "# S2: zsh asks nothing\n")
        .with_context(|| format!("writing {}", home.join(".zshrc").display()))?;
    Ok(home)
}

/// One recording stand-in per Harness in `dir`, configured as `[programs]`: each invocation writes its
/// whole argv (`$0` first, each word followed by a NUL) to `argv-<kind>-<pid>`, prints `S2-UP-<kind>` and
/// stays (`exec cat`). `extra` is appended to the config verbatim.
///
/// # Errors
///
/// Any filesystem failure.
pub fn recorders(harness: &Harness, dir: &Path, extra: &str) -> Result<()> {
    quiet_zsh(harness)?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let mut programs = String::from("[programs]\n");
    for kind in ["claude", "opencode", "omp"] {
        let stand_in = dir.join(format!("s2-{kind}"));
        recorder_at(&stand_in, dir, kind)?;
        programs += &[kind, " = \"", &text(&stand_in), "\"\n"].concat();
    }
    harness.write_config(&format!("{programs}{extra}"))
}

/// A recording stand-in for `kind` at `path` (any folder), writing its argv files into `dir`.
///
/// # Errors
///
/// Any filesystem failure.
pub fn recorder_at(path: &Path, dir: &Path, kind: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    script(
        path,
        &format!(
            "f={dir}/argv-{kind}-$$\n\
             for word in \"$0\" \"$@\"; do printf '%s\\0' \"$word\"; done > \"$f.part\"\n\
             mv \"$f.part\" \"$f\"\n\
             printf '%s\\n' '{UP}{kind}'\n\
             exec cat",
            dir = sh_word(&text(dir)),
        ),
    )
}

/// Every recorded argv of `kind` in `dir`, each a list of raw words.
///
/// # Errors
///
/// An unreadable folder or file.
pub fn recorded(dir: &Path, kind: &str) -> Result<Vec<Vec<Vec<u8>>>> {
    let prefix = format!("argv-{kind}-");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&prefix)
            || Path::new(&name)
                .extension()
                .is_some_and(|ext| ext == "part")
        {
            continue;
        }
        let bytes = std::fs::read(entry.path())?;
        let words: Vec<Vec<u8>> = bytes.split(|byte| *byte == 0).map(<[u8]>::to_vec).collect();
        // The trailing NUL leaves one empty word at the end.
        let words = match words.split_last() {
            Some((last, rest)) if last.is_empty() => rest.to_vec(),
            _ => words,
        };
        found.push(words);
    }
    Ok(found)
}

/// Waits until `count` invocations of `kind` are recorded in `dir`.
///
/// # Errors
///
/// Fewer at the deadline.
pub fn wait_recorded(
    harness: &Harness,
    dir: &Path,
    kind: &str,
    count: usize,
) -> Result<Vec<Vec<Vec<u8>>>> {
    harness.wait_for(&format!("{count} recorded {kind} invocations"), |_| {
        let found = recorded(dir, kind)?;
        Ok((found.len() >= count).then_some(found))
    })
}

/// `text` as one single-quoted `/bin/sh` word.
#[must_use]
pub fn sh_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// A `make` stand-in in `shims`: records its cwd and arguments in `<w>/make-called`, touches
/// `<w>/make-held`, waits for one line on the FIFO `<w>/make-gate`, prints `built` and exits 0.
///
/// # Errors
///
/// Any filesystem failure.
pub fn held_make(shims: &Path, w: &Path) -> Result<()> {
    crate::spell_cast::fifo(&w.join("make-gate"))?;
    script(
        &shims.join("make"),
        &format!(
            "printf '%s\\n' \"$PWD\" \"$@\" > {called}\ntouch {held}\nread line < {gate}\necho built",
            called = sh_word(&text(&w.join("make-called"))),
            held = sh_word(&text(&w.join("make-held"))),
            gate = sh_word(&text(&w.join("make-gate"))),
        ),
    )
}

/// An `hx` stand-in in `shims`: records its cwd and arguments in `<w>/hx-called`, prints `HX-UP` and
/// stays.
///
/// # Errors
///
/// Any filesystem failure.
pub fn recording_hx(shims: &Path, w: &Path) -> Result<()> {
    script(
        &shims.join("hx"),
        &format!(
            "printf '%s\\n' \"$PWD\" \"$@\" > {called}\nprintf '%s\\n' HX-UP\nexec cat",
            called = sh_word(&text(&w.join("hx-called"))),
        ),
    )
}

/// A `wezterm` shim in `shims` that appends every argv (words joined by a TAB) to `<log>`, refuses a
/// `set-tab-title` naming `refused_title` (when given), refuses every `list` while `<fail_list>` exists,
/// refuses every `activate-pane` while `<log>.fail-activate-pane` exists (the test creates and removes that file;
/// there is no `activate-tab` fault since the Final focus makes one `activate-pane` and nothing else),
/// and otherwise runs the real `wezterm`.
///
/// # Errors
///
/// Any filesystem failure, or no known `WezTerm`.
pub fn recording_wezterm(
    shims: &Path,
    log: &Path,
    refused_title: Option<&str>,
    fail_list: &Path,
) -> Result<()> {
    let real = Harness::wezterm_dir()
        .context("the wezterm directory is known once a harness started")?
        .join("wezterm");
    let refuse = refused_title.map_or_else(String::new, |title| {
        format!(
            "for word in \"$@\"; do if [ \"$word\" = {t} ]; then echo 'S2 shim: set-tab-title refused' >&2; exit 1; fi; done\n",
            t = sh_word(title)
        )
    });
    std::fs::create_dir_all(shims).with_context(|| format!("creating {}", shims.display()))?;
    let path = shims.join("wezterm");
    agentlemancer_testkit::write_executable(
        &path,
        &format!(
            "#!/bin/sh\n(IFS='\t'; printf '%s\\n' \"$*\") >> {log}\n\
             case \" $* \" in *' list '*) if [ -e {fail} ]; then echo 'S2 shim: list refused' >&2; exit 1; fi;; esac\n\
             case \" $* \" in *' set-tab-title '*) {refuse};; esac\n\
             case \" $* \" in *' activate-pane '*) if [ -e {pane_fault} ]; then echo 'S2 shim: activate-pane refused' >&2; exit 1; fi;; esac\n\
             exec {real} \"$@\"\n",
            log = sh_word(&text(log)),
            fail = sh_word(&text(fail_list)),
            pane_fault = sh_word(&format!("{}.fail-activate-pane", text(log))),
            refuse = if refuse.is_empty() { ":".to_owned() } else { refuse },
            real = sh_word(&text(&real)),
        ),
    )
    .with_context(|| format!("writing {}", path.display()))
}

/// A `wezterm` shim in `shims` that appends every argv (words joined by a TAB) to `<log>`, refuses every
/// `list` while `<fail_list>` exists, and for a `spawn` or `split-pane` whose argv holds `marker` runs the
/// real `wezterm` (the pane **is** made), throws its answer away, says so on stderr and exits 1 — the
/// answer of a spawn that was lost after its arrival. With `blind_after` it also creates `<fail_list>`
/// first, so the read-back that tells the arrival from a failure is itself refused. Everything else runs
/// the real `wezterm`.
///
/// # Errors
///
/// Any filesystem failure, or no known `WezTerm`.
pub fn lossy_spawn_wezterm(
    shims: &Path,
    log: &Path,
    marker: &str,
    fail_list: &Path,
    blind_after: bool,
) -> Result<()> {
    let real = Harness::wezterm_dir()
        .context("the wezterm directory is known once a harness started")?
        .join("wezterm");
    std::fs::create_dir_all(shims).with_context(|| format!("creating {}", shims.display()))?;
    let path = shims.join("wezterm");
    let blind = if blind_after {
        format!("touch {}; ", sh_word(&text(fail_list)))
    } else {
        String::new()
    };
    agentlemancer_testkit::write_executable(
        &path,
        &format!(
            "#!/bin/sh\n(IFS='\t'; printf '%s\\n' \"$*\") >> {log}\n\
             case \" $* \" in *' list '*) if [ -e {fail} ]; then echo 'S2 shim: list refused' >&2; exit 1; fi;; esac\n\
             case \" $* \" in *' spawn '*|*' split-pane '*) case \"$*\" in *{marker}*) \
             {real} \"$@\" >/dev/null; {blind}echo 'S2 shim: the answer was lost after the pane was made' >&2; exit 1;; esac;; esac\n\
             exec {real} \"$@\"\n",
            log = sh_word(&text(log)),
            fail = sh_word(&text(fail_list)),
            marker = sh_word(marker),
            real = sh_word(&text(&real)),
        ),
    )
    .with_context(|| format!("writing {}", path.display()))
}

/// Every `wezterm cli` subcommand the recording shim saw, in order.
///
/// # Errors
///
/// An unreadable log.
pub fn wezterm_subcommands(log: &Path) -> Result<Vec<String>> {
    let lines = match std::fs::read_to_string(log) {
        Ok(lines) => lines,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).with_context(|| format!("reading {}", log.display())),
    };
    Ok(lines
        .lines()
        .filter_map(|line| {
            let mut words = line.split('\t').skip_while(|word| *word != "cli").skip(1);
            words.find(|word| !word.starts_with('-')).map(str::to_owned)
        })
        .collect())
}

/// The worked example under `heading` of the reference the built binary writes, as a
/// Spell file `file` in the spells folder.
///
/// # Errors
///
/// `gentle spell new` failed, or the reference has no such example.
pub fn reference_example(harness: &Harness, heading: &str, file: &str) -> Result<String> {
    let name = format!("s2-reference-{}", file.trim_end_matches(".toml"));
    let path = harness.run_agentlemancer(&["spell", "new", &name])?;
    let reference = std::fs::read_to_string(path.trim())
        .with_context(|| format!("reading the reference {}", path.trim()))?;
    std::fs::remove_file(path.trim()).with_context(|| format!("removing {}", path.trim()))?;
    let mut example = String::new();
    let mut lines = reference
        .lines()
        .skip_while(|line| !line.starts_with(heading))
        .skip(1)
        .skip_while(|line| *line != "# version = 1");
    for line in lines.by_ref() {
        if line.starts_with("# ──") {
            break;
        }
        example.push_str(
            line.strip_prefix("# ")
                .or_else(|| line.strip_prefix('#'))
                .unwrap_or(line),
        );
        example.push('\n');
    }
    ensure!(
        example.starts_with("version = 1"),
        "the reference has an example under {heading:?}:\n{reference}"
    );
    crate::spell_cast::spell_file(harness, file, &example)?;
    Ok(example)
}

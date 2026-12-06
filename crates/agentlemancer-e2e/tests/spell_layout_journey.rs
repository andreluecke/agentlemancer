//! **J62 — layout: tabs, windows and splits beside an earlier Step's pane** (Arc 22 slice 2, S2-A2;
//! ADR-0057's slice 2 amendment).
//!
//! A real agentlemancer in a private mux 92 columns wide, casting Spell files from `S`:
//! 1. four splits, one per direction, each with or without a percent, each beside its own anchor tab — the
//!    newcomer sits right of, below, left of or above its anchor in the anchor's tab with the percent's
//!    share of the anchor's cells (±1, half without one), in its own `cwd`;
//! 2. a new tab in a worktree folder titled `ψ <short>`, a new window and a new tab titled from an Input and
//!    with the Spell's name, an agent's tab titled by `title`; the field's context line from the plain folder
//!    `proj` reads `Crypt: proj`;
//! 3. a split whose anchor pane was killed before it is refused before any effect, starts nothing and moves no
//!    other pane;
//! 4. a title `WezTerm` refuses fails the Step naming the pane that did arrive, which is left behind;
//! 5. the baseline: a spawn whose answer was lost after the pane arrived is told from the panes
//!    already there (named, left behind), the same with the read-back refused is said unknown, and an
//!    unreadable listing refuses a tab or window Step before any `spawn` is asked.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_layout.rs"]
mod spell_layout;

use std::path::Path;

use agentlemancer_e2e::{Placement, per_words};
use anyhow::{Context as _, Result, ensure};
use spell_cast::{
    Project, answer_text, begin, close_spellbook, context_word, fifo, flat, release, spell_file,
    start, start_sidebar, start_with_shims, text, transcript_with, wait_footer, witness,
};
use spell_layout::{
    Geo, about, geo, geometry, lossy_spawn_wezterm, none_in, pane_in, quiet_zsh, recorders,
    recording_wezterm, wezterm_subcommands,
};

/// M at the list's cap.
const COLS: u16 = 92;

/// A folder per Step, so each pane is found by its cwd.
fn folders(root: &Path, names: &[&str]) -> Result<()> {
    for name in names {
        std::fs::create_dir_all(root.join(name)).with_context(|| format!("creating {name}"))?;
    }
    Ok(())
}

fn finished(name: &str) -> String {
    per_words(
        &format!("Spell '{name}' finished"),
        &format!("script '{name}' finished"),
    )
    .to_owned()
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(clippy::too_many_lines, reason = "four directions, each measured")]
fn j62_each_direction_and_percent_places_the_newcomer_beside_its_anchor() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path();
    folders(w, &["t1", "r", "t2", "d", "t3", "l", "t4", "u"])?;
    let pane = |id: &str, folder: &str, layout: &str| {
        format!(
            "[[steps]]\nkind = \"pane\"\nid = \"{id}\"\ncommand = \"true\"\ncwd = \"{}\"\n{layout}\n",
            text(&w.join(folder))
        )
    };
    let body = [
        "version = 1\nname = \"Layout\"\n\n".to_owned(),
        pane("t1", "t1", "at = \"tab\""),
        pane(
            "r",
            "r",
            "at = \"split\"\nanchor = \"t1\"\ndirection = \"right\"\npercent = 30",
        ),
        pane("t2", "t2", "at = \"tab\""),
        pane(
            "d",
            "d",
            "at = \"split\"\nanchor = \"t2\"\ndirection = \"down\"\npercent = 25",
        ),
        pane("t3", "t3", "at = \"tab\""),
        pane(
            "l",
            "l",
            "at = \"split\"\nanchor = \"t3\"\ndirection = \"left\"",
        ),
        pane("t4", "t4", "at = \"tab\""),
        pane(
            "u",
            "u",
            "at = \"split\"\nanchor = \"t4\"\ndirection = \"up\"\npercent = 40",
        ),
    ]
    .concat();
    spell_file(&harness, "layout.toml", &body)?;
    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "layout.toml")?;
    wait_footer(&harness, sidebar, "the layout cast", &finished("Layout"))?;

    let measured = |anchor: &str, newcomer: &str| -> Result<(Geo, Geo)> {
        let a = pane_in(&harness, &w.join(anchor))?;
        let n = pane_in(&harness, &w.join(newcomer))?;
        ensure!(
            a.tab == n.tab,
            "{newcomer} opens in its anchor's tab: {a:?} {n:?}"
        );
        Ok((a, n))
    };
    // Right, 30%: the newcomer to the right of the anchor, same top, ~30% of the two plus the divider.
    let (a, n) = measured("t1", "r")?;
    ensure!(
        n.left == a.left + a.cols + 1 && n.top == a.top && n.rows == a.rows,
        "right of its anchor: {a:?} {n:?}"
    );
    ensure!(
        about(n.cols, a.cols + n.cols + 1, 30),
        "30% wide: {a:?} {n:?}"
    );
    // Down, 25%.
    let (a, n) = measured("t2", "d")?;
    ensure!(
        n.top == a.top + a.rows + 1 && n.left == a.left && n.cols == a.cols,
        "below its anchor: {a:?} {n:?}"
    );
    ensure!(
        about(n.rows, a.rows + n.rows + 1, 25),
        "25% high: {a:?} {n:?}"
    );
    // Left, no percent: half.
    let (a, n) = measured("t3", "l")?;
    ensure!(
        n.left + n.cols + 1 == a.left && n.top == a.top,
        "left of its anchor: {a:?} {n:?}"
    );
    ensure!(
        about(n.cols, a.cols + n.cols + 1, 50),
        "half wide: {a:?} {n:?}"
    );
    // Up, 40%.
    let (a, n) = measured("t4", "u")?;
    ensure!(
        n.top + n.rows + 1 == a.top && n.left == a.left,
        "above its anchor: {a:?} {n:?}"
    );
    ensure!(
        about(n.rows, a.rows + n.rows + 1, 40),
        "40% high: {a:?} {n:?}"
    );
    // Every anchor tab is a new tab, titled with the Spell's name (no worktree there).
    for anchor in ["t1", "t2", "t3", "t4"] {
        let found = pane_in(&harness, &w.join(anchor))?;
        ensure!(
            found.tab_title == "Layout",
            "a new tab outside a worktree takes the Spell's name: {found:?}"
        );
    }
    transcript_with(
        &harness,
        sidebar,
        &[
            "right of pane",
            "(30%)",
            "below pane",
            "left of pane",
            "above pane",
            "(40%)",
        ],
    )?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j62_tabs_and_windows_take_their_cwd_and_title() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    recorders(&harness, &w.join("argv"), "")?;
    folders(w, &["plain-tab", "window", "agent"])?;
    let project = Project::new(&harness, "j62-titles")?;
    let beta = project.add("beta")?;
    spell_file(
        &harness,
        "titles.toml",
        &format!(
            "version = 1\nname = \"Titles\"\n\n[[inputs]]\nid = \"label\"\nlabel = \"Window title\"\n\n\
             [[steps]]\nkind = \"pane\"\ncommand = \"true\"\ncwd = \"{beta}\"\nat = \"tab\"\n\n\
             [[steps]]\nkind = \"pane\"\ncommand = \"true\"\ncwd = \"{window}\"\nat = \"window\"\ntitle = \"{{input.label}}\"\n\n\
             [[steps]]\nkind = \"pane\"\ncommand = \"true\"\ncwd = \"{plain}\"\nat = \"tab\"\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"claude\"\ncwd = \"{agent}\"\nat = \"tab\"\ntitle = \"Agent of {{input.label}}\"\n",
            beta = text(&beta),
            window = text(&w.join("window")),
            plain = text(&w.join("plain-tab")),
            agent = text(&w.join("agent")),
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;
    // A Card in the harness's own plain folder makes `proj` a project the cast can start from.
    harness.start_fixture(Placement::NewTab, "j62-plain")?;
    let before: Vec<u64> = geometry(&harness)?
        .iter()
        .map(|found| found.window)
        .collect();
    harness.select_first_crypt_header(sidebar)?;
    begin(&harness, sidebar, "titles.toml")?;
    let field = answer_text(&harness, sidebar, ("Window title", 1, 1), "Logs and more")?;
    // From the plain folder `proj` the context line names the project and no worktree label.
    let context = flat(&field);
    ensure!(
        context.contains(&format!("{}proj", context_word()))
            && !context.contains(&format!("{}proj ·", context_word())),
        "the plain folder's context line: {context}"
    );
    wait_footer(&harness, sidebar, "the titles cast", &finished("Titles"))?;

    let in_beta = pane_in(&harness, &beta)?;
    ensure!(
        in_beta.tab_title == "ψ beta",
        "a worktree's tab: {in_beta:?}"
    );
    let window = pane_in(&harness, &w.join("window"))?;
    ensure!(
        !before.contains(&window.window) && window.tab_title == "Logs and more",
        "a new window, titled from the Input: {window:?}"
    );
    let plain = pane_in(&harness, &w.join("plain-tab"))?;
    ensure!(plain.tab_title == "Titles", "the Spell's name: {plain:?}");
    let agent = pane_in(&harness, &w.join("agent"))?;
    ensure!(
        agent.tab_title == "Agent of Logs and more",
        "an agent's tab titled by `title`: {agent:?}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j62_a_vanished_anchor_refuses_and_displaces_no_pane() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path();
    folders(w, &["a", "b"])?;
    let gate = w.join("gate");
    fifo(&gate)?;
    spell_file(
        &harness,
        "vanished.toml",
        &format!(
            "version = 1\nname = \"Vanished\"\n\n\
             [[steps]]\nkind = \"pane\"\nid = \"a\"\ncommand = \"true\"\ncwd = \"{a}\"\nat = \"tab\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch '{held}'; read line < '{gate}'\"\n\n\
             [[steps]]\nkind = \"pane\"\ncommand = \"true\"\ncwd = \"{b}\"\nat = \"split\"\nanchor = \"a\"\ndirection = \"right\"\n",
            a = text(&w.join("a")),
            b = text(&w.join("b")),
            held = text(&w.join("held")),
            gate = text(&gate),
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "vanished.toml")?;
    harness.wait_for("the run to be held", |_| {
        Ok(w.join("held").exists().then_some(()))
    })?;
    let anchor = pane_in(&harness, &w.join("a"))?;
    harness.cli(&["kill-pane", "--pane-id", &anchor.pane.to_string()])?;
    none_in(&harness, &w.join("a"))?;
    let mut untouched = geometry(&harness)?;
    untouched.sort_by_key(|found| found.pane);
    release(&gate)?;
    let refusal = format!(
        "pane {} of step a is no longer among WezTerm's panes — nothing was started",
        anchor.pane
    );
    transcript_with(&harness, sidebar, &[&refusal, "failed before it started"])?;
    ensure!(
        !geometry(&harness)?
            .iter()
            .any(|found| found.cwd == w.join("b")),
        "no pane was started for the refused split"
    );
    let mut after = geometry(&harness)?;
    after.sort_by_key(|found| found.pane);
    let placed = |panes: &[Geo]| -> Vec<(u64, u64, u64, u64, u64)> {
        panes
            .iter()
            .map(|found| (found.pane, found.tab, found.left, found.top, found.cols))
            .collect()
    };
    ensure!(
        placed(&after) == placed(&untouched),
        "no innocent pane moved or appeared: before {untouched:?}, after {after:?}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j62_a_refused_title_reports_the_actual_arrival() -> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path();
    folders(w, &["titled"])?;
    recording_wezterm(
        shims.path(),
        &w.join("wezterm.log"),
        Some("J62 refused"),
        &w.join("never"),
    )?;
    spell_file(
        &harness,
        "refused.toml",
        &format!(
            "version = 1\nname = \"Refused\"\n\n\
             [[steps]]\nkind = \"pane\"\ncommand = \"true\"\ncwd = \"{}\"\nat = \"tab\"\ntitle = \"J62 refused\"\n",
            text(&w.join("titled"))
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "refused.toml")?;
    let arrived = pane_in(&harness, &w.join("titled"))?;
    ensure!(
        arrived.tab_title != "J62 refused",
        "control: the shim refused the title: {arrived:?}"
    );
    transcript_with(
        &harness,
        sidebar,
        &[
            &format!("opened pane {}", arrived.pane),
            "did not title it \"J62 refused\"",
            &format!("left behind: pane {} (its command in", arrived.pane),
        ],
    )?;
    let still = geo(&harness, arrived.pane)?;
    ensure!(
        still.cwd == w.join("titled"),
        "the arrival is still there: {still:?}"
    );
    Ok(())
}

/// A `pane` Step in a new tab at `<root>/<folder>` running `true`.
fn tab_pane_step(root: &Path, folder: &str) -> String {
    format!(
        "[[steps]]\nkind = \"pane\"\nid = \"{folder}\"\ncommand = \"true\"\ncwd = \"{}\"\nat = \"tab\"\n\n",
        text(&root.join(folder))
    )
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j62_a_spawn_answer_lost_after_the_arrival_is_attributed_from_the_baseline() -> Result<()> {
    // The baseline: every layout spawn (tab, window and split) lists the panes first; a
    // spawn that errs is told from a fresh listing against that baseline, readable or not.
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path();
    folders(w, &["lost_seen", "after"])?;
    let fail_list = w.join("fail-list");
    lossy_spawn_wezterm(
        shims.path(),
        &w.join("wezterm.log"),
        "lost_seen",
        &fail_list,
        false,
    )?;
    spell_file(
        &harness,
        "lost_seen.toml",
        &format!(
            "version = 1\nname = \"Lost seen\"\n\n{}{}",
            tab_pane_step(w, "lost_seen"),
            tab_pane_step(w, "after"),
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "lost_seen.toml")?;
    let arrived = pane_in(&harness, &w.join("lost_seen"))?;
    transcript_with(
        &harness,
        sidebar,
        &[
            "WezTerm did not start the pane",
            &format!("appeared in {} since", text(&w.join("lost_seen"))),
            &format!("left behind: pane {} (its command in", arrived.pane),
            "skipped: 2 pane after",
        ],
    )?;
    none_in(&harness, &w.join("after"))?;
    ensure!(
        geo(&harness, arrived.pane)?.cwd == w.join("lost_seen"),
        "the arrival is still there"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j62_a_lost_answer_with_an_unreadable_readback_is_said_unknown() -> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path();
    folders(w, &["lost_blind"])?;
    let fail_list = w.join("fail-list");
    lossy_spawn_wezterm(
        shims.path(),
        &w.join("wezterm.log"),
        "lost_blind",
        &fail_list,
        true,
    )?;
    spell_file(
        &harness,
        "lost_blind.toml",
        &format!(
            "version = 1\nname = \"Lost blind\"\n\n{}",
            tab_pane_step(w, "lost_blind"),
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "lost_blind.toml")?;
    let arrived = pane_in(&harness, &w.join("lost_blind"))?;
    transcript_with(
        &harness,
        sidebar,
        &[
            "whether a pane was started is unknown",
            "left behind: whether the failed spawn left a pane is unknown",
        ],
    )?;
    ensure!(
        geo(&harness, arrived.pane)?.cwd == w.join("lost_blind"),
        "the arrival the Spell could not see is still there"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j62_an_unreadable_baseline_refuses_every_layout_spawn_before_the_effect() -> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path();
    folders(w, &["blind_tab", "blind_window"])?;
    let fail_list = w.join("fail-list");
    let log = w.join("wezterm.log");
    recording_wezterm(shims.path(), &log, None, &fail_list)?;
    let blind = |name: &str, at: &str, folder: &str| {
        format!(
            "version = 1\nname = \"{name}\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch '{}'\"\n\n\
             [[steps]]\nkind = \"pane\"\ncommand = \"true\"\ncwd = \"{}\"\nat = \"{at}\"\n",
            text(&fail_list),
            text(&w.join(folder)),
        )
    };
    spell_file(
        &harness,
        "blind_tab.toml",
        &blind("Blind tab", "tab", "blind_tab"),
    )?;
    spell_file(
        &harness,
        "blind_window.toml",
        &blind("Blind window", "window", "blind_window"),
    )?;
    let sidebar = start_sidebar(&harness)?;
    for (file, folder) in [
        ("blind_tab.toml", "blind_tab"),
        ("blind_window.toml", "blind_window"),
    ] {
        begin(&harness, sidebar, file)?;
        transcript_with(
            &harness,
            sidebar,
            &[
                "could not list WezTerm's panes before opening the pane",
                "nothing was started",
            ],
        )?;
        std::fs::remove_file(&fail_list).context("readmitting the listing")?;
        none_in(&harness, &w.join(folder))?;
        close_spellbook(&harness, sidebar)?;
    }
    let seen_calls = wezterm_subcommands(&log)?;
    ensure!(
        !seen_calls
            .iter()
            .any(|call| call == "spawn" || call == "split-pane"),
        "no pane was asked for after an unreadable baseline: {seen_calls:?}"
    );
    Ok(())
}

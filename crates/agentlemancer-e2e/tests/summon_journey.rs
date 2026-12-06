//! **J41 — `gentle summon` lands with the worktree** (Arc 19 slice 1, `ADR-0042`, ruling L7;
//! acceptance A12).
//!
//! Through the real binary and a private headless `WezTerm`, with a distinct stand-in program
//! configured for each Harness through `[programs] claude`, `opencode` and `omp`:
//! - `gentle worktree add alpha` prints the new worktree's path alone on stdout, and that path is
//!   what `gentle summon` is given (the Spell's composition, L12);
//! - no place (no pane in the worktree): a new tab at the folder, titled `ψ alpha`, running the
//!   stand-in there;
//! - one place: a split beside it, in its tab, and the new pane is the tab's active one;
//! - `--tab`: a new tab whatever the places, titled `ψ beta`;
//! - the main checkout is a worktree too (ADR-0031): `--tab` into it opens a tab titled `ψ main`;
//! - two or more places: beside the pane `gentle summon` ran in when that is one of them, else beside
//!   the first place in (window, tab, pane) order;
//! - a sole place in a second window (R5): the newcomer lands beside it there, and
//!   the line says the window was not raised (no bridge, no focus request written) or that the
//!   installed bridge was asked, by one focus request naming the newcomer's pane;
//! - nothing is written to the data dir by any of it;
//! - the requested Harness is the one that runs (round-3 finding F-5): the steps summon
//!   `claude`, `opencode` and `omp` in turn, each stand-in names itself on its READY line, and
//!   every new pane must show the requested stand-in's line and no other's. Every adapter's
//!   `summon_argv` is its configured program with no arguments, so the program is what tells
//!   them apart.
//!
//! Every `gentle` here is the test's own child with the harness's sealed environment and
//! `$WEZTERM_PANE` naming the pane it "ran in". A headless mux has no client, so which tab a
//! window draws is not observable; each check reads what is: the new pane's tab, cwd, tab title,
//! screen and whether it is its tab's active pane. `#[ignore]`d like every journey.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agentlemancer_core::domain::PaneId;
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::playground::strip_file_url;
use agentlemancer_e2e::{Harness, Placement};
use agentlemancer_system::bridge::{
    BridgeIntegration, FOCUS_USER_VAR, focus_request_escape, installed_focus_token,
};
use anyhow::{Context as _, Result};
use serde_json::Value;

/// The skip guard every journey opens with (`AGENTLEMANCER_E2E_REQUIRE=1` makes a missing `wezterm`
/// or `/bin/zsh` a failure).
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// What every stand-in harness prints once it runs, followed by its own Harness token; then it
/// waits on its tty.
const READY: &str = "J41-STAND-IN-READY";

/// The Harness tokens J41 summons, each with its own configured stand-in.
const KINDS: [&str; 3] = ["claude", "opencode", "omp"];

/// The READY line `kind`'s stand-in prints.
fn ready_line(kind: &str) -> String {
    format!("{READY} {kind}")
}

/// One pane as `wezterm cli list --format json` reports it.
#[derive(Debug, Clone)]
struct Listed {
    pane: u64,
    tab: u64,
    window: u64,
    left_col: u64,
    is_active: bool,
    cwd: PathBuf,
    tab_title: String,
}

fn listed(harness: &Harness) -> Result<Vec<Listed>> {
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
            let string = |key: &str| {
                pane.get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            Ok(Listed {
                pane: number("pane_id")?,
                tab: number("tab_id")?,
                window: number("window_id")?,
                left_col: number("left_col")?,
                is_active: pane
                    .get("is_active")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                cwd: PathBuf::from(strip_file_url(&string("cwd"))),
                tab_title: string("tab_title"),
            })
        })
        .collect()
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Runs the agentlemancer binary in `cwd` with the harness's environment and `$WEZTERM_PANE` set to
/// `pane`, and returns its stdout; a non-zero exit is an error carrying stderr.
fn gentle(harness: &Harness, cwd: &Path, pane: u64, args: &[&str]) -> Result<String> {
    let mut command = Command::new(harness.agentlemancer_bin());
    harness.seal_env(&mut command);
    command
        .current_dir(cwd)
        .env("WEZTERM_PANE", pane.to_string())
        .args(args);
    let output = command
        .output()
        .with_context(|| format!("running agentlemancer {args:?}"))?;
    anyhow::ensure!(
        output.status.success(),
        "`agentlemancer {args:?}` exited {:?}: stdout {:?}, stderr {:?}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// [`gentle`] on a terminal of the test's own: util-linux `script` gives the child a pty and copies
/// every byte the child writes to it — the success line and any focus request escape alike — to
/// its own stdout, which is returned with the pty's `\r\n` turned back into `\n`. A headless mux
/// exposes no pane's user variables (`wezterm cli list --format json` has no such field, and
/// `user-var-changed` never fires headless — `portal_animation_mechanics.rs` Q7b), so the escape is read where
/// it is written rather than where a GUI would act on it.
fn gentle_on_a_terminal(harness: &Harness, cwd: &Path, pane: u64, args: &[&str]) -> Result<String> {
    let script = ["/usr/bin/script", "/bin/script"]
        .into_iter()
        .find(|candidate| Path::new(candidate).is_file())
        .context(
            "util-linux `script` (gives `gentle` a terminal of the test's own) is not installed",
        )?;
    let quote = |word: &str| format!("'{}'", word.replace('\'', r"'\''"));
    let mut line = quote(&text(harness.agentlemancer_bin()));
    for arg in args {
        line = line + " " + &quote(arg);
    }
    let mut command = Command::new(script);
    harness.seal_env(&mut command);
    command
        .current_dir(cwd)
        .env("WEZTERM_PANE", pane.to_string())
        .env("SHELL", "/bin/sh")
        .args([
            "--quiet",
            "--echo",
            "never",
            "--return",
            "--command",
            &line,
            "/dev/null",
        ])
        .stdin(Stdio::null());
    let output = command
        .output()
        .with_context(|| format!("running agentlemancer {args:?} under {script}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
    anyhow::ensure!(
        output.status.success(),
        "`agentlemancer {args:?}` on a terminal exited {:?}: terminal {stdout:?}, stderr {:?}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(stdout)
}

/// How a step runs `gentle`: [`gentle`] or [`gentle_on_a_terminal`].
type Runner = fn(&Harness, &Path, u64, &[&str]) -> Result<String>;

/// The stand-in harness for `kind`: says it runs, naming itself, then waits on its tty.
fn write_stand_in(path: &Path, kind: &str) -> Result<()> {
    agentlemancer_testkit::write_executable(
        path,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' '{}'\nexec cat\n",
            ready_line(kind)
        ),
    )
    .with_context(|| format!("writing {}", path.display()))
}

/// Summons `kind` into `folder` from `from`, waits for the one new pane that runs a stand-in
/// there, and checks that the stand-in is `kind`'s and no other Harness's (F-5).
fn summon(
    harness: &Harness,
    kind: &str,
    from: u64,
    folder: &Path,
    extra: &[&str],
) -> Result<(Listed, Vec<Listed>)> {
    summon_by(harness, gentle, kind, from, folder, extra)
        .map(|(arrived, before, _)| (arrived, before))
}

/// [`summon`] through `run`, also answering what `gentle` printed.
fn summon_by(
    harness: &Harness,
    run: Runner,
    kind: &str,
    from: u64,
    folder: &Path,
    extra: &[&str],
) -> Result<(Listed, Vec<Listed>, String)> {
    let before = listed(harness)?;
    let known: Vec<u64> = before.iter().map(|found| found.pane).collect();
    let folder_text = text(folder);
    let mut args = vec!["summon", kind, folder_text.as_str()];
    args.extend_from_slice(extra);
    let printed = run(harness, &harness.work_dir(), from, &args)?;
    let arrived = harness.wait_for(
        &format!("one new pane in {}", folder.display()),
        |harness| {
            Ok(listed(harness)?
                .into_iter()
                .find(|found| !known.contains(&found.pane) && found.cwd == folder))
        },
    )?;
    let screen = harness.wait_for_text(arrived.pane, "a stand-in harness running", |screen| {
        screen.contains(READY)
    })?;
    let ran: Vec<&str> = KINDS
        .into_iter()
        .filter(|other| {
            screen
                .lines()
                .any(|line| line.trim_end() == ready_line(other))
        })
        .collect();
    anyhow::ensure!(
        ran == [kind],
        "`gentle summon {kind}` runs {kind}'s program and no other: the new pane ran {ran:?}, \
         screen {screen:?}"
    );
    let now = listed(harness)?;
    let fresh: Vec<&Listed> = now
        .iter()
        .filter(|found| !known.contains(&found.pane))
        .collect();
    anyhow::ensure!(
        fresh.len() == 1,
        "exactly one pane arrives per summon: {fresh:?}"
    );
    let arrived = now
        .iter()
        .find(|found| found.pane == arrived.pane)
        .cloned()
        .context("the new pane is listed")?;
    Ok((arrived, before, printed))
}

fn find(panes: &[Listed], pane: u64) -> Result<Listed> {
    panes
        .iter()
        .find(|found| found.pane == pane)
        .cloned()
        .with_context(|| format!("pane {pane} in {panes:?}"))
}

/// Every entry directly in the harness's data dir (`$AGENTLEMANCER_DATA_DIR` of every `gentle` child).
fn data_entries(harness: &Harness) -> Result<BTreeSet<PathBuf>> {
    let data = harness.data_dir();
    let entries =
        std::fs::read_dir(&data).with_context(|| format!("reading {}", data.display()))?;
    let mut found = BTreeSet::new();
    for entry in entries {
        found.insert(
            entry
                .with_context(|| format!("an entry of {}", data.display()))?
                .path(),
        );
    }
    Ok(found)
}

/// The sealed roots every J41 story starts from: a repository `proj` with one commit and a
/// second worktree `proj-<worktree>` on a branch of that name; a zsh startup file in the private
/// home; and one distinct stand-in per Harness in agentlemancer's config. Answers the sandbox, the
/// main checkout and the second worktree.
fn prepare(harness: &Harness, worktree: &str) -> Result<(GitSandbox, PathBuf, PathBuf)> {
    let sandbox = GitSandbox::new(&harness.work_dir().with_file_name("j41"))?;
    let repo = sandbox.root().join("proj");
    sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
    sandbox.commit_file(&repo, "a.txt", "a\n", "a")?;
    let second = sandbox.root().join(format!("proj-{worktree}"));
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            worktree,
            &text(&second),
            "main",
        ],
    )?;
    // Every Harness spawn runs `/bin/zsh -l -i -c "exec …"` (ADR-0010); with no startup file in
    // the private home, zsh would stop at `zsh-newuser-install` before the stand-in ran.
    let home = harness
        .claude_home()
        .parent()
        .context("Claude Code's home sits in HOME")?
        .to_path_buf();
    std::fs::write(
        home.join(".zshrc"),
        "# J41: a startup file, so zsh asks nothing\n",
    )
    .with_context(|| format!("writing {}", home.join(".zshrc").display()))?;
    // F-5: one distinct stand-in per Harness, so each pane shows which program was started.
    let mut programs = String::from("[programs]\n");
    for kind in KINDS {
        let stand_in = harness.work_dir().join(format!("j41-stand-in-{kind}"));
        write_stand_in(&stand_in, kind)?;
        programs += &[kind, " = \"", &text(&stand_in), "\"\n"].concat();
    }
    harness.write_config(&programs)?;
    Ok((sandbox, repo, second))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "One story: each count of places in turn."
)]
fn j41_ag_summon_lands_in_a_titled_new_tab_beside_its_place_or_where_forced() -> Result<()> {
    let harness = harness!();
    let (sandbox, repo, beta) = prepare(&harness, "beta")?;

    // The pane every `gentle` "runs in" unless a step says otherwise: outside every worktree.
    let invoker = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    // L7/L23: `gentle summon` names the events root and opens nothing.
    let data_before = data_entries(&harness)?;

    // `gentle worktree add` composes with `gentle summon`: its stdout is the path, alone.
    let printed = gentle(&harness, &repo, invoker, &["worktree", "add", "alpha"])?;
    let alpha = sandbox.root().join("proj-alpha");
    anyhow::ensure!(
        printed == format!("{}\n", text(&alpha)),
        "`gentle worktree add alpha` prints the new worktree's path alone: {printed:?}"
    );
    let alpha = PathBuf::from(printed.trim_end_matches('\n'));

    // No place: a new tab at the folder, titled `ψ alpha`, its pane the active one.
    let (first, before) = summon(&harness, "claude", invoker, &alpha, &[])?;
    anyhow::ensure!(
        !before.iter().any(|found| found.tab == first.tab),
        "no place: the agent lands in a tab of its own: {first:?} among {before:?}"
    );
    anyhow::ensure!(
        first.tab_title == "ψ alpha",
        "the new tab is titled `ψ <short name>`: {first:?}"
    );
    anyhow::ensure!(first.is_active, "the new pane is active: {first:?}");

    // One place: a split beside it, in its tab; the new pane is active, the place no longer.
    let place = harness.spawn_pane(Placement::NewTab, &beta, &["/bin/sh"])?;
    harness.wait_for("the place to report beta's folder", |harness| {
        Ok(listed(harness)?
            .into_iter()
            .find(|found| found.pane == place && found.cwd == beta))
    })?;
    let (second, _) = summon(&harness, "opencode", invoker, &beta, &[])?;
    let now = listed(&harness)?;
    let place_now = find(&now, place)?;
    anyhow::ensure!(
        second.tab == place_now.tab && second.left_col > place_now.left_col,
        "one place: a split beside it in its tab: {second:?} beside {place_now:?}"
    );
    anyhow::ensure!(
        second.is_active && !place_now.is_active,
        "the new pane is its tab's active one: {second:?}, {place_now:?}"
    );
    anyhow::ensure!(
        !harness.text(place)?.contains(READY),
        "nothing is typed into or run in the place itself"
    );

    // `--tab`: a new tab whatever the places, titled `ψ beta`.
    let (third, before) = summon(&harness, "omp", invoker, &beta, &["--tab"])?;
    anyhow::ensure!(
        !before.iter().any(|found| found.tab == third.tab),
        "--tab forces a tab of its own: {third:?} among {before:?}"
    );
    anyhow::ensure!(
        third.tab_title == "ψ beta",
        "the forced tab is titled too: {third:?}"
    );
    anyhow::ensure!(third.is_active, "the new pane is active: {third:?}");

    // L7 with ADR-0031: the main checkout is a worktree, titled by its short name, `main`.
    let (main_tab, before) = summon(&harness, "claude", invoker, &repo, &["--tab"])?;
    anyhow::ensure!(
        !before.iter().any(|found| found.tab == main_tab.tab),
        "--tab into the main checkout opens a tab of its own: {main_tab:?} among {before:?}"
    );
    anyhow::ensure!(
        main_tab.tab_title == "ψ main",
        "the main checkout's tab is titled `ψ main`: {main_tab:?}"
    );
    anyhow::ensure!(main_tab.is_active, "the new pane is active: {main_tab:?}");

    // Several places, run from one of them: beside that one.
    let (fourth, _) = summon(&harness, "opencode", third.pane, &beta, &[])?;
    anyhow::ensure!(
        fourth.tab == third.tab,
        "several places: beside the pane `gentle summon` ran in: {fourth:?} vs {third:?}"
    );

    // Several places, run from outside them: beside the first in (window, tab, pane) order.
    let now = listed(&harness)?;
    let mut places: Vec<&Listed> = now.iter().filter(|found| found.cwd == beta).collect();
    places.sort_by_key(|found| (found.window, found.tab, found.pane));
    let first_in_order = places
        .first()
        .map(|found| found.tab)
        .context("beta's places")?;
    let (fifth, _) = summon(&harness, "omp", invoker, &beta, &[])?;
    anyhow::ensure!(
        fifth.tab == first_in_order,
        "several places, run from elsewhere: beside the first in tab order: {fifth:?}, places \
         {places:?}"
    );
    // S-8: a worktree subfolder is where the agent starts, not the worktree's root.
    let src = beta.join("src");
    std::fs::create_dir(&src).with_context(|| format!("creating {}", src.display()))?;
    summon(&harness, "claude", invoker, &src, &["--tab"])?;
    // S-10: a plain folder owns only panes inside it: from sibling `notes/b`, `notes/a` (no
    // place) opens a tab of its own.
    let (a, b) = (
        sandbox.root().join("notes/a"),
        sandbox.root().join("notes/b"),
    );
    std::fs::create_dir_all(&a).and(std::fs::create_dir_all(&b))?;
    let in_b = harness.spawn_pane(Placement::NewTab, &b, &["/bin/sh"])?;
    harness.wait_for("the pane in notes/b", |harness| {
        Ok(listed(harness)?
            .into_iter()
            .find(|found| found.pane == in_b && found.cwd == b))
    })?;
    let (sixth, before) = summon(&harness, "opencode", in_b, &a, &[])?;
    anyhow::ensure!(
        !before.iter().any(|found| found.tab == sixth.tab),
        "a plain folder's sibling is no place: {sixth:?} among {before:?}"
    );
    let data_after = data_entries(&harness)?;
    anyhow::ensure!(
        data_after == data_before,
        "no summon writes to the data dir: before {data_before:?}, after {data_after:?}"
    );
    Ok(())
}

/// Every OSC 1337 `SetUserVar` escape in `printed`, in order, each through its `BEL`.
fn focus_requests(printed: &str) -> Vec<&str> {
    let opener = "\u{1b}]1337;SetUserVar=";
    printed
        .match_indices(opener)
        .map(|(at, _)| {
            let rest = &printed[at..];
            rest.find('\u{7}').map_or(rest, |end| &rest[..=end])
        })
        .collect()
}

/// R5, saboteur S-1..S-3: the only place of a worktree is
/// a pane in a second window and `gentle summon` runs from a pane in the first. The newcomer lands
/// beside the place, in that window, and the success line says what became of raising it:
/// - no bridge installed: it was not raised, and no focus request was written;
/// - the bridge module the installer itself writes into the sandbox's config: the bridge was
///   asked, through one focus request naming the newcomer's pane (not the invoking pane).
///
/// `gentle` runs on a terminal of the test's own ([`gentle_on_a_terminal`]), so a request it makes
/// is captured byte for byte; with no terminal there would be nothing to write it to.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j41_ag_summon_beside_a_place_in_another_window_says_whether_the_bridge_was_asked() -> Result<()>
{
    let harness = harness!();
    let (_sandbox, _repo, gamma) = prepare(&harness, "gamma")?;
    let invoker = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let place = harness.spawn_pane(Placement::NewWindow, &gamma, &["/bin/sh"])?;
    let place = harness.wait_for("the place to report gamma's folder", |harness| {
        Ok(listed(harness)?
            .into_iter()
            .find(|found| found.pane == place && found.cwd == gamma))
    })?;
    let invoking_window = find(&listed(&harness)?, invoker)?.window;
    anyhow::ensure!(
        place.window != invoking_window,
        "the place is in a second window: {place:?}, invoker's window {invoking_window}"
    );
    let not_raised = "; it is in another window, which was not raised: no installed WezTerm \
                      bridge raises windows";
    let asked = "; it is in another window, and the WezTerm bridge was asked to raise it";

    // (a) No bridge: beside the place in its window, said plainly not raised, nothing asked.
    let (first, _, printed) = summon_by(
        &harness,
        gentle_on_a_terminal,
        "claude",
        invoker,
        &gamma,
        &[],
    )?;
    anyhow::ensure!(
        first.window == place.window && first.tab == place.tab,
        "the newcomer lands beside the place, in the second window: {first:?} vs {place:?}"
    );
    anyhow::ensure!(
        printed.contains(&format!("pane {}, ", first.pane)) && printed.contains(not_raised),
        "with no bridge the line says the window was not raised: {printed:?}"
    );
    anyhow::ensure!(
        focus_requests(&printed).is_empty(),
        "with no bridge no focus request is made: {printed:?}"
    );

    // (b) The installer's own module in the sandbox's config: asked, naming the newcomer. The
    // first newcomer goes first, so the place is the sole one again and the split is as wide.
    harness.cli(&["kill-pane", "--pane-id", &first.pane.to_string()])?;
    harness.wait_for("the first newcomer to be gone", |harness| {
        Ok((!listed(harness)?
            .iter()
            .any(|found| found.pane == first.pane))
        .then_some(()))
    })?;
    harness.run_agentlemancer(&["integration", "install", "wezterm", "--yes"])?;
    let (second, _, printed) = summon_by(
        &harness,
        gentle_on_a_terminal,
        "opencode",
        invoker,
        &gamma,
        &[],
    )?;
    anyhow::ensure!(
        second.window == place.window,
        "the newcomer lands in the second window again: {second:?} vs {place:?}"
    );
    anyhow::ensure!(
        printed.contains(&format!("pane {}, ", second.pane)) && printed.contains(asked),
        "with the bridge installed the line says it asked for the raise: {printed:?}"
    );
    let module =
        BridgeIntegration::new(harness.xdg_config_dir().join("agentlemancer")).module_path();
    let token = installed_focus_token(&module).context("the installed bridge carries a token")?;
    let expected = focus_request_escape(&token, PaneId::new(second.pane));
    let requests = focus_requests(&printed);
    anyhow::ensure!(
        requests == [expected.as_str()],
        "one focus request, `{FOCUS_USER_VAR}` naming the newcomer's pane {} (invoker {invoker}): \
         {requests:?} in {printed:?}",
        second.pane
    );
    // S-9, S-11: `gamma` hidden from the list is still its place's worktree, and an invoker in
    // another tab of the place's own window is not in another window: nothing said, nothing asked.
    harness.cli(&["kill-pane", "--pane-id", &second.pane.to_string()])?;
    let config = harness.xdg_config_dir().join("agentlemancer/config.toml");
    let hide = format!("[worktrees]\nhide = ['{}']\n", text(&gamma));
    harness.write_config(&(std::fs::read_to_string(&config)? + &hide))?;
    let pane = place.pane.to_string();
    let cwd = text(&harness.work_dir());
    let spawned = harness.cli(&["spawn", "--pane-id", &pane, "--cwd", &cwd, "/bin/sh"])?;
    let tab_mate: u64 = spawned.trim().parse()?;
    let (third, _, printed) =
        summon_by(&harness, gentle_on_a_terminal, "omp", tab_mate, &gamma, &[])?;
    anyhow::ensure!(
        third.tab == place.tab && find(&listed(&harness)?, tab_mate)?.tab != place.tab,
        "beside the hidden worktree's place, from another tab of its window: {third:?}"
    );
    anyhow::ensure!(
        !printed.contains("another window") && focus_requests(&printed).is_empty(),
        "another tab of the same window is no other window: {printed:?}"
    );
    Ok(())
}

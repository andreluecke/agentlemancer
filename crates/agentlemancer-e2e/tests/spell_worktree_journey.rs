//! **J58 — a Spell file's `worktree.add`: L15 from every row, an explicit `repo`, and the stoppable
//! creation** (Arc 22 slice 1, ADR-0057, ADR-0044's note; S1-A4, S1-A6).
//!
//! A real agentlemancer in a private mux window 92 columns wide over the repository `proj`, with a
//! recording `git` shim first on every child's `PATH` and the harness's recording stand-in `gh`:
//! - S1-A4: cast from the project's header, a worktree row and an agent row, the Step checks out a
//!   local branch, creates one tracking the one remote that has it (as last fetched), and creates one
//!   from the base — each read back through git (branch, upstream, path); a name on two remotes and an
//!   occupied target are refused with nothing created; a Spell with an explicit `repo` casts from a
//!   plain-folder row; one without `repo` is refused there before any input; no built-in `fetch` and no
//!   `gh` call; a failing hook leaves the worktree, said, and the later `summon` never runs;
//! - S1-A6: while the Step's hook is held, `n`, `R`, `P`, `d` and ADR-0020's offer refuse with the creation
//!   named and a changed selection changes nothing (the worktree lands in the project the cast began
//!   in); `q` is refused; `esc` stops git's group, the read-back says what is there, no later Step runs,
//!   and the exclusions lift only once the stop is settled; `ctrl+c` stops git's group and no later Step
//!   runs; a refused write, a write that leaves an unlisted folder and a worktree a later Step removed
//!   are each said as the world shows them at settlement.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;

use agentlemancer_e2e::{per_words, worktree_row};
use anyhow::{Context as _, Result, ensure};
use spell_cast::{
    Project, answer_text, arrival, begin, close_spellbook, configure_stand_ins,
    ensure_no_network_git, fifo, flat, listed, recording_git, release, script,
    select_row_containing, sidebar_over, spell_file, start_with_shims, text, transcript_with,
    wait_footer, witness, writing_git,
};

/// M at the list's cap.
const COLS: u16 = 92;

/// The worktree Spell: one text Input, `worktree.add` without `repo`, then a `run` whose script
/// (`record`, written into `record_dir`) records the three Results in a file named by the branch.
/// The command holds no `'` (the login-shell barrier).
fn worktree_spell(record_dir: &std::path::Path) -> Result<String> {
    let record = record_dir.join("record.sh");
    script(
        &record,
        &format!(
            "printf '%s|%s|%s' \"$AGENTLEMANCER_STEP_WT_PATH\" \"$AGENTLEMANCER_STEP_WT_BRANCH\" \
             \"$AGENTLEMANCER_STEP_WT_SHORT\" > '{dir}'/\"$AGENTLEMANCER_STEP_WT_BRANCH\"",
            dir = text(record_dir),
        ),
    )?;
    Ok(format!(
        "version = 1\nname = \"Branch\"\n\n\
         [[inputs]]\nid = \"branch\"\nlabel = \"Branch name\"\n\n\
         [[steps]]\nkind = \"worktree.add\"\nid = \"wt\"\nname = \"{{input.branch}}\"\n\n\
         [[steps]]\nkind = \"run\"\ncommand = \"{record}\"\n",
        record = text(&record),
    ))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "three cases from every row kind, two refusals and the project scope"
)]
fn j58_l15_cases_from_every_row_kind_and_an_explicit_repo() -> Result<()> {
    // S1-A4 (G7, G8, L15, Q10, Q19).
    let shims = witness()?;
    let log = shims.path().join("git.log");
    recording_git(shims.path(), &log)?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    configure_stand_ins(&harness)?;
    let project = Project::new(&harness, "j58-l15")?;
    let sandbox = &project.sandbox;
    // Two remotes, fetched by the fixture (never by agentlemancer): `remote-only` on origin alone,
    // `dup` on both; a local branch `local-one`; an existing worktree `feat` with an agent in it.
    for remote in ["origin", "other"] {
        let upstream = sandbox.root().join(format!("{remote}.git"));
        sandbox.git(
            sandbox.root(),
            &[
                "clone",
                "--quiet",
                "--bare",
                &text(&project.repo),
                &text(&upstream),
            ],
        )?;
        sandbox.git(&project.repo, &["remote", "add", remote, &text(&upstream)])?;
    }
    sandbox.git(&project.repo, &["branch", "remote-only"])?;
    sandbox.git(&project.repo, &["branch", "dup"])?;
    sandbox.git(
        &project.repo,
        &["push", "--quiet", "origin", "remote-only", "dup"],
    )?;
    sandbox.git(&project.repo, &["push", "--quiet", "other", "dup"])?;
    sandbox.git(&project.repo, &["fetch", "--quiet", "--all"])?;
    sandbox.git(&project.repo, &["branch", "-D", "remote-only", "dup"])?;
    sandbox.git(&project.repo, &["branch", "local-one"])?;
    let feat = project.add("feat")?;
    harness.write_transcript_in("j58-agent", "the resting agent", &feat)?;
    harness.write_transcript("j58-plain", "an agent in a plain folder")?;
    // `track` saves its argument as the whole tracked set: one call for both Cards.
    harness.track(&["j58-agent", "j58-plain"])?;
    std::fs::create_dir_all(project.sibling("occupied")).context("the occupied target")?;
    let seen = witness()?;
    let records = seen.path();
    spell_file(&harness, "branch.toml", &worktree_spell(records)?)?;
    spell_file(
        &harness,
        "explicit.toml",
        &format!(
            "version = 1\nname = \"Explicit\"\n\n\
             [[steps]]\nkind = \"worktree.add\"\nrepo = \"{repo}\"\nname = \"from-anywhere\"\n",
            repo = text(&project.repo),
        ),
    )?;
    let local_tip = sandbox.rev(&project.repo, "refs/heads/local-one")?;

    let sidebar = sidebar_over(&harness, &project.repo)?;
    harness.wait_for_text(sidebar, "the worktree, the agents", |screen| {
        worktree_row(screen, "ψ feat").is_some() && screen.contains("an agent in a plain folder")
    })?;
    let rows: [(&str, &str); 3] = [
        ("the project's header", "local-one"),
        ("a worktree row", "remote-only"),
        ("an agent row", "brand-new"),
    ];
    for (row, branch) in rows {
        match row {
            "the project's header" => select_row_containing(&harness, sidebar, "repo")?,
            "a worktree row" => harness.select_worktree_row(sidebar, "ψ feat")?,
            _ => select_row_containing(&harness, sidebar, "the resting agent")?,
        }
        begin(&harness, sidebar, "branch.toml")?;
        let field = answer_text(&harness, sidebar, ("Branch name", 1, 1), branch)?;
        ensure!(
            flat(&field).contains(&format!("{}repo", spell_cast::context_word())),
            "the field names the frozen project ({row}): {field}"
        );
        if row != "the project's header" {
            ensure!(
                flat(&field).contains("· ψ feat"),
                "the field names the frozen worktree ({row}): {field}"
            );
        }
        wait_footer(
            &harness,
            sidebar,
            &format!("{branch} from {row}"),
            per_words("Spell 'Branch' finished", "script 'Branch' finished"),
        )?;
        let path = project.sibling(branch);
        ensure!(
            project.worktrees()?.contains(&path),
            "{branch}: a worktree at {}",
            path.display()
        );
        let recorded = std::fs::read_to_string(records.join(branch))
            .with_context(|| format!("the Results of {branch}"))?;
        ensure!(
            recorded == format!("{}|{branch}|{branch}", text(&path)),
            "{branch}: path, branch and short published: {recorded:?}"
        );
        close_spellbook(&harness, sidebar)?;
    }
    ensure!(
        sandbox.rev(&project.repo, "refs/heads/local-one")? == local_tip,
        "the local branch was checked out, not moved"
    );
    let upstream = sandbox.git(
        &project.repo,
        &["rev-parse", "--abbrev-ref", "remote-only@{upstream}"],
    )?;
    ensure!(
        upstream.trim() == "origin/remote-only",
        "tracks its one remote: {upstream:?}"
    );
    let base = sandbox.rev(&project.repo, "refs/heads/main")?;
    ensure!(
        sandbox.rev(&project.repo, "refs/heads/brand-new")? == base,
        "a new branch starts at the sampled base"
    );

    // D18: the last cast above (`brand-new`, finished) is what the footer and the transcript
    // show. A refusal before any effect — a name on two remotes, an occupied target — is R11, not a
    // transcript: nothing created, the later run never runs, and that previous account stays byte for byte.
    let kept = ["ran: 1 worktree.add wt", "ran: 2 run"];
    transcript_with(&harness, sidebar, &kept)?;
    close_spellbook(&harness, sidebar)?;
    for name in ["dup", "occupied"] {
        let before = project.worktrees()?;
        select_row_containing(&harness, sidebar, "repo")?;
        begin(&harness, sidebar, "branch.toml")?;
        answer_text(&harness, sidebar, ("Branch name", 1, 1), name)?;
        let refused = wait_footer(
            &harness,
            sidebar,
            &format!("{name} refused before any effect"),
            per_words(
                "Spell 'Branch' did not start: step 1/2 (worktree.add) was refused",
                "script 'Branch' did not start: step 1/2 (worktree.add) was refused",
            ),
        )?;
        ensure!(
            flat(&refused).contains("nothing was created"),
            "{name}: the creation's own refusal words: {refused}"
        );
        ensure!(project.worktrees()? == before, "{name}: no worktree");
        ensure!(!project.has_branch(name)?, "{name}: no local branch");
        ensure!(
            !records.join(name).exists(),
            "{name}: the later run never ran"
        );
        close_spellbook(&harness, sidebar)?;
        wait_footer(
            &harness,
            sidebar,
            &format!("{name}: the previous outcome is still the footer's"),
            per_words("Spell 'Branch' finished", "script 'Branch' finished"),
        )?;
        let account = flat(&transcript_with(&harness, sidebar, &kept)?);
        ensure!(
            !account.contains("failed: 1 worktree.add") && !account.contains("skipped: 2 run"),
            "{name}: the retained transcript is the previous cast's, not a failed one: {account}"
        );
        close_spellbook(&harness, sidebar)?;
    }

    // D18, the other side: a `run` that attempted its effect, then a `worktree.add` refused before its
    // own, is a failed Step 2 — the account is real, so the history is replaced (T16).
    spell_file(
        &harness,
        "late-refusal.toml",
        &format!(
            "version = 1\nname = \"Late\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {marker}\"\n\n\
             [[steps]]\nkind = \"worktree.add\"\nrepo = \"{repo}\"\nname = \"occupied\"\n",
            marker = text(&records.join("late-ran")),
            repo = text(&project.repo),
        ),
    )?;
    select_row_containing(&harness, sidebar, "repo")?;
    begin(&harness, sidebar, "late-refusal.toml")?;
    wait_footer(&harness, sidebar, "step 2 refused", "failed at step 2/2")?;
    let account = transcript_with(
        &harness,
        sidebar,
        &[
            "ran: 1 run",
            "failed: 2 worktree.add",
            "failed before it started",
        ],
    )?;
    ensure!(
        !flat(&account).contains("brand-new"),
        "the earlier cast's transcript was replaced: {account}"
    );
    ensure!(
        records.join("late-ran").exists(),
        "Step 1's run attempted its effect"
    );
    close_spellbook(&harness, sidebar)?;

    // Project scope: a plain folder's agent row. Without `repo`: refused before any input.
    select_row_containing(&harness, sidebar, "an agent in a plain folder")?;
    begin(&harness, sidebar, "branch.toml")?;
    let refused = harness.wait_for_text(sidebar, "the context refusal", |screen| {
        flat(screen).contains(per_words(
            "needs a Crypt that is a git repository",
            "needs a project that is a git repository",
        ))
    })?;
    ensure!(
        !refused.contains("Branch name (1 of 1)"),
        "no input was asked: {refused}"
    );
    close_spellbook(&harness, sidebar)?;
    // With an explicit `repo`: it casts from that row.
    begin(&harness, sidebar, "explicit.toml")?;
    wait_footer(
        &harness,
        sidebar,
        "the explicit repo's Spell",
        per_words("Spell 'Explicit' finished", "script 'Explicit' finished"),
    )?;
    ensure!(
        project
            .worktrees()?
            .contains(&project.sibling("from-anywhere")),
        "the explicit repo got its worktree"
    );
    close_spellbook(&harness, sidebar)?;

    ensure_no_network_git(&log)?;
    ensure!(
        harness.gh().calls()?.is_empty(),
        "no built-in gh call: {:?}",
        harness.gh().calls()?
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j58_a_failing_hook_leaves_the_worktree_said_and_no_summon() -> Result<()> {
    // S1-A4's last sentence (G3, Q18): a creation whose hook fails is a failed Step with the
    // worktree observed and named; the later summon never starts a pane.
    let shims = witness()?;
    recording_git(shims.path(), &shims.path().join("git.log"))?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    configure_stand_ins(&harness)?;
    let project = Project::new(&harness, "j58-hook")?;
    project.hook("echo 'setup broke' >&2\nexit 1")?;
    spell_file(
        &harness,
        "hooked.toml",
        &format!(
            "version = 1\nname = \"Hooked\"\n\n\
             [[steps]]\nkind = \"worktree.add\"\nid = \"wt\"\nrepo = \"{repo}\"\nname = \"hooked\"\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"claude\"\ncwd = \"{{steps.wt.path}}\"\n",
            repo = text(&project.repo),
        ),
    )?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    let before = listed(&harness)?.len();
    begin(&harness, sidebar, "hooked.toml")?;
    wait_footer(
        &harness,
        sidebar,
        "the hook's failure",
        "failed at step 1/2",
    )?;
    let path = project.sibling("hooked");
    let account = transcript_with(
        &harness,
        sidebar,
        &[
            "failed: 1 worktree.add",
            "skipped: 2 summon",
            "left behind: the worktree at",
        ],
    )?;
    ensure!(
        flat(&account).contains("setup may be incomplete"),
        "the read-back says the setup may be incomplete: {account}"
    );
    ensure!(
        project.worktrees()?.contains(&path),
        "git created it before the hook failed"
    );
    ensure!(
        listed(&harness)?.len() == before,
        "no Summon after a failed Step"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "every exclusion while held, the stop, and the lift"
)]
fn j58_a_held_creation_holds_the_exclusions_and_esc_stops_it() -> Result<()> {
    // S1-A6 (Q19, Q21, ADR-0044's note).
    let shims = witness()?;
    recording_git(shims.path(), &shims.path().join("git.log"))?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let project = Project::new(&harness, "j58-held")?;
    project.add("feat")?;
    let seen = witness()?;
    let w = seen.path();
    let gate = w.join("gate");
    fifo(&gate)?;
    let hook_body = w.join("hook-body.sh");
    script(
        &hook_body,
        &format!(
            "touch '{started}'\nread line < '{gate}'\ntouch '{after}'",
            started = text(&w.join("hook-started")),
            gate = text(&gate),
            after = text(&w.join("hook-after")),
        ),
    )?;
    project.hook(&format!("exec '{}'", text(&hook_body)))?;
    spell_file(
        &harness,
        "slow.toml",
        &format!(
            "version = 1\nname = \"Slow\"\n\n\
             [[steps]]\nkind = \"worktree.add\"\nrepo = \"{repo}\"\nname = \"slow\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {later}\"\n",
            repo = text(&project.repo),
            later = text(&w.join("later")),
        ),
    )?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    harness.wait_for_text(sidebar, "the worktree row", |screen| {
        worktree_row(screen, "ψ feat").is_some()
    })?;
    begin(&harness, sidebar, "slow.toml")?;
    harness.wait_for("the hook to be held", |_| {
        Ok(w.join("hook-started").exists().then_some(()))
    })?;
    close_spellbook(&harness, sidebar)?;

    // `n`: the field keeps the name and says a worktree is being created.
    select_row_containing(&harness, sidebar, "repo")?;
    harness.send(sidebar, "n")?;
    harness.send(sidebar, "other")?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "n refused while the Spell creates", |screen| {
        flat(screen).contains(per_words(
            "a worktree is being created already",
            "a worktree is already being created",
        ))
    })?;
    harness.send(sidebar, "\x1b")?;
    ensure!(!project.has_branch("other")?, "n created nothing");
    // No bare `esc` between the gates below: with a Spell running, an Escape on the bare sidebar is
    // CancelRunning and would stop the very creation this journey holds. Each gate's own
    // outcome is observed where the cockpit puts it; the held Spell is cancelled only at the end.
    // `R` on the header: the survey is left and the footer names the creation.
    select_row_containing(&harness, sidebar, "repo")?;
    harness.send(sidebar, "R")?;
    harness.wait_for_text(sidebar, "R refused", |screen| {
        flat(screen).contains("a worktree is being created")
    })?;
    // `P` on the header: the footer says the prune could not be done and the notices detail (`!`, an
    // overlay whose `esc` is its own) names the creation — where `prune_shell` puts a refusal.
    select_row_containing(&harness, sidebar, "repo")?;
    harness.send(sidebar, "P")?;
    harness.wait_for_text(sidebar, "P refused in the footer", |screen| {
        flat(screen).contains("Registrations could not be pruned")
    })?;
    harness.send(sidebar, "!")?;
    harness.wait_for_text(sidebar, "the notice naming the creation", |screen| {
        flat(screen).contains("still creating the worktree slow")
    })?;
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "the notices overlay closed", |screen| {
        !flat(screen).contains("still creating the worktree slow")
    })?;
    // `d` on the worktree row: refused with no dialog, naming the creation.
    harness.select_worktree_row(sidebar, "ψ feat")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "d refused", |screen| {
        flat(screen).contains("still creating the worktree slow")
    })?;
    ensure!(
        !flat(&harness.text(sidebar)?).contains("Delete the worktree"),
        "d opened no dialog"
    );
    ensure!(
        project.worktrees()?.contains(&project.sibling("feat")),
        "nothing removed"
    );
    // `q` is refused, naming the Spell.
    harness.send(sidebar, "q")?;
    harness.wait_for_text(sidebar, "q refused", |screen| {
        flat(screen).contains("'Slow' is running")
    })?;

    // esc stops git's group; the read-back is said; the later Step never runs.
    harness.send(sidebar, "\x1b")?;
    wait_footer(
        &harness,
        sidebar,
        "the stopped creation",
        "stopped at step 1/2",
    )?;
    harness.wait_for("the hook's group to be gone", |h| {
        Ok(h.processes_matching(&text(&hook_body))?
            .is_empty()
            .then_some(()))
    })?;
    ensure!(
        !w.join("hook-after").exists(),
        "the hook was stopped, not released"
    );
    ensure!(!w.join("later").exists(), "no later Step");
    let account = transcript_with(
        &harness,
        sidebar,
        &["stopped: 1 worktree.add", "skipped: 2 run"],
    )?;
    ensure!(
        flat(&account).contains("git was stopped by esc"),
        "the read-back's head: {account}"
    );
    close_spellbook(&harness, sidebar)?;

    // Settled: the exclusion is lifted — `d` asks again.
    harness.select_worktree_row(sidebar, "ψ feat")?;
    harness.send(sidebar, "d")?;
    let asked = harness.wait_for_text(sidebar, "d's dialog after the settlement", |screen| {
        flat(screen).contains("Delete the worktree \"repo-feat\"?")
    })?;
    ensure!(
        !flat(&asked).contains("still creating"),
        "the gate lifted: {asked}"
    );
    harness.send(sidebar, "\x1b")?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "three Spells, each read back at settlement"
)]
fn j58_what_the_world_holds_is_observed_at_settlement() -> Result<()> {
    // S1-A4 and S1-A6 (G3, Q18): a write git refuses leaves nothing; a write
    // that leaves a folder git does not list is named as that folder; a worktree an earlier Step made
    // and a later Step removed is said gone — never "left behind" from memory; so is a Summoned pane
    // the world closed before a later Step's failure.
    let shims = witness()?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    configure_stand_ins(&harness)?;
    let project = Project::new(&harness, "j58-observed")?;
    let residue = project.sibling("residue");
    writing_git(
        shims.path(),
        &[
            (
                "repo-refused",
                "echo 'fatal: refused by the stand-in' >&2",
                128,
            ),
            (
                "repo-residue",
                &format!("mkdir -p '{}'\necho 'fatal: half done' >&2", text(&residue)),
                128,
            ),
        ],
    )?;
    let seen = witness()?;
    let w = seen.path();
    let remove = w.join("remove.sh");
    script(
        &remove,
        &format!(
            "git -C '{}' worktree remove --force \"$AGENTLEMANCER_STEP_WT_PATH\"",
            text(&project.repo)
        ),
    )?;
    for name in ["refused", "residue"] {
        spell_file(
            &harness,
            &format!("{name}.toml"),
            &format!(
                "version = 1\nname = \"{name}\"\n\n\
                 [[steps]]\nkind = \"worktree.add\"\nid = \"wt\"\nrepo = \"{repo}\"\nname = \"{name}\"\n\n\
                 [[steps]]\nkind = \"summon\"\nharness = \"claude\"\ncwd = \"{{steps.wt.path}}\"\n",
                repo = text(&project.repo),
            ),
        )?;
    }
    spell_file(
        &harness,
        "vanish.toml",
        &format!(
            "version = 1\nname = \"vanish\"\n\n\
             [[steps]]\nkind = \"worktree.add\"\nid = \"wt\"\nrepo = \"{repo}\"\nname = \"vanish\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"{remove}\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"exit 3\"\n",
            repo = text(&project.repo),
            remove = text(&remove),
        ),
    )?;
    let gate = w.join("reaped-gate");
    fifo(&gate)?;
    let hold = w.join("reaped.sh");
    script(
        &hold,
        &format!(
            "touch '{started}'\nread line < '{gate}'\nexit 3",
            started = text(&w.join("reaped-held")),
            gate = text(&gate),
        ),
    )?;
    spell_file(
        &harness,
        "reaped.toml",
        &format!(
            "version = 1\nname = \"reaped\"\n\n\
             [[steps]]\nkind = \"worktree.add\"\nid = \"wt\"\nrepo = \"{repo}\"\nname = \"reaped\"\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"claude\"\ncwd = \"{{steps.wt.path}}\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"{hold}\"\n",
            repo = text(&project.repo),
            hold = text(&hold),
        ),
    )?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    let panes = listed(&harness)?.len();

    // A refused write: nothing was created, nothing is left behind, no Summon.
    begin(&harness, sidebar, "refused.toml")?;
    wait_footer(&harness, sidebar, "the refused write", "failed at step 1/2")?;
    transcript_with(
        &harness,
        sidebar,
        &[
            "failed: 1 worktree.add",
            "skipped: 2 summon",
            "left behind: nothing",
        ],
    )?;
    ensure!(
        !project.sibling("refused").exists() && !project.has_branch("refused")?,
        "a refused write created neither a folder nor a branch"
    );
    close_spellbook(&harness, sidebar)?;

    // A write that left a folder git does not list: named as that folder, not as a worktree.
    begin(&harness, sidebar, "residue.toml")?;
    wait_footer(
        &harness,
        sidebar,
        "the half-done write",
        "failed at step 1/2",
    )?;
    let account = transcript_with(
        &harness,
        sidebar,
        &[
            "failed: 1 worktree.add",
            "skipped: 2 summon",
            "left behind: the folder at",
        ],
    )?;
    ensure!(
        flat(&account).contains("git does not list it as a worktree")
            && !flat(&account).contains("left behind: the worktree at"),
        "the unlisted folder is not called a worktree: {account}"
    );
    ensure!(
        residue.is_dir() && !project.worktrees()?.contains(&residue),
        "the folder is there and git does not list it"
    );
    close_spellbook(&harness, sidebar)?;

    // An earlier Step's worktree removed by a later Step before a still later failure: gone, not
    // left behind.
    begin(&harness, sidebar, "vanish.toml")?;
    wait_footer(
        &harness,
        sidebar,
        "the third Step's failure",
        "failed at step 3/3",
    )?;
    let account = transcript_with(
        &harness,
        sidebar,
        &[
            "ran: 1 worktree.add wt",
            "ran: 2 run",
            "failed: 3 run — exited with status 3",
            "gone: the worktree at",
        ],
    )?;
    ensure!(
        flat(&account).contains("was no longer there when")
            && !flat(&account).contains("left behind: the worktree at"),
        "the removed worktree is said gone: {account}"
    );
    ensure!(
        !project.worktrees()?.contains(&project.sibling("vanish")),
        "the later Step really removed it"
    );
    ensure!(listed(&harness)?.len() == panes, "no Summon in any case");

    // A pane an earlier Step Summoned and the world has since closed: read back as absent, said gone
    // — never "left behind" from the Step's memory of it.
    close_spellbook(&harness, sidebar)?;
    let before = listed(&harness)?;
    begin(&harness, sidebar, "reaped.toml")?;
    harness.wait_for("the held Step to start", |_| {
        Ok(w.join("reaped-held").exists().then_some(()))
    })?;
    let reaped = project.sibling("reaped");
    let agent = arrival(&harness, &before, &reaped, "claude")?;
    harness.cli(&["kill-pane", "--pane-id", &agent.pane.to_string()])?;
    harness.wait_for("the Summoned pane to be gone", |h| {
        Ok(listed(h)?
            .iter()
            .all(|found| found.pane != agent.pane)
            .then_some(()))
    })?;
    release(&gate)?;
    wait_footer(
        &harness,
        sidebar,
        "the third Step's failure",
        "failed at step 3/3",
    )?;
    let account = transcript_with(
        &harness,
        sidebar,
        &[
            "ran: 2 summon",
            "failed: 3 run — exited with status 3",
            &format!("gone: pane {} was no longer there when", agent.pane),
        ],
    )?;
    ensure!(
        !flat(&account).contains("left behind: pane"),
        "the closed pane is not claimed left behind: {account}"
    );
    ensure!(
        listed(&harness)?
            .iter()
            .all(|found| found.pane != agent.pane),
        "the pane is really absent from the mux"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j58_the_offer_is_refused_and_the_context_is_frozen_while_a_spell_creates() -> Result<()> {
    // S1-A6 (Q10, Q19, Q21): ADR-0020's offer is not armed while the Spell's
    // creation runs (J43's door, the Spell's creation behind it), and a selection moved to another
    // project after the cast began changes nothing — the worktree lands in the project the cast began
    // in. (`d`'s Yes is modal: no key reaches the Spellbook while its dialog is open, so a creation
    // cannot begin under an open dialog; its gate has an inline shell test instead.)
    let shims = witness()?;
    recording_git(shims.path(), &shims.path().join("git.log"))?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let alpha = Project::named(&harness, "j58-alpha", "alpha")?;
    let beta = Project::named(&harness, "j58-beta", "beta")?;
    let old = alpha.add("old")?;
    harness.write_transcript_in("j58-old", "old dead agent", &old)?;
    harness.track(&["j58-old"])?;
    let seen = witness()?;
    let w = seen.path();
    let gate = w.join("gate");
    fifo(&gate)?;
    let hook_body = w.join("hook-body.sh");
    script(
        &hook_body,
        &format!(
            "touch '{started}'\nread line < '{gate}'\ntouch '{after}'",
            started = text(&w.join("hook-started")),
            gate = text(&gate),
            after = text(&w.join("hook-after")),
        ),
    )?;
    // Installed after the `git worktree add` above, which would run it too.
    alpha.hook(&format!("exec '{}'", text(&hook_body)))?;
    spell_file(
        &harness,
        "ctx.toml",
        &format!(
            "version = 1\nname = \"Ctx\"\n\n\
             [[steps]]\nkind = \"worktree.add\"\nname = \"frozen\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {later}\"\n",
            later = text(&w.join("later")),
        ),
    )?;
    harness.run_agentlemancer(&["project", "add", &text(&beta.repo)])?;
    let sidebar = sidebar_over(&harness, &alpha.repo)?;
    harness.wait_for_text(sidebar, "alpha's Dead agent under ψ old", |screen| {
        worktree_row(screen, "ψ old").is_some() && screen.contains("old dead agent")
    })?;

    // Cast from alpha's row, then walk the selection over to beta.
    select_row_containing(&harness, sidebar, "alpha")?;
    begin(&harness, sidebar, "ctx.toml")?;
    harness.wait_for("the hook to be held", |_| {
        Ok(w.join("hook-started").exists().then_some(()))
    })?;
    close_spellbook(&harness, sidebar)?;
    select_row_containing(&harness, sidebar, "beta")?;

    // ADR-0020's offer: a Bury that empties `ψ old` of Cards offers no removal while the Spell creates.
    harness.select_tree_card(sidebar, 0)?;
    harness.send(sidebar, "b")?;
    let screen = harness.wait_for_text(sidebar, "the Bury's line", |screen| {
        screen.contains("u to undo")
    })?;
    ensure!(
        !screen.contains("Delete the worktree \"alpha-old\"? Yes / No"),
        "no removal may be offered while the Spell's creation runs:\n{screen}"
    );

    // Released: the creation lands in alpha (the frozen project), never in beta.
    release(&gate)?;
    wait_footer(
        &harness,
        sidebar,
        "the Spell's end",
        per_words("Spell 'Ctx' finished", "script 'Ctx' finished"),
    )?;
    ensure!(
        alpha.worktrees()?.contains(&alpha.sibling("frozen")) && alpha.has_branch("frozen")?,
        "the worktree is alpha's"
    );
    ensure!(
        beta.worktrees()? == [beta.repo.clone()] && !beta.has_branch("frozen")?,
        "beta, where the selection went, gained nothing"
    );
    ensure!(w.join("later").exists(), "the later Step ran once settled");
    ensure!(old.is_dir(), "the Buried agent's worktree was not removed");
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j58_quit_while_the_creation_is_held_stops_git_and_runs_nothing_later() -> Result<()> {
    // S1-A6 (G19): `ctrl+c` while a creation's hook is held stops git's group — reaped,
    // never released — and no later Step starts; the cockpit's pane ends.
    let shims = witness()?;
    recording_git(shims.path(), &shims.path().join("git.log"))?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let project = Project::new(&harness, "j58-quit")?;
    let seen = witness()?;
    let w = seen.path();
    let gate = w.join("gate");
    fifo(&gate)?;
    let hook_body = w.join("hook-body.sh");
    script(
        &hook_body,
        &format!(
            "touch '{started}'\nread line < '{gate}'\ntouch '{after}'",
            started = text(&w.join("hook-started")),
            gate = text(&gate),
            after = text(&w.join("hook-after")),
        ),
    )?;
    project.hook(&format!("exec '{}'", text(&hook_body)))?;
    spell_file(
        &harness,
        "quit.toml",
        &format!(
            "version = 1\nname = \"Quit\"\n\n\
             [[steps]]\nkind = \"worktree.add\"\nrepo = \"{repo}\"\nname = \"quit\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {later}\"\n",
            repo = text(&project.repo),
            later = text(&w.join("later")),
        ),
    )?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    begin(&harness, sidebar, "quit.toml")?;
    harness.wait_for("the hook to be held", |_| {
        Ok(w.join("hook-started").exists().then_some(()))
    })?;
    close_spellbook(&harness, sidebar)?;
    harness.send(sidebar, "\x03")?;
    harness.wait_for("the cockpit's pane to end", |h| {
        Ok((!listed(h)?.iter().any(|pane| pane.pane == sidebar)).then_some(()))
    })?;
    harness.wait_for("the hook's group to be gone", |h| {
        Ok(h.processes_matching(&text(&hook_body))?
            .is_empty()
            .then_some(()))
    })?;
    ensure!(
        !w.join("hook-after").exists(),
        "the hook was stopped, not released"
    );
    ensure!(
        !w.join("later").exists(),
        "no later Step ran after the quit"
    );
    Ok(())
}

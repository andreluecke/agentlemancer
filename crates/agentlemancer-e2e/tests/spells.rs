//! J15 production-wiring contract for a real sidebar in a private `WezTerm` mux.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::git_fixture::GitFixture;
use agentlemancer_e2e::{Harness, NEEDS_YOU, Placement, section_row};
use anyhow::{Context as _, Result};

/// The start refusal's lead when nothing is selected (`input.rs`'s `SummonNeedsFolder`): core owns
/// the sentence in both vocabularies with no lexicon entry, so each is spelled as it is there.
fn no_folder_selected() -> &'static str {
    match agentlemancer_e2e::run_words() {
        agentlemancer_core::lexicon::Words::Necromancer => "no Crypt is selected",
        agentlemancer_core::lexicon::Words::Plain => "no folder is selected",
    }
}

/// `Spell 'name'` as the footers write it in this run's words (`script 'name'` plain).
fn spell(name: &str) -> String {
    format!(
        "{} '{name}'",
        agentlemancer_core::lexicon::Term::Spell.display(agentlemancer_e2e::run_words())
    )
}

/// The Spellbook list's own key row — the one string on screen that means "the rows are showing".
///
/// Deliberately not the overlay title: `"Spellbook"` also appears inside the refusal
/// `Spell '…' changed or vanished before it could start — reopen the Spellbook to re-list it`, so
/// a title match would read a footer as an open list.
const SPELLBOOK_LIST_KEYS: &str = "enter choose  esc close";

/// The Spellbook transcript's own key row — the one string that means "a transcript is showing".
const SPELLBOOK_TRANSCRIPT_KEYS: &str = "esc back";

/// Sends one key as its own write, then waits until the sidebar shows what that key did.
///
/// **Every key in this journey is sent alone, with a state wait behind it**, and that is not
/// cosmetic. Measured live against this mux: `ESC` immediately followed by a printable byte is the
/// wire encoding of `Alt+<char>` — crossterm decodes `"\x1bS"` as one `Char('S')` carrying ALT,
/// never as two key events — and two `ESC` bytes in one write arrive as a **single** `Esc`. Both
/// silently swallow a layer this journey depends on, and both did: `"\x1bS\r"` once fired a real
/// Summon, and `"\x1b\x1b!"` never reached the notices overlay at all.
fn press(
    harness: &Harness,
    pane: u64,
    key: &str,
    what: &str,
    matches: impl FnMut(&str) -> bool,
) -> Result<()> {
    harness.send(pane, key)?;
    harness.wait_for_text(pane, what, matches)?;
    Ok(())
}

/// Opens the Spellbook and leaves it on its **list**.
///
/// `S` alone is not enough once any Spell has run: `SpellRuns::open_spellbook` re-projects the most
/// recently retained transcript over the freshly built list, so the overlay opens in transcript
/// mode and one `esc` is needed to peel back to the rows. Before the first run there is nothing to
/// project and the list is already showing, which is why the mode is *read* rather than assumed.
fn open_spellbook_list(harness: &Harness, pane: u64) -> Result<()> {
    press(harness, pane, "S", "the Spellbook to open", |text| {
        text.contains(SPELLBOOK_LIST_KEYS) || text.contains(SPELLBOOK_TRANSCRIPT_KEYS)
    })?;
    if harness.text(pane)?.contains(SPELLBOOK_TRANSCRIPT_KEYS) {
        press(
            harness,
            pane,
            "\x1b",
            "the retained transcript to peel back to the Spellbook list",
            |text| text.contains(SPELLBOOK_LIST_KEYS),
        )?;
    }
    Ok(())
}

/// Escapes all the way out of the Spellbook, whichever of its two modes is showing.
///
/// Escape is layered: from a transcript it peels back to the list, and only from the list does it
/// close. Reading which mode is up first is what keeps this from spending an `esc` that a running
/// Spell would have taken as a cancellation.
fn close_spellbook(harness: &Harness, pane: u64) -> Result<()> {
    let showing = harness.wait_for_text(pane, "the Spellbook to be showing", |text| {
        text.contains(SPELLBOOK_LIST_KEYS) || text.contains(SPELLBOOK_TRANSCRIPT_KEYS)
    })?;
    if showing.contains(SPELLBOOK_TRANSCRIPT_KEYS) {
        press(
            harness,
            pane,
            "\x1b",
            "the transcript to peel back to the Spellbook list",
            |text| text.contains(SPELLBOOK_LIST_KEYS),
        )?;
    }
    press(harness, pane, "\x1b", "the Spellbook to close", |text| {
        !text.contains(SPELLBOOK_LIST_KEYS) && !text.contains(SPELLBOOK_TRANSCRIPT_KEYS)
    })
}

#[test]
#[ignore = "J15 needs a real private WezTerm mux"]
#[expect(
    clippy::too_many_lines,
    reason = "one journey owns the ordered lifecycle of one real sidebar process"
)]
fn j15_spell_runs_without_blocking_the_sidebar_tick() -> Result<()> {
    let Some(harness) = Harness::start()? else {
        return Ok(());
    };
    let git_root = tempfile::tempdir().context("creating J15 git root")?;
    // OPERATOR EDIT (2026-09-04, second pass): the fixture root is RESOLVED before anything is
    // built in it. `tempfile::tempdir()` hands back the unresolved `/var/…` spelling on macOS,
    // while every process the mux starts reports its cwd as the resolved `/private/var/…` one — so
    // `write_transcript_in` wrote its transcript under one folder and the stub wrote its own under
    // the other, and `agentlemancer doctor` listed the same Session twice, once titled and once not.
    let git_root_path = fs::canonicalize(git_root.path()).context("resolving the J15 git root")?;
    let git = GitFixture::build(&git_root_path).context("building J15 linked worktree")?;
    let session = "spell-j15-session";
    harness.write_transcript_in(session, "spell concurrency witness", &git.worktree)?;
    harness.track(&[session])?;
    let agent = harness.start_fixture_in(Placement::NewTab, session, &git.worktree)?;
    // OPERATOR EDIT (2026-09-04, second pass): this was `hook_in(session, "Stop", Some(agent), …)`.
    // An out-of-pane `agentlemancer hook` can never carry a pane — the wave-17 controlling-terminal
    // guard nulls the inherited `$WEZTERM_PANE`, and the event file proves it: the stub's own
    // in-pane `SessionStart` reads `"pane":1` while the harness-run `Stop` reads `"pane":null`.
    // Worse, that paneless claim is the FRESHER one, so it took the Card's pane away and left it
    // `Dead · NoLiveProcess` for the whole journey — the `Waiting` and `Idle` steps below could
    // never have passed. Drive the stub inside its own pane, as J3 and every other
    // liveness-asserting journey does. J15 was the only caller that ever passed `Some(pane)`.
    harness.send_line(agent, "prompt spell concurrency witness")?;

    // OPERATOR EDIT (2026-09-04, second pass): the runtime witnesses moved OUT of the Spellbook's
    // own folder. Every file in it becomes a Spellbook row, so `ready`/`environment` — written by
    // the Spell while it runs — silently inserted themselves above `j15-spell` and shifted every
    // `j` count below: the list read `Summon / ! environment / j15-spell / ! ready`, and a cast
    // meant for `j15-spell` refused `environment` instead.
    let witness_root = tempfile::tempdir().context("creating J15 witness root")?;
    let witness = witness_root.path();
    let ready = witness.join("ready");
    let release = witness.join("release");
    let continue_output = witness.join("continue-output");
    let observed = witness.join("environment");
    let no_context_observed = witness.join("no-context-environment");
    harness.write_spell(
        "!no-context",
        &format!(
            "#!/bin/sh\n/usr/bin/env > '{}'\necho no-context-ok\n",
            no_context_observed.display()
        ),
    )?;
    let script = format!(
        "#!/bin/sh\nset -eu\nprintf 'stdout-line:\\033]0;stdout-owned\\007:\\342\\200\\256stdout-tail\\n'\nprintf '@gentle ask stdout-question\\n@gentle notice stdout-notice\\n@gentle summon stdout-folder\\n'\nprintf 'stderr-line:\\033]0;stderr-owned\\007:\\342\\200\\256stderr-tail\\n' >&2\nprintf '@gentle ask stderr-question\\n@gentle notice stderr-notice\\n@gentle summon stderr-folder\\n' >&2\nprintf '%s\\n%s\\n%s\\n%s\\n%s\\n%s\\n' \"$AGENTLEMANCER_SESSION_ID\" \"$AGENTLEMANCER_HARNESS\" \"$AGENTLEMANCER_FOLDER\" \"$AGENTLEMANCER_CRYPT\" \"$AGENTLEMANCER_CHAMBER\" \"$AGENTLEMANCER_REPO_ROOT\" > '{}'\ntouch '{}'\nwhile [ ! -f '{}' ]; do if [ -f '{}' ]; then echo after-refusal; rm '{}'; fi; sleep 0.05; done\nprintf '@gentle notice final-fragment' >&2\nexit 7\n",
        observed.display(),
        ready.display(),
        release.display(),
        continue_output.display(),
        continue_output.display(),
    );
    harness.write_spell("j15-spell", &script)?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let panes_before_cast = harness.panes()?.len();

    harness.send(sidebar, "s")?;
    harness.wait_for_text(
        sidebar,
        "ordinary Summon with no eligible selection",
        |text| {
            text.contains(no_folder_selected())
                && !text.contains("cc (claude-code)")
                && !text.contains("oc (opencode)")
        },
    )?;
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(
        sidebar,
        "the ordinary Summon refusal to be dismissed",
        |text| !text.contains(no_folder_selected()),
    )?;
    harness.send(sidebar, "S\r")?;
    harness.wait_for_text(
        sidebar,
        "Spellbook Summon with no eligible selection",
        |text| {
            text.contains(agentlemancer_core::lexicon::Term::Spellbook.display(harness.words()))
                && text.contains(no_folder_selected())
                && !text.contains("cc (claude-code)")
                && !text.contains("oc (opencode)")
        },
    )?;
    harness.send(sidebar, "\x1b")?;

    harness.send(sidebar, "S")?;
    harness.wait_for_text(sidebar, "the no-selection context Spell row", |text| {
        text.contains("!no-context")
    })?;
    harness.send(sidebar, "j\r")?;
    harness.wait_for_text(sidebar, "the no-selection Spell to complete", |text| {
        no_context_observed.exists()
            && text
                .lines()
                .next()
                .is_some_and(|title| title.contains("!no-context"))
            && text.contains("no-context-ok")
            && text.contains("done")
    })?;
    let no_context_environment = fs::read_to_string(&no_context_observed)
        .context("reading the no-selection Spell environment")?;
    for name in [
        "AGENTLEMANCER_SESSION_ID",
        "AGENTLEMANCER_HARNESS",
        "AGENTLEMANCER_FOLDER",
        "AGENTLEMANCER_CRYPT",
        "AGENTLEMANCER_CHAMBER",
        "AGENTLEMANCER_REPO_ROOT",
        "AGENTLEMANCER_PANE",
    ] {
        assert!(
            !no_context_environment
                .lines()
                .any(|line| line.starts_with(&format!("{name}="))),
            "the production Spellbook opening fabricated no-selection context: {name}"
        );
    }
    // OPERATOR EDIT: two Escapes in one send are one write, not two observed key events, and
    // ADR-0017's escape layering has a distinct state per layer. The live run settled only
    // transcript -> list and then timed out with the Spellbook still open. Peel one layer at a
    // time and wait on each — state, never timing.
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(
        sidebar,
        "transcript mode peeled back to the Spellbook list",
        |text| text.contains("!no-context") && !text.contains("no-context-ok"),
    )?;
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(
        sidebar,
        "the Spellbook closed to the bare sidebar",
        // The overlay's own chrome, never the Spell's name: D18 REQUIRES the bare sidebar footer
        // to retain the most recent completed outcome, so `!no-context` correctly stays on screen
        // after the Spellbook closes. An earlier operator version of this predicate waited for
        // that name to disappear, and no correct implementation could ever satisfy it.
        |text| {
            !text.contains(agentlemancer_core::lexicon::Term::Spellbook.display(harness.words()))
        },
    )?;
    fs::remove_file(harness.spells_dir().join("!no-context"))?;
    fs::remove_file(&no_context_observed)?;

    harness.select_first_crypt_header(sidebar)?;
    harness.send(sidebar, "s")?;
    // OPERATOR EDIT (close-out of run 4b26a80e, QA finding F45-J15-STALE-SUMMON-LABEL). This
    // journey asserted the literal "Claude Code" at six sites; that string is rendered NOWHERE.
    // `render.rs` builds each Summon row as `{prefix}{symbol} ({display_name})`, so the picker
    // draws `cc (claude-code)` / `oc (opencode)`. Four of the six were positive and could never
    // pass; the other two were negatives and were therefore VACUOUS — asserting the absence of a
    // string that never appears. The picker-only substring is used deliberately: a Card's heading
    // renders `<short-id> (claude-code)` and its line 2 draws the bare `cc` symbol, so neither
    // produces `cc (claude-code)` and the negatives are now real without becoming false.
    harness.wait_for_text(sidebar, "ordinary Summon from the selected Crypt", |text| {
        text.contains("cc (claude-code)")
            && text.contains("oc (opencode)")
            && text.contains(&git.repo.display().to_string())
    })?;
    // OPERATOR EDIT (2026-09-04): `\x1bS\r` in ONE write is `Alt+S` then `Enter` — the Escape
    // never arrives at all (same encoding as the `\x1bj` note further down). The ordinary Summon
    // picker was therefore still open, it swallowed the `Alt+S`, and the trailing `Enter`
    // SUMMONED: a real agent spawned into a split of the sidebar's own tab, halving it from 100
    // columns to 50. Two assertions were wrong because of it. The one immediately below was
    // VACUOUS — its `Enter` never reached a Spellbook, so the leftover *ordinary* Summon overlay
    // satisfied a predicate that names the Spellbook. And the chamber folder assertion further
    // down became unsatisfiable at any width this fixture can produce: `truncate` keeps the head
    // and drops the tail, and the tail is the only place `.../repo` and `.../worktree` differ.
    // Peel the layers and wait on each, exactly as this journey already does above at "the
    // ordinary Summon refusal to be dismissed".
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "the ordinary Summon picker to close", |text| {
        !text.contains("cc (claude-code)")
    })?;
    // OPERATOR EDIT (2026-09-04, second pass): `S` does not reopen the Spellbook on its *list*.
    // `SpellRuns::open_spellbook` re-projects the most recent retained transcript over
    // `from_snapshot`'s `mode: List`, so once `!no-context` has run every `S` lands in transcript
    // mode — where `Enter` is `SpellbookAction::Ignored`. The `\r` of the earlier `S\r` therefore
    // did nothing at all, and the `Summon: no Crypt is selected` line then on screen was the stale
    // flash from the two no-selection Summons above, never a fresh refusal. Peel first.
    press(
        &harness,
        sidebar,
        "S",
        "the Spellbook to reopen onto the retained transcript",
        |text| text.contains(SPELLBOOK_TRANSCRIPT_KEYS),
    )?;
    press(
        &harness,
        sidebar,
        "\x1b",
        "the retained transcript to peel back to the Spellbook list",
        |text| text.contains(SPELLBOOK_LIST_KEYS),
    )?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(
        sidebar,
        "Spellbook Summon from the selected Crypt",
        |text| {
            text.contains("cc (claude-code)")
                && text.contains("oc (opencode)")
                && text.contains(&git.repo.display().to_string())
        },
    )?;

    // OPERATOR EDIT (close-out of run 4b26a80e). `ESC` immediately followed by a printable
    // character IS the wire encoding of Alt+<char>: crossterm decodes "\x1bj" as Char('j') with
    // ALT, not as two key events, so the picker closed and the movement key was swallowed. Proven
    // twice — the frame was byte-identical across runs with the selection never leaving the Crypt
    // header. `S` survived the same encoding only because its handler ignores the modifier. Send
    // the layers separately and wait between them.
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "the Summon picker to close", |text| {
        !text.contains("cc (claude-code)")
    })?;
    // The chambered agent, Idle since its turn ended before agentlemancer started, is a quiet row under
    // its worktree row (`ADR-0031` "The list", `ADR-0035`): step down onto it from the repository's
    // header, every row's move confirmed.
    harness.step_to_next_tree_card(sidebar)?;
    harness.send(sidebar, "s")?;
    harness.wait_for_text(
        sidebar,
        "ordinary Summon from the selected chamber",
        |text| {
            text.contains("cc (claude-code)")
                && text.contains("oc (opencode)")
                && text.contains(&git.worktree.display().to_string())
        },
    )?;
    // OPERATOR EDIT (2026-09-04): the second site of the same `\x1bS\r` defect — see the note
    // at the first one. Unfixed, this fired its own real Summon into the chamber.
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(
        sidebar,
        "the ordinary chamber Summon picker to close",
        |text| !text.contains("cc (claude-code)"),
    )?;
    // The same transcript peel as the Crypt site above, for the same reason.
    press(
        &harness,
        sidebar,
        "S",
        "the Spellbook to reopen onto the retained transcript",
        |text| text.contains(SPELLBOOK_TRANSCRIPT_KEYS),
    )?;
    press(
        &harness,
        sidebar,
        "\x1b",
        "the retained transcript to peel back to the Spellbook list",
        |text| text.contains(SPELLBOOK_LIST_KEYS),
    )?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(
        sidebar,
        "Spellbook Summon from the selected chamber",
        |text| {
            text.contains("cc (claude-code)")
                && text.contains("oc (opencode)")
                && text.contains(&git.worktree.display().to_string())
        },
    )?;
    press(
        &harness,
        sidebar,
        "\x1b",
        "the chamber Summon picker to close",
        |text| !text.contains("cc (claude-code)"),
    )?;
    press(
        &harness,
        sidebar,
        "S",
        "the Spellbook to reopen onto the retained transcript",
        |text| text.contains(SPELLBOOK_TRANSCRIPT_KEYS),
    )?;
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "Spellbook with Summon and J15", |text| {
        text.contains("j15-spell")
            && text.contains(agentlemancer_core::lexicon::Term::Summon.display(harness.words()))
    })?;
    let git_link = git.worktree.join(".git");
    let hidden_git_link = git.worktree.join(".git-j15-hidden");
    fs::rename(&git_link, &hidden_git_link)
        .context("invalidating repository facts after Spellbook open")?;
    harness.send(sidebar, "j\r")?;
    harness.wait_for(
        "the Spell to be alive and writing through both streams",
        |harness| {
            if !ready.exists() {
                return Ok(None);
            }
            let text = harness.text(sidebar)?;
            Ok((text
                .lines()
                .next()
                .is_some_and(|title| title.contains("j15-spell"))
                && text.contains("stdout-tail")
                && text.contains("stderr-tail")
                && text.contains("@gentle ask stdout-question")
                && text.contains("@gentle notice stdout-notice")
                && text.contains("@gentle summon stdout-folder")
                && text.contains("@gentle ask stderr-question")
                && text.contains("@gentle notice stderr-notice")
                && text.contains("@gentle summon stderr-folder"))
            .then_some(()))
        },
    )?;
    assert_eq!(
        harness.panes()?.len(),
        panes_before_cast,
        "@gentle summon output must not create a pane in Arc 5a"
    );
    let hostile_render = harness.text(sidebar)?;
    assert!(hostile_render.contains("stdout-owned") && hostile_render.contains("stderr-owned"));
    assert!(!hostile_render.contains(['\u{1b}', '\u{7}', '\u{202e}']));
    let sidebar_title = harness.pane(sidebar)?.title;
    assert!(!sidebar_title.contains("stdout-owned"));
    assert!(!sidebar_title.contains("stderr-owned"));

    // OPERATOR EDIT (2026-09-04, second pass): `"\x1b\x1b!"` in one write is a single `Esc`
    // followed by `Alt+!`. It peeled the transcript to the list, left the Spellbook open, and the
    // `!` was never bound — the notices overlay was simply never reached.
    close_spellbook(&harness, sidebar)?;
    harness.send(sidebar, "!")?;
    harness.wait_for_text(sidebar, "Notices after command-shaped output", |text| {
        // OPERATOR EDIT (2026-09-04, second pass): the overlay's own title is the lowercase
        // `notices` (`draw_notices`). The capitalised spelling this asserted is rendered nowhere,
        // so it could never pass — the same class of defect as the `Claude Code` finding above.
        text.contains("notices")
    })?;
    let notices_after_output = harness.text(sidebar)?;
    assert!(!notices_after_output.contains("stdout-notice"));
    assert!(!notices_after_output.contains("stderr-notice"));
    press(
        &harness,
        sidebar,
        "\x1b",
        "the notices overlay to close",
        |text| !text.contains("notices"),
    )?;
    harness.send(sidebar, "S")?;
    harness.wait_for_text(
        sidebar,
        "ordinary command-shaped transcript restored",
        |text| {
            text.contains("@gentle ask stdout-question")
                && text.contains("@gentle summon stderr-folder")
        },
    )?;

    // Same Alt+<char> hazard as above: ESC, then the movement key, then Enter, each separately.
    press(
        &harness,
        sidebar,
        "\x1b",
        "the transcript to peel back to the Spellbook list",
        |text| text.contains(SPELLBOOK_LIST_KEYS),
    )?;
    harness.send(sidebar, "j")?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(
        sidebar,
        "one-at-a-time refusal naming the live Spell",
        |text| text.contains("j15-spell") && text.contains("already running"),
    )?;
    assert!(ready.exists() && !release.exists());
    fs::write(&continue_output, b"continue")?;
    close_spellbook(&harness, sidebar)?;
    harness.send(sidebar, "S")?;
    harness.wait_for_text(sidebar, "the unaffected run-owned transcript", |text| {
        text.contains("stdout-line")
            && text.contains("stderr-line")
            && text.contains("after-refusal")
    })?;

    close_spellbook(&harness, sidebar)?;
    harness.send(sidebar, "q")?;
    harness.wait_for_text(sidebar, "q refusal naming esc and the live Spell", |text| {
        text.contains("j15-spell") && text.contains("esc")
    })?;
    assert!(ready.exists() && !release.exists());
    press(
        &harness,
        sidebar,
        "S",
        "the Spellbook to reopen while the Spell is still running",
        |text| text.contains(SPELLBOOK_TRANSCRIPT_KEYS),
    )?;
    close_spellbook(&harness, sidebar)?;
    // OPERATOR EDIT (2026-09-04, second pass): an out-of-pane `agentlemancer hook` can never carry a
    // pane — the wave-17 controlling-terminal guard nulls the inherited `$WEZTERM_PANE` — and it
    // is *fresher* than the stub's own in-pane `SessionStart`, so it took the Card's pane away and
    // left it `Dead · NoLiveProcess` for the whole journey. Drive the stub inside its own pane,
    // exactly as J3 and every other liveness-asserting journey does.
    harness.send_line(agent, "permission")?;
    harness.wait_for_text(
        sidebar,
        "a tick rendered while the Spell still waits",
        |text| {
            ready.exists()
                && !release.exists()
                && section_row(
                    text,
                    NEEDS_YOU,
                    CardState::Waiting,
                    "spell concurrency witness",
                )
                .is_some()
                && text.contains("j15-spell")
        },
    )?;

    fs::write(&release, b"go").context("releasing J15 Spell")?;
    harness.send(sidebar, "S")?;
    harness.wait_for_text(sidebar, "the exact non-zero outcome", |text| {
        text.lines()
            .next()
            .is_some_and(|title| title.contains("j15-spell"))
            && text.contains('7')
            && text.contains("@gentle notice final-fragment")
    })?;
    let environment =
        fs::read_to_string(&observed).context("reading the Spell environment witness")?;
    let worktree = git.worktree.display().to_string();
    let repository = git.repo.display().to_string();
    assert_eq!(
        environment.lines().collect::<Vec<_>>(),
        [
            session,
            "claude-code",
            worktree.as_str(),
            repository.as_str(),
            worktree.as_str(),
            repository.as_str(),
        ]
    );
    fs::rename(&hidden_git_link, &git_link).context("restoring J15 linked-worktree metadata")?;

    let doctor = harness.run_agentlemancer(&["doctor"])?;
    assert!(
        doctor.contains(&format!(
            "== {} ==",
            agentlemancer_core::lexicon::Term::Spellbook.display(harness.words())
        )) && doctor.contains("j15-spell")
    );
    for witness in [&ready, &release, &continue_output, &observed] {
        if witness.exists() {
            fs::remove_file(witness).context("removing completed J15 runtime witness")?;
        }
    }

    harness.send(sidebar, "\x1b")?;
    harness.send(sidebar, "j")?;
    harness.wait_for_text(sidebar, "the snapshotted J15 Spell row selected", |text| {
        text.contains("j15-spell")
    })?;
    fs::remove_file(harness.spells_dir().join("j15-spell"))
        .context("removing the snapshotted Spell before Enter")?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the changed-before-spawn refusal", |text| {
        // Named, for the same reason as the two mutation refusals below: the bare word `changed`
        // can be supplied by an older Spell's own flash, and the row supplies the name.
        text.contains(&format!("{} changed", spell("j15-spell")))
    })?;
    close_spellbook(&harness, sidebar)?;
    harness.send(sidebar, "S")?;
    harness.wait_for_text(
        sidebar,
        "the completed transcript retained after refusal",
        |text| {
            text.lines()
                .next()
                .is_some_and(|title| title.contains("j15-spell"))
                && text.contains("stdout-line")
                && text.contains("stderr-line")
        },
    )?;

    close_spellbook(&harness, sidebar)?;
    let mode_marker = witness.join("mode-changed-child-ran");
    let mode_path = harness.write_spell(
        "mode-changed",
        &format!("#!/bin/sh\ntouch '{}'\n", mode_marker.display()),
    )?;
    open_spellbook_list(&harness, sidebar)?;
    harness.wait_for_text(sidebar, "the executable mutation fixture", |text| {
        text.contains("mode-changed")
    })?;
    let mut permissions = fs::metadata(&mode_path)?.permissions();
    permissions.set_mode(0o644);
    fs::set_permissions(&mode_path, permissions)?;
    harness.send(sidebar, "j\r")?;
    harness.wait_for_text(sidebar, "the executable-bit revalidation refusal", |text| {
        // OPERATOR EDIT (2026-09-04, second pass): this was
        // `text.contains("mode-changed") && text.contains("changed")`, which the LIST ROW
        // (`mode-changed`) plus the STALE footer (`Spell 'j15-spell' changed or vanished…`)
        // already satisfied — so it returned before agentlemancer had even read the keypress. The
        // journey then restored the executable bit, and the still-pending `enter` cast the Spell
        // for real: `Spell 'mode-changed': finished: done (exit 0)`. A vacuous predicate built a
        // genuine race, caught 40 lines below by an assertion that is not vacuous. The footer's
        // own quoting of the name is the only part of this frame that a refusal for THIS Spell
        // can produce.
        text.contains(&spell("mode-changed"))
    })?;
    assert!(!mode_marker.exists());
    let mut permissions = fs::metadata(&mode_path)?.permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&mode_path, permissions)?;
    close_spellbook(&harness, sidebar)?;

    let revalidation_checkpoint_marker = witness.join("a23-checkpoint-complete");
    harness.write_spell(
        "!a23-checkpoint",
        &format!(
            "#!/bin/sh\ntouch '{}'\necho a23-checkpoint-output\n",
            revalidation_checkpoint_marker.display()
        ),
    )?;
    open_spellbook_list(&harness, sidebar)?;
    harness.wait_for_text(sidebar, "the A23 checkpoint Spell row", |text| {
        text.contains("!a23-checkpoint")
    })?;
    harness.send(sidebar, "j\r")?;
    harness.wait_for(
        "the independent A23 Cast lifecycle to complete",
        |harness| {
            let text = harness.text(sidebar)?;
            Ok((revalidation_checkpoint_marker.exists()
                && text.contains("a23-checkpoint-output")
                && text.contains("done"))
            .then_some(()))
        },
    )?;
    assert!(
        !mode_marker.exists(),
        "a revalidation-refused target ran after it was restored executable and a later Cast completed"
    );
    close_spellbook(&harness, sidebar)?;
    fs::remove_file(&mode_path)?;
    fs::remove_file(harness.spells_dir().join("!a23-checkpoint"))?;
    fs::remove_file(revalidation_checkpoint_marker)?;

    let kind_marker = witness.join("kind-changed-child-ran");
    let kind_path = harness.write_spell(
        "kind-changed",
        &format!("#!/bin/sh\ntouch '{}'\n", kind_marker.display()),
    )?;
    open_spellbook_list(&harness, sidebar)?;
    harness.wait_for_text(sidebar, "the file-kind mutation fixture", |text| {
        text.contains("kind-changed")
    })?;
    fs::remove_file(&kind_path)?;
    fs::create_dir(&kind_path)?;
    harness.send(sidebar, "j\r")?;
    harness.wait_for_text(sidebar, "the regular-file revalidation refusal", |text| {
        // The same tightening as the executable-bit refusal above, and for the same measured
        // reason: the row `kind-changed` plus the flash still reading `Spell 'mode-changed'
        // changed or vanished…` satisfied the old `contains("kind-changed") &&
        // contains("changed")` before this keypress had been read at all.
        text.contains(&spell("kind-changed"))
    })?;
    assert!(!kind_marker.exists());
    close_spellbook(&harness, sidebar)?;
    harness.send(sidebar, "S")?;
    harness.wait_for_text(
        sidebar,
        "the completed transcript retained after both mutation refusals",
        // OPERATOR EDIT (2026-09-04, second pass): this asserted `j15-spell`'s own output. Only
        // ONE transcript is retained — the most recently completed run's — and `mode-changed`'s
        // refusal step above is preceded by the `!a23-checkpoint` cast, so what a refusal must
        // leave standing here is that run's transcript, not j15-spell's.
        |text| text.contains("a23-checkpoint-output"),
    )?;
    close_spellbook(&harness, sidebar)?;
    fs::remove_dir(&kind_path)?;

    let refused_marker = witness.join("refused-child-spawned");
    let refused_path = harness.spells_dir().join("refuse-me");
    fs::write(
        &refused_path,
        format!("#!/bin/sh\ntouch '{}'\nexit 0\n", refused_marker.display()),
    )?;
    open_spellbook_list(&harness, sidebar)?;
    harness.wait_for_text(sidebar, "the non-executable Spell row", |text| {
        text.contains("refuse-me")
    })?;
    let mut permissions = fs::metadata(&refused_path)?.permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&refused_path, permissions)?;
    harness.send(sidebar, "j\r")?;
    harness.wait_for_text(sidebar, "the snapshotted non-executable refusal", |text| {
        text.contains("refuse-me") && text.contains("chmod +x")
    })?;
    close_spellbook(&harness, sidebar)?;
    let checkpoint_marker = witness.join("refusal-checkpoint-complete");
    harness.write_spell(
        "refusal-checkpoint",
        &format!("#!/bin/sh\ntouch '{}'\n", checkpoint_marker.display()),
    )?;
    open_spellbook_list(&harness, sidebar)?;
    harness.wait_for_text(sidebar, "the independent checkpoint Spell row", |text| {
        text.contains("refusal-checkpoint")
    })?;
    harness.send(sidebar, "j\r")?;
    harness.wait_for("the later production spawn path to complete", |_| {
        Ok(checkpoint_marker.exists().then_some(()))
    })?;
    close_spellbook(&harness, sidebar)?;
    let processes = observer("ps")
        .args(["-A", "-o", "command="])
        .output()
        .context("listing processes after the production checkpoint")?;
    assert!(processes.status.success());
    assert!(
        !String::from_utf8_lossy(&processes.stdout).contains(&refused_path.display().to_string()),
        "a refused row reached the production spawn boundary"
    );
    assert!(
        !refused_marker.exists(),
        "a refused row ran child-side effects after later spawn work completed"
    );
    fs::remove_file(&refused_path)?;
    fs::remove_file(harness.spells_dir().join("refusal-checkpoint"))?;
    fs::remove_file(&checkpoint_marker)?;

    // Slice 2 (S2-A1, ADR-0010 amended): a `'` in an executable Spell's path no longer refuses
    // the spawn; the wrapper escapes it and the Spell runs through the real spawn path.
    let apostrophe_marker = witness.join("apostrophe-child-ran");
    let apostrophe = harness.write_spell(
        "!can't-cast",
        &format!("#!/bin/sh\ntouch '{}'\n", apostrophe_marker.display()),
    )?;
    open_spellbook_list(&harness, sidebar)?;
    harness.wait_for_text(sidebar, "the apostrophe-named production fixture", |text| {
        text.contains("!can't-cast")
    })?;
    harness.send(sidebar, "j\r")?;
    harness.wait_for(
        "the apostrophe-named Spell to run and its transcript to read done",
        |harness| {
            let text = harness.text(sidebar)?;
            Ok((apostrophe_marker.exists()
                && text.contains("!can't-cast")
                && text.contains("done"))
            .then_some(()))
        },
    )?;
    close_spellbook(&harness, sidebar)?;
    fs::remove_file(apostrophe)?;

    // The reservation is released after a refusal that still exists: a non-executable row.
    let second_refused_path = harness.spells_dir().join("refuse-again");
    let second_refused_marker = witness.join("refuse-again-child-spawned");
    fs::write(
        &second_refused_path,
        format!(
            "#!/bin/sh\ntouch '{}'\nexit 0\n",
            second_refused_marker.display()
        ),
    )?;
    open_spellbook_list(&harness, sidebar)?;
    harness.wait_for_text(sidebar, "the second non-executable Spell row", |text| {
        text.contains("refuse-again")
    })?;
    harness.send(sidebar, "j\r")?;
    harness.wait_for_text(sidebar, "the second non-executable refusal", |text| {
        text.contains("refuse-again") && text.contains("chmod +x")
    })?;
    assert!(!second_refused_marker.exists());
    close_spellbook(&harness, sidebar)?;
    harness.send(sidebar, "S")?;
    harness.wait_for_text(
        sidebar,
        "the prior completed transcript after a refusal",
        // The most recently completed run is the apostrophe-named Spell's; a refusal replaces
        // nothing.
        |text| {
            text.lines()
                .next()
                .is_some_and(|title| title.contains("!can't-cast"))
        },
    )?;
    close_spellbook(&harness, sidebar)?;
    fs::remove_file(second_refused_path)?;

    let later_marker = witness.join("post-reservation-later-complete");
    harness.write_spell(
        "!later-success",
        &format!(
            "#!/bin/sh\ntouch '{}'\necho later-success\n",
            later_marker.display()
        ),
    )?;
    open_spellbook_list(&harness, sidebar)?;
    harness.wait_for_text(
        sidebar,
        "the later Cast after reservation release",
        |text| text.contains("!later-success"),
    )?;
    harness.send(sidebar, "j\r")?;
    harness.wait_for(
        "the later Cast to complete through production wiring",
        |harness| {
            let text = harness.text(sidebar)?;
            Ok(
                (later_marker.exists() && text.contains("later-success") && text.contains("done"))
                    .then_some(()),
            )
        },
    )?;
    close_spellbook(&harness, sidebar)?;
    fs::remove_file(harness.spells_dir().join("!later-success"))?;
    fs::remove_file(later_marker)?;

    press(
        &harness,
        sidebar,
        "\x1b",
        "the sidebar to be bare before the cancellation fixture",
        |text| !text.contains(SPELLBOOK_LIST_KEYS) && !text.contains(SPELLBOOK_TRANSCRIPT_KEYS),
    )?;
    let cancel_ready = witness.join("cancel-ready");
    let cancel_release = witness.join("cancel-release");
    let cancel_holder_gone = witness.join("cancel-holder-gone");
    #[cfg(target_os = "macos")]
    let escaped_holder = format!(
        "perl -MPOSIX -e 'POSIX::setsid(); open(R, q(>), q({})); print R q(ready); close(R); while (!-e q({})) {{ select undef, undef, undef, 0.01 }} open(G, q(>), q({})); print G q(gone); close(G)' &",
        cancel_ready.display(),
        cancel_release.display(),
        cancel_holder_gone.display(),
    );
    #[cfg(target_os = "linux")]
    let escaped_holder = format!(
        "setsid /bin/sh -c \"touch '{}'; while [ ! -e '{}' ]; do :; done; touch '{}'\" &",
        cancel_ready.display(),
        cancel_release.display(),
        cancel_holder_gone.display(),
    );
    let cancel_spell = format!("#!/bin/sh\n{escaped_holder}\nwait\n");
    harness.write_spell("cancel-me", &cancel_spell)?;
    open_spellbook_list(&harness, sidebar)?;
    // No state wait between `j` and `enter`, and there cannot be one: the Spellbook list draws its
    // selection as a background tint and bold only (`draw_list`), never a text marker, so
    // `wezterm cli get-text` cannot see which row is selected. Row order is the contract instead —
    // `Summon` is structurally row zero and this is the only Spell in the folder, so one `j` lands
    // on it. Neither byte here is `ESC`, so the two cannot decode as one `Alt+<char>`.
    harness.send(sidebar, "j\r")?;
    harness.wait_for("the cancellable Spell to start", |_| {
        Ok(cancel_ready.exists().then_some(()))
    })?;
    // Three separate Escapes, and only the third is the cancellation: the first peels the
    // transcript back to the list, the second closes the Spellbook, and only then does a
    // bare-sidebar `esc` reach `SpellRuns::sidebar_action` as `CancelRunning`.
    close_spellbook(&harness, sidebar)?;
    harness.send(sidebar, "\x1b")?;
    harness.send_line(agent, "prompt spell concurrency witness")?;
    harness.wait_for_text(
        sidebar,
        "a sidebar tick during the escaped holder's terminal drain",
        // Arc 14 (A1/A2): the witness turn ends after agentlemancer started, headless, so it reads
        // Done — a row of Needs you (`ADR-0035`); the tick that shows it is the evidence this
        // wait is for.
        |text| {
            section_row(
                text,
                NEEDS_YOU,
                CardState::Done,
                "spell concurrency witness",
            )
            .is_some()
                && !text.contains("incomplete")
        },
    )?;
    fs::write(&cancel_release, b"go")?;
    harness.wait_for("the escaped holder to release its pipes", |_| {
        Ok(cancel_holder_gone.exists().then_some(()))
    })?;
    harness.wait_for_text(sidebar, "esc cancellation outcome", |text| {
        // OPERATOR EDIT (2026-09-04, second pass): this was
        // `text.contains("cancel-me") && text.contains("cancel")`, and the second half is implied
        // by the first — `cancel-me` contains `cancel`. It was therefore satisfied by the RUNNING
        // footer (`Spell 'cancel-me' is running`), so the journey walked on while the Spell was
        // still alive and the next Cast was refused `already running — only one Spell runs at a
        // time`. Measured live. Only the completed footer spells the outcome with a colon.
        text.contains(&format!("{}: cancelled", spell("cancel-me")))
    })?;

    fs::remove_file(harness.spells_dir().join("cancel-me"))?;
    fs::remove_file(&cancel_ready)?;
    fs::remove_file(&cancel_release)?;
    fs::remove_file(&cancel_holder_gone)?;

    let claude_home = harness.claude_home();
    let home = claude_home
        .parent()
        .context("the isolated Claude home must be below the isolated HOME")?;
    // OPERATOR EDIT (2026-09-04, second pass): this wrote `~/.zshrc`, which a Spell never reads.
    // `login_shell::compose_with_boundary` composes a Spell as `zsh -l -c` — **no `-i`**, unlike
    // the agent-harness spawns of ADR-0010 — and a non-interactive login zsh sources `.zshenv`,
    // `.zprofile` and `.zlogin`, never `.zshrc`. Both startup boundaries were therefore seen and
    // the outcome honestly read `started`; `~/.zprofile` is the file that actually runs.
    let login_shell_profile = home.join(".zprofile");
    fs::write(&login_shell_profile, "exec 1>&-\n")
        .context("closing stdout before one startup boundary")?;
    harness.write_spell("one-boundary", "#!/bin/sh\nexit 23\n")?;
    open_spellbook_list(&harness, sidebar)?;
    // No state wait between `j` and `enter`, and there cannot be one: the Spellbook list draws its
    // selection as a background tint and bold only (`draw_list`), never a text marker, so
    // `wezterm cli get-text` cannot see which row is selected. Row order is the contract instead —
    // `Summon` is structurally row zero and this is the only Spell in the folder, so one `j` lands
    // on it. Neither byte here is `ESC`, so the two cannot decode as one `Alt+<char>`.
    harness.send(sidebar, "j\r")?;
    harness.wait_for_text(
        sidebar,
        "the shell-owned outcome for a run missing one startup boundary",
        |text| {
            text.lines()
                .next()
                .is_some_and(|title| title.contains("one-boundary"))
                && text.contains("never started")
                && text.contains("23")
        },
    )?;
    close_spellbook(&harness, sidebar)?;
    fs::remove_file(&login_shell_profile)?;
    fs::remove_file(harness.spells_dir().join("one-boundary"))?;

    let incomplete_ready = witness.join("incomplete-ready");
    let incomplete_release = witness.join("incomplete-release");
    #[cfg(target_os = "macos")]
    let escaped_incomplete_holder = format!(
        "perl -MPOSIX -e 'POSIX::setsid(); open(R, q(>), q({})); print R q(ready); close(R); while (!-e q({})) {{ select undef, undef, undef, 0.01 }}' &",
        incomplete_ready.display(),
        incomplete_release.display(),
    );
    #[cfg(target_os = "linux")]
    let escaped_incomplete_holder = format!(
        "setsid /bin/sh -c \"touch '{}'; while [ ! -e '{}' ]; do :; done\" &",
        incomplete_ready.display(),
        incomplete_release.display(),
    );
    harness.write_spell(
        "incomplete-exit",
        &format!(
            "#!/bin/sh\n{escaped_incomplete_holder}\nwhile [ ! -e '{}' ]; do :; done\nexit 29\n",
            incomplete_ready.display(),
        ),
    )?;
    open_spellbook_list(&harness, sidebar)?;
    // No state wait between `j` and `enter`, and there cannot be one: the Spellbook list draws its
    // selection as a background tint and bold only (`draw_list`), never a text marker, so
    // `wezterm cli get-text` cannot see which row is selected. Row order is the contract instead —
    // `Summon` is structurally row zero and this is the only Spell in the folder, so one `j` lands
    // on it. Neither byte here is `ESC`, so the two cannot decode as one `Alt+<char>`.
    harness.send(sidebar, "j\r")?;
    harness.wait_for(
        "the escaped incomplete-output holder to publish readiness",
        |_| Ok(incomplete_ready.exists().then_some(())),
    )?;
    harness.wait_for_text(
        sidebar,
        "the shell-owned visibly-incomplete outcome retaining its exit status",
        |text| {
            text.lines()
                .next()
                .is_some_and(|title| title.contains("incomplete-exit"))
                && text.contains("29")
                && text.contains("incomplete")
                && !text.contains("never started")
        },
    )?;
    fs::write(&incomplete_release, b"release")?;
    close_spellbook(&harness, sidebar)?;
    fs::remove_file(harness.spells_dir().join("incomplete-exit"))?;
    fs::remove_file(&incomplete_ready)?;
    fs::remove_file(&incomplete_release)?;

    let shutdown_ready = witness.join("shutdown-ready");
    let shutdown_release = witness.join("shutdown-release");
    let shutdown_pid = witness.join("shutdown-descendant-pid");
    let shutdown_marker = witness.join("shutdown-descendant-survived");
    let shutdown_spell = format!(
        "#!/bin/sh\n(while [ ! -e '{}' ]; do :; done; touch '{}') &\nprintf '%s\\n' \"$!\" > '{}'\ntouch '{}'\nwait\n",
        shutdown_release.display(),
        shutdown_marker.display(),
        shutdown_pid.display(),
        shutdown_ready.display(),
    );
    harness.write_spell("shutdown-me", &shutdown_spell)?;
    open_spellbook_list(&harness, sidebar)?;
    // No state wait between `j` and `enter`, and there cannot be one: the Spellbook list draws its
    // selection as a background tint and bold only (`draw_list`), never a text marker, so
    // `wezterm cli get-text` cannot see which row is selected. Row order is the contract instead —
    // `Summon` is structurally row zero and this is the only Spell in the folder, so one `j` lands
    // on it. Neither byte here is `ESC`, so the two cannot decode as one `Alt+<char>`.
    harness.send(sidebar, "j\r")?;
    harness.wait_for("the shutdown Spell and descendant to start", |_| {
        Ok((shutdown_ready.exists() && shutdown_pid.exists()).then_some(()))
    })?;
    harness.send(sidebar, "\x03")?;
    harness.wait_for("ctrl+c to close the real sidebar pane", |harness| {
        Ok(harness.pane(sidebar).is_err().then_some(()))
    })?;
    fs::write(&shutdown_release, b"go")?;
    let pid = fs::read_to_string(&shutdown_pid)?;
    let pid = pid.trim().to_owned();
    // Deciding "the descendant is gone" from the outside needs more care than `kill -0`, which
    // answers "is there a process table entry" rather than "can this still run". A killed orphan
    // reparents to PID 1 and stays a zombie until something reaps it; in the Docker e2e gate PID 1
    // is `cargo test`, which reaps nothing. `kill -0` then succeeds forever on a corpse, so the
    // old observer -- `while kill -0 "$1" && [ ! -e "$2" ]; do :; done` -- waited for a death that
    // had already happened, spinning a full core with no deadline. It never failed; it hung, which
    // is strictly worse, because a hang cannot be read as a verdict.
    //
    // Ask what the assertion actually cares about: did the descendant get to write its marker
    // before it was killed? A zombie cannot write anything, so it counts as gone. `ps` reports the
    // state on both Linux and macOS and prints `Z` for the corpse; an absent process prints
    // nothing at all. This runs on `wait_for`, so it is bounded by the harness budget and reports
    // the mux's state if neither outcome arrives.
    let survived = harness.wait_for("the released shutdown descendant to settle", |_| {
        if shutdown_marker.exists() {
            return Ok(Some(true));
        }
        Ok((!descendant_can_still_run(&pid)?).then_some(false))
    })?;
    assert!(
        !survived,
        "the shutdown descendant outlived the sidebar and wrote its marker"
    );
    assert!(!shutdown_marker.exists());
    Ok(())
}

/// A live child can still run; an exited-but-unreaped one cannot, however loudly `kill -0` agrees
/// that it exists.
///
/// This is the only test in this file that does not need a mux, and it is deliberately not
/// `#[ignore]`d: it pins the distinction J15 hung on for want of, so it must run in the ordinary
/// gate rather than only in the Docker one. Building a real zombie is portable -- `Child` does not
/// reap on drop, so a child that has exited and not been waited on is exactly the corpse the e2e
/// container accumulates.
#[test]
fn an_exited_but_unreaped_child_cannot_still_run() -> Result<()> {
    let mut alive = observer("/bin/sh")
        .args(["-c", "sleep 30"])
        .spawn()
        .context("spawning a live child")?;
    let alive_pid = alive.id().to_string();
    assert!(
        descendant_can_still_run(&alive_pid)?,
        "a sleeping child must read as able to run"
    );

    let mut exited = observer("/bin/sh")
        .args(["-c", "exit 0"])
        .spawn()
        .context("spawning a child that exits at once")?;
    let zombie_pid = exited.id().to_string();
    // Not `wait`ed on, so it stays a corpse. Poll rather than sleep a fixed span: the exit is
    // asynchronous, and a fixed sleep would either be flaky or slower than it needs to be.
    let deadline = Instant::now() + Duration::from_secs(10);
    while descendant_can_still_run(&zombie_pid)? {
        assert!(
            Instant::now() < deadline,
            "the child never exited, so the zombie case was never reached"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !descendant_can_still_run(&zombie_pid)?,
        "an exited, unreaped child must not read as able to run"
    );

    // A pid no process can hold reads the same way, via empty output rather than a `Z` state.
    assert!(!descendant_can_still_run("999999")?);

    alive.kill().context("killing the live child")?;
    alive.wait().context("reaping the live child")?;
    exited.wait().context("reaping the exited child")?;
    Ok(())
}

/// Whether `pid` names a process that could still write the survival marker.
///
/// A zombie cannot: it has already exited and only its exit status is left. That distinction is
/// the whole point here, because `kill -0` cannot make it and the e2e container has no reaper.
/// A helper process this file starts outside the harness (`ps`, a throwaway `/bin/sh`): a cleared
/// environment with only `PATH`, so nothing the test process inherited — HOME, the XDG roots,
/// `PI_CODING_AGENT_DIR`, git configuration — reaches it (slice7-r5 F-1).
fn observer(program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default());
    command
}

fn descendant_can_still_run(pid: &str) -> Result<bool> {
    let observation = observer("ps")
        .args(["-o", "state=", "-p", pid])
        .output()
        .context("asking ps for the shutdown descendant's state")?;
    let state = String::from_utf8_lossy(&observation.stdout);
    let state = state.trim();
    // Empty: no such process. `Z`: a corpse awaiting a reaper. Neither can run again.
    Ok(!state.is_empty() && !state.starts_with('Z'))
}

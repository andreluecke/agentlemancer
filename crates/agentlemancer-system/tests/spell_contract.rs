//! Protected acceptance contract for Spell discovery and process ownership.
#![expect(clippy::unwrap_used, reason = "acceptance fixtures fail immediately")]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use agentlemancer_core::lexicon::Words;
use agentlemancer_core::spell::*;
use agentlemancer_system::spell::*;

/// Writes `body` as an executable through `agentlemancer_testkit`'s one writer: the 22 parallel
/// tests of this binary fork constantly, and a fork holding a write descriptor of a fresh Spell
/// would make its exec fail with `ETXTBSY`.
fn executable(path: &Path, body: &str) {
    agentlemancer_testkit::write_executable(path, body).unwrap();
}

/// How long a test sleeps between two checks of a condition it waits for.
const POLL: Duration = Duration::from_millis(5);

/// Polls `ready` every [`POLL`] until it holds; fails with `what` after five seconds.
fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(POLL);
    }
}

/// A shell fragment that waits until `gate` exists, checking every 10 ms, and makes its shell
/// `exit 3` after ten seconds without it, so a fixture whose gate never opens ends with a status
/// the test can tell from a release, never spinning a core and never hanging.
fn shell_wait_for(gate: &Path) -> String {
    format!(
        "i=0; while [ ! -e '{}' ]; do [ \"$i\" -lt 1000 ] || exit 3; sleep 0.01; i=$((i + 1)); done",
        gate.display()
    )
}

struct Entropy(Vec<io::Result<[u8; 16]>>);
impl EntropySource for Entropy {
    fn nonce(&mut self) -> io::Result<[u8; 16]> {
        self.0.remove(0)
    }
}

/// The roots a Spell's login shell and child read their startup files and state from, all inside the
/// request's own temp folder: production spawns without `env_clear` (the legacy environment semantics are
/// unchanged), so a fixture that left them out would run `/bin/zsh -l` against the caller's real `HOME`,
/// `XDG_*` roots, Claude Code and omp state (the hermeticity rule).
/// A test that wants a startup file sets `ZDOTDIR` itself, after this.
fn sealed_roots(spells_dir: &Path) -> BTreeMap<OsString, OsString> {
    let root = spells_dir.join(".sealed-roots");
    [
        ("HOME", root.clone()),
        ("ZDOTDIR", root.join("zdotdir")),
        ("XDG_CONFIG_HOME", root.join("xdg-config")),
        ("XDG_DATA_HOME", root.join("xdg-data")),
        ("XDG_STATE_HOME", root.join("xdg-state")),
        ("XDG_CACHE_HOME", root.join("xdg-cache")),
        ("XDG_RUNTIME_DIR", root.join("xdg-runtime")),
        ("PI_CODING_AGENT_DIR", root.join("omp-agent")),
        ("CLAUDE_CONFIG_DIR", root.join("claude")),
    ]
    .into_iter()
    .map(|(key, value)| (OsString::from(key), value.into_os_string()))
    .collect()
}

fn request(path: PathBuf, generation: u64) -> SpawnSpell {
    let spells_dir = path.parent().unwrap().to_path_buf();
    SpawnSpell {
        name: SpellName::from_file_name(path.file_name().unwrap(), Words::Necromancer),
        inherited: sealed_roots(&spells_dir),
        spells_dir,
        path,
        environment: environment(&SpellContext::default(), None),
        generation,
    }
}

fn cast_request(path: PathBuf) -> CastSpell {
    let spells_dir = path.parent().unwrap().to_path_buf();
    CastSpell {
        name: SpellName::from_file_name(path.file_name().unwrap(), Words::Necromancer),
        inherited: sealed_roots(&spells_dir),
        spells_dir,
        path,
        environment: environment(&SpellContext::default(), None),
    }
}

fn collect_terminal(running: &mut RunningSpell) -> (Vec<OutputLine>, SpellTerminal) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut chunks = Vec::new();
    loop {
        let poll = running.poll();
        chunks.extend(poll.lines);
        if let Some(terminal) = poll.terminal {
            return (chunks, terminal);
        }
        assert!(Instant::now() < deadline, "fixture child did not terminate");
        std::thread::sleep(POLL);
    }
}

fn decoded(lines: &[OutputLine]) -> Vec<TranscriptLine> {
    lines.iter().map(|output| output.line.clone()).collect()
}

/// OPERATOR EDIT (the operator's `-l -c` ruling): a Spell's login shell is NOT interactive,
/// so `.zprofile` is sourced and `.zshrc` is not. The absence is the half that fails if anyone
/// restores `-i` on the Spell path.
fn assert_login_shell_rc_attribution(lines: &[TranscriptLine]) {
    let cases = [
        ("rc-out", true),
        ("rc-err", true),
        ("rc2-out", false),
        ("rc2-err", false),
    ];
    for (needle, want) in cases {
        let seen = lines.iter().any(|line| {
            line.text.contains(needle)
                && line.attribution == SpellAttribution::LoginShellDiagnostics
        });
        assert_eq!(seen, want, "login-shell diagnostics for {needle}");
    }
}

fn discover_fs(folder: &Path, words: Words) -> SpellbookSnapshot {
    discover(folder, words, &mut FilesystemSpellDirectory)
}

fn transcript_line(text: &str) -> TranscriptLine {
    TranscriptLine {
        stream: SpellStream::Stdout,
        attribution: SpellAttribution::Spell,
        text: text.into(),
        incomplete: false,
    }
}

#[test]
fn a1_and_a41_discovery_follows_symlinks_and_preserves_castable_and_refused_rows() {
    let temp = tempfile::tempdir().unwrap();
    let targets = tempfile::tempdir().unwrap();
    executable(&temp.path().join("castable"), "#!/bin/sh\nexit 0\n");
    fs::write(temp.path().join("needs-mode"), "#!/bin/sh\n").unwrap();
    fs::create_dir(temp.path().join("nested")).unwrap();
    executable(&temp.path().join("nested/hidden"), "#!/bin/sh\n");
    executable(
        &temp.path().join("hostile\u{1b}\u{202e}name"),
        "#!/bin/sh\n",
    );
    let symlink_target = targets.path().join("target");
    executable(&symlink_target, "#!/bin/sh\nexit 0\n");
    std::os::unix::fs::symlink(&symlink_target, temp.path().join("linked-spell")).unwrap();
    std::os::unix::fs::symlink(
        temp.path().join("nested"),
        temp.path().join("linked-directory"),
    )
    .unwrap();
    std::os::unix::fs::symlink("missing", temp.path().join("broken-link")).unwrap();
    let SpellbookSnapshot::Present { entries, .. } = discover_fs(temp.path(), Words::Necromancer)
    else {
        panic!()
    };
    assert_eq!(
        entries.len(),
        6,
        "a directory is neither recursed nor drawn"
    );
    assert!(
        entries
            .iter()
            .any(|entry| entry.id.as_path().ends_with("castable") && entry.castable)
    );
    let mode = entries
        .iter()
        .find(|entry| entry.id.as_path().ends_with("needs-mode"))
        .unwrap();
    assert!(!mode.castable);
    assert!(matches!(
        mode.refusal,
        Some(SpellRefusal::NotExecutable { .. })
    ));
    assert!(
        mode.refusal
            .as_ref()
            .unwrap()
            .full_in(Words::Necromancer)
            .contains("chmod +x")
    );
    assert!(
        entries
            .iter()
            .all(|entry| !entry.name.as_str().contains(['\u{1b}', '\u{202e}']))
    );
    let linked_spell = entries
        .iter()
        .find(|entry| entry.id.as_path().ends_with("linked-spell"))
        .unwrap();
    assert!(linked_spell.castable);
    assert!(linked_spell.refusal.is_none());
    let linked_directory = entries
        .iter()
        .find(|entry| entry.id.as_path().ends_with("linked-directory"))
        .unwrap_or_else(|| panic!("linked-directory silently disappeared"));
    assert!(!linked_directory.castable);
    assert!(matches!(
        linked_directory.refusal,
        Some(SpellRefusal::NotRegularFile { .. })
    ));
    let broken_link = entries
        .iter()
        .find(|entry| entry.id.as_path().ends_with("broken-link"))
        .unwrap_or_else(|| panic!("broken-link silently disappeared"));
    assert!(!broken_link.castable);
    assert!(matches!(
        broken_link.refusal,
        Some(SpellRefusal::EntryUninspectable { .. })
    ));
}

#[test]
fn a2_absent_unreadable_and_uninspectable_are_three_distinct_results() {
    let temp = tempfile::tempdir().unwrap();
    assert!(matches!(
        discover_fs(&temp.path().join("absent"), Words::Plain),
        SpellbookSnapshot::Absent { .. }
    ));
    let not_a_directory = temp.path().join("exists-but-unopenable-as-directory");
    fs::write(&not_a_directory, b"x").unwrap();
    let refused = discover_fs(&not_a_directory, Words::Plain);
    assert!(matches!(
        refused,
        SpellbookSnapshot::Refused(SpellRefusal::SpellbookUnreadable { .. })
    ));
    let report = doctor_section(&refused, Words::Plain);
    assert!(report.contains("== Scripts ==") && report.contains("exists-but-unopenable"));
    let folder = temp.path().join("entry-error");
    fs::create_dir(&folder).unwrap();
    std::os::unix::fs::symlink("loop", folder.join("loop")).unwrap();
    let SpellbookSnapshot::Present { entries, .. } = discover_fs(&folder, Words::Plain) else {
        panic!()
    };
    assert!(matches!(
        entries[0].refusal,
        Some(SpellRefusal::EntryUninspectable { .. })
    ));
}

#[test]
fn a9_spawn_applies_closed_environment_edit_to_its_real_child() {
    // The eight context names are removed, with no selection setting any of them.
    const CONTEXT_NAMES: [&str; 8] = [
        "AGENTLEMANCER_SESSION_ID",
        "AGENTLEMANCER_HARNESS",
        "AGENTLEMANCER_FOLDER",
        "AGENTLEMANCER_CRYPT",
        "AGENTLEMANCER_CHAMBER",
        "AGENTLEMANCER_REPO_ROOT",
        "AGENTLEMANCER_PANE",
        "AGENTLEMANCER_INPUT",
    ];
    const BEGIN: &str = "__AGENTLEMANCER_A9_ENV_BEGIN__";
    const END: &str = "__AGENTLEMANCER_A9_ENV_END__";

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("print-environment");
    executable(
        &path,
        &format!("#!/bin/sh\nprintf '%s\\n' '{BEGIN}'\n/usr/bin/env\nprintf '%s\\n' '{END}'\n"),
    );
    let mut spawn_request = request(path, 1);
    for key in CONTEXT_NAMES {
        spawn_request.inherited.insert(key.into(), "stale".into());
    }
    for (key, value) in [
        ("AGENTLEMANCER_CONFIG_DIR", "/isolated/config"),
        ("AGENTLEMANCER_DATA_DIR", "/isolated/data"),
    ] {
        spawn_request.inherited.insert(key.into(), value.into());
    }

    let SpawnedSpell { mut running, .. } =
        spawn(spawn_request, &mut Entropy(vec![Ok([17; 16])])).unwrap();
    let (output, terminal) = collect_terminal(&mut running);
    assert_eq!(terminal.cause, TerminalCause::Exit(0));
    let spell_lines: Vec<_> = decoded(&output)
        .into_iter()
        .filter(|line| line.attribution == SpellAttribution::Spell)
        .map(|line| line.text)
        .collect();
    let begin = spell_lines.iter().position(|line| line == BEGIN).unwrap();
    let end = spell_lines.iter().position(|line| line == END).unwrap();
    let child_environment = &spell_lines[begin + 1..end];

    for key in CONTEXT_NAMES {
        assert!(
            !child_environment
                .iter()
                .any(|line| line.starts_with(&format!("{key}="))),
            "{key} leaked"
        );
    }
    for kept in [
        "AGENTLEMANCER_CONFIG_DIR=/isolated/config",
        "AGENTLEMANCER_DATA_DIR=/isolated/data",
    ] {
        assert!(
            child_environment.iter().any(|line| line == kept),
            "{kept} is operational and never touched"
        );
    }
}

#[test]
fn a17_doctor_names_folder_every_entry_and_each_refusal_in_its_own_words() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("needs-mode"), "x").unwrap();
    let report = doctor_section(&discover_fs(temp.path(), Words::Plain), Words::Plain);
    assert!(report.contains("== Scripts =="));
    assert!(report.contains(&temp.path().display().to_string()));
    assert!(report.contains("needs-mode"));
    assert!(report.contains("chmod +x"));
}

#[test]
fn a45_doctor_renders_centrally_scrubbed_spellbook_diagnostics() {
    let hostile = "permission \u{1b}]0;owned\u{7} denied \u{202e} detail";
    let hostile_folder = PathBuf::from("/tmp/folder\u{1b}]0;folder-owned\u{7}\u{202e}/spells");
    let snapshot = SpellbookSnapshot::Refused(SpellRefusal::SpellbookUnreadable {
        folder: SpellFolder::from_untrusted(&hostile_folder),
        detail: DiagnosticDetail::from_untrusted(hostile),
    });
    let report = doctor_section(&snapshot, Words::Plain);
    assert!(report.contains("owned"));
    assert!(report.contains("folder-owned"));
    assert!(!report.contains(['\u{1b}', '\u{7}', '\u{202e}']));
}

#[test]
fn a44_production_launch_releases_every_post_reservation_no_child_path() {
    let temp = tempfile::tempdir().unwrap();
    let mut history = SpellHistory::new();
    let previous = history
        .reserve(SpellName::from_file_name("previous".as_ref(), Words::Plain))
        .unwrap();
    let previous = history.commit_spawn(previous);
    history
        .transcript_for(previous.generation())
        .unwrap()
        .push(previous.generation(), transcript_line("previous-output"));
    history.completed(
        previous,
        SpellOutcome {
            terminal: TerminalCause::Exit(0),
            startup: StartupClassification::Started,
            output: OutputCompleteness::Complete,
        },
    );

    let entropy_path = temp.path().join("entropy-failure");
    executable(&entropy_path, "#!/bin/sh\nexit 0\n");
    assert!(matches!(
        launch(
            &mut history,
            cast_request(entropy_path),
            &mut Entropy(vec![Err(io::Error::other("offline"))]),
        ),
        Err(SpellRefusal::EntropyUnavailable { .. })
    ));
    assert_eq!(
        history.transcript().unwrap().lines()[0].text,
        "previous-output"
    );

    // EDITED (Arc 22 slice 2, ADR-0010 amended 2026-11-12): a path holding a single quote is no longer a
    // no-child refusal — it is escaped and launches (`s2_a1_an_executable_spell_whose_path_holds_an_apostrophe_runs`).

    let vanished_dir = temp.path().join("vanished");
    fs::create_dir(&vanished_dir).unwrap();
    let spawn_failed_path = vanished_dir.join("spawn-failure");
    executable(&spawn_failed_path, "#!/bin/sh\nexit 0\n");
    let spawn_failed_request = cast_request(spawn_failed_path);
    fs::remove_dir_all(&vanished_dir).unwrap();
    assert!(matches!(
        launch(
            &mut history,
            spawn_failed_request,
            &mut Entropy(vec![Ok([22; 16])]),
        ),
        Err(SpellRefusal::SpawnFailed { .. })
    ));
    assert_eq!(
        history.transcript().unwrap().lines()[0].text,
        "previous-output"
    );

    let later = temp.path().join("later");
    executable(&later, "#!/bin/sh\necho later-output\n");
    let LaunchedSpell {
        committed,
        spawned: SpawnedSpell { mut running, .. },
    } = launch(
        &mut history,
        cast_request(later),
        &mut Entropy(vec![Ok([23; 16])]),
    )
    .unwrap();
    let (lines, terminal) = collect_terminal(&mut running);
    assert_eq!(terminal.cause, TerminalCause::Exit(0));
    assert!(
        decoded(&lines)
            .iter()
            .any(|line| line.text == "later-output")
    );
    history.completed(
        committed,
        complete_outcome(
            terminal.cause,
            terminal.output,
            terminal.stdout_boundary_seen,
            terminal.stderr_boundary_seen,
        ),
    );
}

#[test]
fn a23_revalidation_refuses_mutation_before_any_spawn() {
    fn snapshotted(temp: &tempfile::TempDir, name: &str) -> SpellEntry {
        let path = temp.path().join(name);
        executable(&path, "#!/bin/sh\nexit 0\n");
        let SpellbookSnapshot::Present { mut entries, .. } = discover_fs(temp.path(), Words::Plain)
        else {
            panic!()
        };
        entries.remove(
            entries
                .iter()
                .position(|entry| entry.id.as_path() == path)
                .unwrap(),
        )
    }

    let removed = tempfile::tempdir().unwrap();
    let removed_entry = snapshotted(&removed, "removed");
    fs::remove_file(removed_entry.id.as_path()).unwrap();

    let mode_changed = tempfile::tempdir().unwrap();
    let mode_entry = snapshotted(&mode_changed, "mode-changed");
    let mut permissions = fs::metadata(mode_entry.id.as_path()).unwrap().permissions();
    permissions.set_mode(0o644);
    fs::set_permissions(mode_entry.id.as_path(), permissions).unwrap();

    let became_directory = tempfile::tempdir().unwrap();
    let directory_entry = snapshotted(&became_directory, "became-directory");
    fs::remove_file(directory_entry.id.as_path()).unwrap();
    fs::create_dir(directory_entry.id.as_path()).unwrap();

    for entry in [&removed_entry, &mode_entry, &directory_entry] {
        assert!(matches!(
            revalidate(entry, Words::Plain),
            Err(SpellRefusal::ChangedBeforeSpawn { .. })
        ));
    }
}

#[test]
fn d17_spawned_spell_runs_with_the_spells_directory_as_its_working_directory() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("report-cwd");
    executable(&path, "#!/bin/sh\npwd\n");
    let SpawnedSpell { mut running, .. } =
        spawn(request(path, 1), &mut Entropy(vec![Ok([11; 16])])).unwrap();
    let (chunks, terminal) = collect_terminal(&mut running);
    assert_eq!(terminal.cause, TerminalCause::Exit(0));
    assert!(decoded(&chunks).iter().any(|line| {
        line.attribution == SpellAttribution::Spell && Path::new(&line.text) == temp.path()
    }));
}

#[test]
fn a24_shebangless_file_keeps_interpreter_diagnostics_and_real_status() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("python-looking");
    executable(&path, "this is not shell syntax\n");
    let spawned = spawn(request(path, 1), &mut Entropy(vec![Ok([1; 16])])).unwrap();
    let SpawnedSpell {
        mut running,
        boundary: _,
    } = spawned;
    let (chunks, terminal) = collect_terminal(&mut running);
    let lines = decoded(&chunks);
    let outcome = complete_outcome(
        terminal.cause,
        terminal.output,
        terminal.stdout_boundary_seen,
        terminal.stderr_boundary_seen,
    );
    assert_eq!(outcome.terminal, TerminalCause::Exit(127));
    let diagnostic = lines
        .iter()
        .find(|line| {
            line.stream == SpellStream::Stderr
                && line.attribution == SpellAttribution::Spell
                && line.text.contains("python-looking")
        })
        .unwrap_or_else(|| panic!("the platform interpreter's identifying stderr was lost"));
    assert!(
        diagnostic.text.contains("this"),
        "diagnostic did not identify the rejected command: {diagnostic:?}"
    );
}

#[test]
fn a25_and_a40_rc_output_is_attributed_and_spell_stdin_is_closed() {
    const HELPER: &str = "AGENTLEMANCER_A40_STDIN_HELPER";
    if std::env::var_os(HELPER).is_some() {
        run_no_stdin_fixture();
        return;
    }
    let current_test = std::env::current_exe().unwrap();
    let mut helper = Command::new(current_test)
        .args([
            "--exact",
            "a25_and_a40_rc_output_is_attributed_and_spell_stdin_is_closed",
            "--nocapture",
        ])
        .env(HELPER, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    helper
        .stdin
        .take()
        .unwrap()
        .write_all(b"sidebar-keystroke-sentinel\n")
        .unwrap();
    let output = helper.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "stdin helper stdout:\n{}\nstdin helper stderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let temp = tempfile::tempdir().unwrap();
    fs::write(
        temp.path().join(".zprofile"),
        "print rc-out; print rc-err >&2\n",
    )
    .unwrap();
    fs::write(
        temp.path().join(".zshrc"),
        "print rc2-out; print rc2-err >&2\n",
    )
    .unwrap();
    let path = temp.path().join("actual-spell");
    executable(&path, "#!/bin/sh\necho spell-out\necho spell-err >&2\n");
    let mut req = request(path, 1);
    req.inherited
        .insert("ZDOTDIR".into(), temp.path().as_os_str().to_owned());
    let SpawnedSpell {
        mut running,
        boundary,
    } = spawn(req, &mut Entropy(vec![Ok([2; 16])])).unwrap();
    let (chunks, terminal) = collect_terminal(&mut running);
    let lines = decoded(&chunks);
    assert!(terminal.stdout_boundary_seen && terminal.stderr_boundary_seen);
    assert_login_shell_rc_attribution(&lines);
    for expected in ["spell-out", "spell-err"] {
        assert!(lines.iter().any(
            |line| line.text.contains(expected) && line.attribution == SpellAttribution::Spell
        ));
    }
    assert!(lines.iter().all(|line| !line.text.contains(&boundary)));

    let blocked = tempfile::tempdir().unwrap();
    fs::write(
        blocked.path().join(".zprofile"),
        "print before-boundary; exit 6\n",
    )
    .unwrap();
    let path = blocked.path().join("never-execed");
    executable(&path, "#!/bin/sh\necho impossible\n");
    let mut req = request(path, 2);
    req.inherited
        .insert("ZDOTDIR".into(), blocked.path().as_os_str().to_owned());
    let SpawnedSpell {
        mut running,
        boundary: _,
    } = spawn(req, &mut Entropy(vec![Ok([8; 16])])).unwrap();
    let (chunks, terminal) = collect_terminal(&mut running);
    let lines = decoded(&chunks);
    let outcome = complete_outcome(
        terminal.cause,
        terminal.output,
        terminal.stdout_boundary_seen,
        terminal.stderr_boundary_seen,
    );
    assert_eq!(outcome.startup, StartupClassification::NeverStarted);
    assert!(matches!(outcome.terminal, TerminalCause::Exit(6)));
    assert!(
        lines
            .iter()
            .any(|line| line.text.contains("before-boundary")
                && line.attribution == SpellAttribution::LoginShellDiagnostics)
    );
}

#[test]
fn a27_each_spawn_consumes_next_injected_nonce_and_entropy_failure_has_no_child() {
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    executable(&first, "#!/bin/sh\nexit 0\n");
    executable(&second, "#!/bin/sh\nexit 0\n");
    let mut entropy = Entropy(vec![Ok([1; 16]), Ok([2; 16])]);
    let mut one = spawn(request(first, 1), &mut entropy).unwrap();
    let mut two = spawn(request(second, 2), &mut entropy).unwrap();
    assert_eq!(one.boundary, boundary([1; 16]));
    assert_eq!(two.boundary, boundary([2; 16]));
    assert_ne!(one.boundary, two.boundary);
    assert_eq!(
        collect_terminal(&mut one.running).1.cause,
        TerminalCause::Exit(0)
    );
    assert_eq!(
        collect_terminal(&mut two.running).1.cause,
        TerminalCause::Exit(0)
    );
    let marker = temp.path().join("entropy-refused-child-ran");
    let bad = temp.path().join("bad");
    executable(
        &bad,
        &format!("#!/bin/sh\ntouch '{}'\nexit 0\n", marker.display()),
    );
    assert!(matches!(
        spawn(
            request(bad, 3),
            &mut Entropy(vec![Err(io::Error::other("offline"))])
        ),
        Err(SpellRefusal::EntropyUnavailable { .. })
    ));

    let checkpoint_marker = temp.path().join("entropy-checkpoint-complete");
    let checkpoint = temp.path().join("checkpoint");
    executable(
        &checkpoint,
        &format!("#!/bin/sh\ntouch '{}'\n", checkpoint_marker.display()),
    );
    let SpawnedSpell {
        running: mut checkpoint_run,
        ..
    } = spawn(request(checkpoint, 4), &mut Entropy(vec![Ok([15; 16])])).unwrap();
    assert_eq!(
        collect_terminal(&mut checkpoint_run).1.cause,
        TerminalCause::Exit(0)
    );
    assert!(checkpoint_marker.exists());
    assert!(
        !marker.exists(),
        "entropy refusal reached the child after later spawn work completed"
    );
}

#[test]
fn s2_a1_an_executable_spell_whose_path_holds_an_apostrophe_runs() {
    // S2-A1 (G14, ADR-0010 amended 2026-11-12): the shared wrapper escapes the single quote,
    // so an executable Spell named `can't-cast` spawns, runs to exit 0 and commits as any other — where the
    // barrier refused it before spawning. Its `$0` reaches the child byte for byte; no injected marker runs.
    let temp = tempfile::tempdir().unwrap();
    let marker = temp.path().join("quoted-child-ran");
    let injected = temp.path().join("injected");
    let folder = temp.path().join("o'brien $x; `touch injected`");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("can't-cast");
    executable(
        &path,
        &format!("#!/bin/sh\nprintf '%s' \"$0\" > '{}'\n", marker.display()),
    );

    let SpawnedSpell { mut running, .. } =
        match spawn(request(path.clone(), 1), &mut Entropy(vec![Ok([12; 16])])) {
            Ok(spawned) => spawned,
            Err(refusal) => panic!("a path holding ' must launch, refused: {refusal:?}"),
        };
    let (_, terminal) = collect_terminal(&mut running);
    assert_eq!(terminal.cause, TerminalCause::Exit(0));
    assert_eq!(
        fs::read(&marker).unwrap(),
        path.as_os_str().as_encoded_bytes(),
        "the child saw its own path verbatim"
    );
    assert!(!injected.exists(), "nothing in the path was evaluated");
    assert!(
        !temp.path().join("injected").exists() && !folder.join("injected").exists(),
        "no backtick ran"
    );
}

fn run_no_stdin_fixture() {
    const SENTINEL: &str = "sidebar-keystroke-sentinel";
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("stdin-reader");
    executable(
        &path,
        "#!/bin/sh\nif IFS= read -r line; then printf 'consumed:%s\\n' \"$line\"; else printf 'eof\\n'; fi\n",
    );
    let SpawnedSpell { mut running, .. } =
        spawn(request(path, 1), &mut Entropy(vec![Ok([10; 16])])).unwrap();
    let (lines, terminal) = collect_terminal(&mut running);
    let text = decoded(&lines)
        .into_iter()
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(terminal.cause, TerminalCause::Exit(0));
    assert!(text.lines().any(|line| line == "eof"), "{text}");
    assert!(!text.contains(SENTINEL), "{text}");
}

fn assert_delayed_writer_killed(mode: &str) -> TerminalCause {
    let temp = tempfile::tempdir().unwrap();
    let marker = temp.path().join("late-marker");
    let release = temp.path().join("release");
    let descendant_pid = temp.path().join("descendant-pid");
    let path = temp.path().join("spell");
    executable(
        &path,
        &format!(
            "#!/bin/sh\n({}; touch '{}') &\nprintf '%s\\n' \"$!\" > '{}'\n{}\n",
            shell_wait_for(&release),
            marker.display(),
            descendant_pid.display(),
            if mode == "natural" { "exit 0" } else { "wait" }
        ),
    );
    let SpawnedSpell { mut running, .. } =
        spawn(request(path, 1), &mut Entropy(vec![Ok([3; 16])])).unwrap();
    wait_until(
        &format!("{mode} fixture never published its descendant pid"),
        || descendant_pid.exists(),
    );
    let terminal = match mode {
        "cancel" => {
            running.cancel();
            collect_terminal(&mut running).1
        }
        "shutdown" => running.shutdown(),
        "natural" => collect_terminal(&mut running).1,
        _ => panic!(),
    };
    let pid: u32 = fs::read_to_string(&descendant_pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // Release the in-group writer, then watch until it writes its marker or can no longer run. A
    // killed writer may stay a zombie forever where nothing reaps orphans (a container whose PID 1
    // is `cargo test`), and `kill -0` succeeds on a zombie, so "gone" is `can_still_run`'s answer,
    // which counts a zombie as gone. The writer touches the marker before it exits, so a writer
    // that ran is seen as "marker" even when it is already gone.
    fs::write(&release, b"").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let observed = loop {
        if marker.exists() {
            break "marker";
        }
        if !agentlemancer_testkit::can_still_run(pid) {
            break if marker.exists() { "marker" } else { "gone" };
        }
        assert!(
            Instant::now() < deadline,
            "{mode}: the released writer {pid} neither wrote its marker nor ended"
        );
        std::thread::sleep(POLL);
    };
    assert_eq!(observed, "gone");
    assert!(!marker.exists(), "{mode} left an in-group writer alive");
    terminal.cause
}

#[test]
fn a8_and_a32_cancel_shutdown_and_natural_exit_all_kill_the_process_group() {
    assert_eq!(
        assert_delayed_writer_killed("cancel"),
        TerminalCause::Cancelled
    );
    assert_eq!(
        assert_delayed_writer_killed("shutdown"),
        TerminalCause::Shutdown
    );
    assert_eq!(
        assert_delayed_writer_killed("natural"),
        TerminalCause::Exit(0)
    );
}

#[test]
fn a13_naturally_signal_terminated_spell_reports_the_signal_not_an_exit() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("signalled");
    executable(&path, "#!/bin/sh\nkill -TERM $$\n");
    let SpawnedSpell { mut running, .. } =
        spawn(request(path, 1), &mut Entropy(vec![Ok([7; 16])])).unwrap();
    let (_, terminal) = collect_terminal(&mut running);
    assert_eq!(terminal.cause, TerminalCause::Signal(15));
}

#[test]
fn a29_escaped_pipe_holder_publishes_incomplete_then_late_bytes_cannot_enter_next_generation() {
    let temp = tempfile::tempdir().unwrap();
    let marker = temp.path().join("escaped-wrote");
    let escaped_ready = temp.path().join("escaped-ready");
    // The escaped descendant holds the first Spell's output pipe open until the test creates this
    // gate, so the terminal cleanup (signal, reap, drain to EOF or the drain grace) cannot finish
    // by EOF while the gate is closed.
    let gate = temp.path().join("escaped-gate");
    let first_path = temp.path().join("first");
    #[cfg(target_os = "macos")]
    let escaped = format!(
        "perl -MPOSIX -e 'POSIX::setsid(); open(R, q(>), q({})); print R q(ready); close(R); for (1..1000) {{ last if -e q({}); select(undef, undef, undef, 0.01) }} print qq(LATE-OLD\\n); open(F, q(>), q({})); print F q(done); close(F)' &",
        escaped_ready.display(),
        gate.display(),
        marker.display()
    );
    #[cfg(target_os = "linux")]
    let escaped = format!(
        "setsid /bin/sh -c \"touch '{}'; i=0; while [ ! -e '{}' ] && [ \\$i -lt 1000 ]; do sleep 0.01; i=\\$((i + 1)); done; echo LATE-OLD; touch '{}'\" &",
        escaped_ready.display(),
        gate.display(),
        marker.display()
    );
    executable(&first_path, &format!("#!/bin/sh\n{escaped}\nwait\n"));
    let SpawnedSpell { mut running, .. } =
        spawn(request(first_path, 1), &mut Entropy(vec![Ok([4; 16])])).unwrap();
    wait_until(
        "escaped descendant never published readiness after setsid",
        || escaped_ready.exists(),
    );

    // With the gate closed, cleanup ends only when the drain grace expires, and only then is the
    // terminal published. A `cancel` or `poll` that waited for cleanup would return after the
    // terminal exists; both return while it still does not.
    running.cancel();
    assert!(
        !gate.exists(),
        "the gate stays closed while cancellation returns"
    );
    let during_cleanup = running.poll();
    assert!(
        during_cleanup.terminal.is_none(),
        "cancellation or sidebar observation waited for terminal cleanup: {:?}",
        during_cleanup.terminal
    );

    // Still with the gate closed: the escaped holder keeps the pipe open, so a terminal here
    // proves the drain is bounded by its grace, not by the holder's EOF.
    let (_chunks, terminal) = collect_terminal(&mut running);
    assert!(!gate.exists());
    assert_eq!(terminal.output, OutputCompleteness::VisiblyIncomplete);
    let second_path = temp.path().join("second");
    executable(
        &second_path,
        &format!("#!/bin/sh\n{}\necho NEW\n", shell_wait_for(&marker)),
    );
    let SpawnedSpell {
        running: mut second,
        ..
    } = spawn(request(second_path, 2), &mut Entropy(vec![Ok([5; 16])])).unwrap();
    fs::write(&gate, b"").unwrap();
    wait_until("escaped fixture never produced its late write", || {
        marker.exists()
    });
    let (second_lines, second_terminal) = collect_terminal(&mut second);
    assert_eq!(second_terminal.cause, TerminalCause::Exit(0));
    assert!(
        second_lines
            .iter()
            .all(|line| !line.line.text.contains("LATE-OLD"))
    );
    assert!(second_lines.iter().any(|line| line.line.text == "NEW"));
}

#[test]
fn d5_and_d18_reader_transport_keeps_bounded_newest_lines_and_exact_drop_count() {
    let temp = tempfile::tempdir().unwrap();
    let ready = temp.path().join("ready");
    let release = temp.path().join("release");
    let path = temp.path().join("flood");
    executable(
        &path,
        &format!(
            "#!/bin/sh\ni=0\nwhile [ $i -lt 20000 ]; do printf 'old-%05d\\n' \"$i\"; i=$((i + 1)); done\nprintf 'newest-complete\\n'\ndd if=/dev/zero bs=1048576 count=1 2>/dev/null\nprintf '\\n'\ntouch '{}'\n{}\n",
            ready.display(),
            shell_wait_for(&release),
        ),
    );
    let SpawnedSpell { mut running, .. } =
        spawn(request(path, 1), &mut Entropy(vec![Ok([9; 16])])).unwrap();
    wait_until("flood Spell never started", || ready.exists());
    let queue_deadline = Instant::now() + Duration::from_secs(5);
    let buffered = loop {
        let snapshot = running.buffered_output();
        if snapshot.dropped_lines + snapshot.retained_lines == 20_002 {
            break snapshot;
        }
        assert!(
            Instant::now() < queue_deadline,
            "reader-side queue never accounted for every complete line"
        );
        std::thread::sleep(POLL);
    };
    assert!(buffered.retained_bytes <= OUTPUT_QUEUE_CAP_BYTES);
    assert!(buffered.dropped_lines > 0);
    assert_eq!(
        buffered.dropped_lines + buffered.retained_lines,
        20_002,
        "the reader-side queue, before poll, accounts for every complete line"
    );
    // The Spell waits for `release`, which the test writes only after this poll: a poll that
    // waited for the Spell's exit or its output's EOF would return with a terminal.
    let poll = running.poll();
    assert!(
        poll.terminal.is_none(),
        "poll waited for the Spell: {:?}",
        poll.terminal
    );
    let retained: usize = poll
        .lines
        .iter()
        .map(|output| output.line.text.len().saturating_add(1))
        .sum();
    assert!(retained <= OUTPUT_QUEUE_CAP_BYTES);
    assert!(poll.dropped_lines > 0);
    assert!(poll.lines.iter().all(|line| line.line.text != "old-00000"));
    assert_eq!(poll.lines.last().unwrap().line.text, "");
    assert!(
        poll.lines
            .iter()
            .any(|line| line.line.text == "newest-complete")
    );
    assert_eq!(poll.dropped_lines + poll.lines.len(), 20_002);
    fs::write(release, b"go").unwrap();
    let (_, terminal) = collect_terminal(&mut running);
    assert_eq!(terminal.cause, TerminalCause::Exit(0));
}

#[test]
fn d18_reader_transport_bounds_an_unterminated_line_before_newline_or_eof() {
    let temp = tempfile::tempdir().unwrap();
    let ready = temp.path().join("partial-consumed");
    let release = temp.path().join("release");
    let path = temp.path().join("endless-line");
    executable(
        &path,
        &format!(
            "#!/bin/sh\ndd if=/dev/zero bs=1048576 count=1 2>/dev/null\ntouch '{}'\n{}\n",
            ready.display(),
            shell_wait_for(&release),
        ),
    );
    let SpawnedSpell { mut running, .. } =
        spawn(request(path, 1), &mut Entropy(vec![Ok([13; 16])])).unwrap();
    wait_until("reader did not consume the unterminated payload", || {
        ready.exists()
    });

    let buffered = running.buffered_output();
    assert!(buffered.retained_partial_bytes <= LINE_CAP_BYTES);
    assert!(buffered.retained_decoder_bytes <= 2 * (LINE_CAP_BYTES + 3));
    assert!(buffered.retained_bytes >= buffered.retained_partial_bytes);
    assert!(buffered.retained_bytes <= OUTPUT_QUEUE_CAP_BYTES + 2 * LINE_CAP_BYTES);

    fs::write(release, b"go").unwrap();
    let (_, terminal) = collect_terminal(&mut running);
    assert_eq!(terminal.cause, TerminalCause::Exit(0));
}

#[test]
fn d18_production_reader_pipeline_preserves_split_utf8_and_accounts_after_scrubbing() {
    let mut transport = SpellOutputTransport::new(41, "private-boundary".into());
    let mut reader = transport.reader(SpellStream::Stdout);

    reader.push(b"private-boundary\n\xe2");
    reader.push(b"\x82\xac\n");

    let mut raw_over_cap_but_short_after_scrub = vec![0x1b; LINE_CAP_BYTES * 4];
    raw_over_cap_but_short_after_scrub.extend_from_slice(b"kept");
    reader.push(&raw_over_cap_but_short_after_scrub);

    transport.inspect_decoder_retention(SpellStream::Stdout, |retained| {
        assert_eq!(retained.partial, b"kept");
        assert!(
            retained.utf8_remainder.is_empty(),
            "expected `retained.utf8_remainder` to be empty, got {:?}",
            retained.utf8_remainder
        );
        assert!(retained.partial.len() <= LINE_CAP_BYTES);
    });
    let buffered = transport.buffered_output();
    assert_eq!(buffered.retained_partial_bytes, "kept".len());
    assert_eq!(buffered.retained_decoder_bytes, "kept".len());
    assert!(buffered.retained_partial_bytes <= LINE_CAP_BYTES);
    assert!(buffered.retained_bytes <= OUTPUT_QUEUE_CAP_BYTES + 2 * LINE_CAP_BYTES);

    reader.finish();
    let (lines, dropped) = transport.poll();
    assert_eq!(dropped, 0);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].line.text, "€");
    assert!(!lines[0].line.text.contains('�'));
    assert_eq!(lines[1].line.text, "kept");
    assert!(lines[1].line.incomplete);
}

#[test]
fn d18_production_transport_preserves_order_within_each_stream() {
    let mut transport = SpellOutputTransport::new(42, "private-boundary".into());
    let mut stdout = transport.reader(SpellStream::Stdout);
    let mut stderr = transport.reader(SpellStream::Stderr);

    stdout.push(b"private-boundary\nstdout-one\n");
    stderr.push(b"private-boundary\nstderr-one\n");
    stderr.push(b"stderr-two\n");
    stdout.push(b"stdout-two\nstdout-three\n");
    stderr.push(b"stderr-three\n");
    stdout.finish();
    stderr.finish();

    let (lines, dropped) = transport.poll();
    assert_eq!(dropped, 0);
    let stdout_lines: Vec<_> = lines
        .iter()
        .filter(|line| line.line.stream == SpellStream::Stdout)
        .map(|line| line.line.text.as_str())
        .collect();
    let stderr_lines: Vec<_> = lines
        .iter()
        .filter(|line| line.line.stream == SpellStream::Stderr)
        .map(|line| line.line.text.as_str())
        .collect();
    assert_eq!(stdout_lines, ["stdout-one", "stdout-two", "stdout-three"]);
    assert_eq!(stderr_lines, ["stderr-one", "stderr-two", "stderr-three"]);
}

#[test]
fn a33_raw_order_collision_selection_identity_and_doctor_escapes_do_not_merge() {
    let temp = tempfile::tempdir().unwrap();
    let stripped = temp.path().join("\u{1b}");
    let fallback_literal = temp.path().join("(unnameable Spell)");
    executable(&fallback_literal, "#!/bin/sh\nexit 0\n");
    executable(&stripped, "#!/bin/sh\nexit 0\n");
    let SpellbookSnapshot::Present { entries, .. } = discover_fs(temp.path(), Words::Necromancer)
    else {
        panic!()
    };
    assert_eq!(entries.len(), 2);
    assert_ne!(entries[0].id, entries[1].id);
    assert_eq!(entries[0].name, entries[1].name);
    let report = doctor_section(
        &discover_fs(temp.path(), Words::Necromancer),
        Words::Necromancer,
    );
    assert!(report.contains("\\x1b"));
    assert!(report.contains("(unnameable Spell)"));
}

#[test]
fn a1_and_a33_discover_delegates_non_utf8_rows_and_sorts_raw_names() {
    struct SuppliedEntries(Option<Vec<DiscoveredSpellEntry>>);
    impl SpellDirectory for SuppliedEntries {
        fn entries(&mut self, _folder: &Path) -> io::Result<Option<Vec<DiscoveredSpellEntry>>> {
            Ok(self.0.take())
        }
    }

    let folder = Path::new("/spells");
    let stripped_prefix = OsString::from("\u{1b}zeta");
    let high = OsString::from_vec(vec![0xff, b'z']);
    let low = OsString::from("alpha");
    let mut supplied = SuppliedEntries(Some(vec![
        DiscoveredSpellEntry {
            file_name: high.clone(),
            kind: SpellEntryKind::Executable,
            header: HeaderReading::NotRead,
        },
        DiscoveredSpellEntry {
            file_name: low.clone(),
            kind: SpellEntryKind::Executable,
            header: HeaderReading::NotRead,
        },
        DiscoveredSpellEntry {
            file_name: stripped_prefix.clone(),
            kind: SpellEntryKind::Executable,
            header: HeaderReading::NotRead,
        },
    ]));
    let snapshot = discover(folder, Words::Plain, &mut supplied);
    let doctor = doctor_section(&snapshot, Words::Plain);
    assert!(doctor.contains("\\xffz"));
    assert!(!doctor.contains('\u{fffd}'));
    let SpellbookSnapshot::Present { entries, .. } = snapshot else {
        panic!("enumerated entries must compose a present snapshot")
    };

    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].id.file_name(), Some(stripped_prefix.as_os_str()));
    assert_eq!(entries[1].id.file_name(), Some(low.as_os_str()));
    assert_eq!(entries[2].id.file_name(), Some(high.as_os_str()));
    assert_eq!(entries[0].name.as_str(), "zeta");
    assert_eq!(entries[1].name.as_str(), "alpha");
    assert!(matches!(
        entries[2].refusal,
        Some(SpellRefusal::NonUtf8Path { .. })
    ));
    assert!(!entries[2].castable);
}

#[test]
fn a37_doctor_section_uses_an_injective_escape_alphabet_for_raw_filenames() {
    let temp = tempfile::tempdir().unwrap();
    let nonprintable = temp.path().join("\u{1b}");
    let literal_escape = temp.path().join(OsString::from("\\x1b"));
    executable(&nonprintable, "#!/bin/sh\nexit 0\n");
    executable(&literal_escape, "#!/bin/sh\nexit 0\n");

    let report = doctor_section(&discover_fs(temp.path(), Words::Plain), Words::Plain);
    let identities: Vec<_> = report
        .lines()
        .filter(|line| line.contains("\\x1b"))
        .collect();

    assert_eq!(
        identities.len(),
        2,
        "doctor must report both raw identities"
    );
    assert_eq!(
        identities
            .iter()
            .filter(|line| line.contains("\\x1b") && !line.contains("\\x5cx1b"))
            .count(),
        1
    );
    assert_eq!(
        identities
            .iter()
            .filter(|line| line.contains("\\x5cx1b"))
            .count(),
        1
    );
    assert_ne!(identities[0], identities[1]);
    assert!(!report.contains('\u{1b}'), "doctor must not render raw ESC");
}

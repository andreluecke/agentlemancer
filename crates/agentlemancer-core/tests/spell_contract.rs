//! Protected acceptance contract for pure Spell context and transcript policy.
#![expect(clippy::unwrap_used, reason = "acceptance fixtures fail immediately")]

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStringExt as _;
use std::path::PathBuf;

use agentlemancer_core::domain::{CardId, ChamberId, CryptId, HarnessKind, SessionId};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::plan::RepoRoot;
use agentlemancer_core::spell::*;

fn name(raw: &str, words: Words) -> SpellName {
    SpellName::from_file_name(OsStr::new(raw), words)
}

fn line(text: impl Into<String>) -> TranscriptLine {
    TranscriptLine {
        stream: SpellStream::Stdout,
        attribution: SpellAttribution::Spell,
        text: text.into(),
        incomplete: false,
    }
}

#[test]
fn a1_non_utf8_names_become_rows_with_typed_refusals_on_every_supported_host() {
    let raw = OsString::from_vec(vec![0xff, b'x']);
    let entry = classify_entry(
        PathBuf::from("/spells").as_path(),
        raw,
        SpellEntryKind::Executable,
        &HeaderReading::NotRead,
        Words::Plain,
    );
    assert!(!entry.castable);
    assert!(matches!(
        entry.refusal,
        Some(SpellRefusal::NonUtf8Path { .. })
    ));
    assert!(
        !entry.name.as_str().is_empty(),
        "expected a non-empty result"
    );
}

#[test]
fn a9_selected_context_has_exact_values_and_repo_absence_keeps_three_state_honesty() {
    let selected = |repo_root| SpellContext {
        selected: Some(SelectedSpellContext {
            card: CardId {
                harness: HarnessKind::Opencode,
                session: SessionId::new("ses_exact".into()),
            },
            folder: Some("/work/chamber".into()),
            crypt: Some(CryptId::new("/work/repo".into())),
            chamber: Some(ChamberId::new("/work/chamber".into())),
            repo_root,
        }),
    };
    let env = environment(&selected(Some(RepoRoot::Root("/work/repo".into()))), None);
    assert_eq!(env.set["AGENTLEMANCER_SESSION_ID"], "ses_exact");
    assert_eq!(env.set["AGENTLEMANCER_HARNESS"], "opencode");
    assert_eq!(env.set["AGENTLEMANCER_FOLDER"], "/work/chamber");
    assert_eq!(env.set["AGENTLEMANCER_CRYPT"], "/work/repo");
    assert_eq!(env.set["AGENTLEMANCER_CHAMBER"], "/work/chamber");
    assert_eq!(env.set["AGENTLEMANCER_REPO_ROOT"], "/work/repo");
    assert_eq!(env.set.len(), 6);
    for root in [RepoRoot::NotARepository, RepoRoot::Unknown] {
        let set = environment(&selected(Some(root)), None).set;
        assert!(!set.contains_key("AGENTLEMANCER_REPO_ROOT"));
    }
}

#[test]
fn a9_no_selection_removes_exact_context_set_but_not_operational_names() {
    let env = environment(&SpellContext::default(), None);
    assert_eq!(env.remove.len(), 8, "no duplicate names");
    let removed: BTreeSet<_> = env.remove.iter().copied().collect();
    assert_eq!(
        removed,
        BTreeSet::from([
            "AGENTLEMANCER_SESSION_ID",
            "AGENTLEMANCER_HARNESS",
            "AGENTLEMANCER_FOLDER",
            "AGENTLEMANCER_CRYPT",
            "AGENTLEMANCER_CHAMBER",
            "AGENTLEMANCER_REPO_ROOT",
            "AGENTLEMANCER_PANE",
            "AGENTLEMANCER_INPUT",
        ])
    );
    assert!(env.set.is_empty());
    for operational in ["AGENTLEMANCER_CONFIG_DIR", "AGENTLEMANCER_DATA_DIR"] {
        assert!(!env.remove.contains(&operational), "{operational}");
    }
}

#[test]
fn a12_hostile_bytes_are_scrubbed_independently_on_both_streams() {
    for stream in [SpellStream::Stdout, SpellStream::Stderr] {
        let mut decoder = StreamDecoder::new(stream, "boundary".into());
        let lines = decoder.push("boundary\nhello\u{1b}]0;owned\u{7}\u{202e}\n".as_bytes());
        assert_eq!(lines.len(), 1);
        assert!(!lines[0].text.contains('\u{1b}'));
        assert!(!lines[0].text.contains('\u{7}'));
        assert!(!lines[0].text.contains('\u{202e}'));
    }
}

fn refusals(name: &SpellName) -> Vec<SpellRefusal> {
    let id = SpellId::new("/spells/deploy".into());
    vec![
        SpellRefusal::SpellbookUnreadable {
            folder: SpellFolder::from_untrusted(PathBuf::from("/spells").as_path()),
            detail: DiagnosticDetail::from_untrusted("denied"),
        },
        SpellRefusal::EntryUninspectable {
            spell: id.clone(),
            name: name.clone(),
        },
        SpellRefusal::NotRegularFile {
            spell: id.clone(),
            name: name.clone(),
        },
        SpellRefusal::NotExecutable {
            spell: id.clone(),
            name: name.clone(),
        },
        SpellRefusal::NonUtf8Path {
            spell: id.clone(),
            name: name.clone(),
        },
        SpellRefusal::ChangedBeforeSpawn {
            spell: id.clone(),
            name: name.clone(),
        },
        SpellRefusal::UnquotablePath {
            spell: id.clone(),
            name: name.clone(),
        },
        SpellRefusal::EntropyUnavailable {
            spell: id.clone(),
            name: name.clone(),
        },
        SpellRefusal::SpawnFailed {
            spell: id,
            name: name.clone(),
            detail: DiagnosticDetail::from_untrusted("denied"),
        },
        SpellRefusal::AlreadyRunning {
            running: name.clone(),
        },
        SpellRefusal::QuitWhileRunning {
            running: name.clone(),
        },
        SpellRefusal::BadHeader {
            spell: SpellId::new("/spells/deploy".into()),
            name: name.clone(),
            problem: HeaderProblem::Malformed {
                line: 2,
                text: "# agentlemancer: nope".into(),
            },
        },
    ]
}

fn refusal_semantics(refusal: &SpellRefusal, words: Words) -> &'static [&'static str] {
    match refusal {
        SpellRefusal::SpellbookUnreadable { .. } => match words {
            Words::Necromancer => &["Spellbook", "/spells", "denied"],
            Words::Plain => &["Scripts", "/spells", "denied"],
        },
        SpellRefusal::EntryUninspectable { .. } => match words {
            Words::Necromancer => &["Spell", "deploy", "inspect"],
            Words::Plain => &["script", "deploy", "inspect"],
        },
        SpellRefusal::NotRegularFile { .. } => match words {
            Words::Necromancer => &["Spell", "deploy", "regular file"],
            Words::Plain => &["script", "deploy", "regular file"],
        },
        SpellRefusal::NotExecutable { .. } => match words {
            Words::Necromancer => &["Spell", "deploy", "chmod +x"],
            Words::Plain => &["script", "deploy", "chmod +x"],
        },
        SpellRefusal::NonUtf8Path { .. } => match words {
            Words::Necromancer => &["Spell", "deploy", "UTF-8"],
            Words::Plain => &["script", "deploy", "UTF-8"],
        },
        SpellRefusal::ChangedBeforeSpawn { .. } => match words {
            Words::Necromancer => &["Spell", "deploy", "changed", "reopen"],
            Words::Plain => &["script", "deploy", "changed", "reopen"],
        },
        // EDITED (Arc 22 slice 2, ADR-0057): only a NUL byte can make a path unquotable now.
        SpellRefusal::UnquotablePath { .. } => match words {
            Words::Necromancer => &["Spell", "deploy", "NUL"],
            Words::Plain => &["script", "deploy", "NUL"],
        },
        SpellRefusal::EntropyUnavailable { .. } => match words {
            Words::Necromancer => &["Spell", "deploy", "random"],
            Words::Plain => &["script", "deploy", "random"],
        },
        SpellRefusal::SpawnFailed { .. } => match words {
            Words::Necromancer => &["Spell", "deploy", "denied"],
            Words::Plain => &["script", "deploy", "denied"],
        },
        SpellRefusal::AlreadyRunning { .. } => match words {
            Words::Necromancer => &["Spell", "deploy", "already running"],
            Words::Plain => &["script", "deploy", "already running"],
        },
        SpellRefusal::QuitWhileRunning { .. } => match words {
            Words::Necromancer => &["Spell", "deploy", "esc"],
            Words::Plain => &["script", "deploy", "esc"],
        },
        SpellRefusal::BadHeader { .. } => match words {
            Words::Necromancer => &["Spell", "deploy", "header"],
            Words::Plain => &["script", "deploy", "header"],
        },
    }
}

fn assert_contains_all(prose: &str, expected: &[&str], case: &str) {
    for fragment in expected {
        assert!(
            prose.contains(fragment),
            "{case} must contain {fragment:?}, got {prose:?}"
        );
    }
}

#[test]
fn a16_every_refusal_and_outcome_has_full_and_compact_prose_in_both_vocabularies() {
    let spell = name("deploy", Words::Necromancer);
    for refusal in refusals(&spell) {
        let necromancer = refusal.full_in(Words::Necromancer);
        let plain = refusal.full_in(Words::Plain);
        assert_ne!(necromancer, plain, "vocabularies collapsed for {refusal:?}");
        for words in [Words::Necromancer, Words::Plain] {
            let expected = refusal_semantics(&refusal, words);
            assert_contains_all(&refusal.full_in(words), expected, "full refusal");
            assert_contains_all(&refusal.compact_in(words), expected, "compact refusal");
        }
    }
    for terminal in [
        TerminalCause::Cancelled,
        TerminalCause::Shutdown,
        TerminalCause::Exit(0),
        TerminalCause::Exit(9),
        TerminalCause::Signal(9),
        TerminalCause::ProcessFailure {
            operation: "wait".into(),
            detail: DiagnosticDetail::from_untrusted("lost"),
        },
    ] {
        for startup in [
            StartupClassification::Started,
            StartupClassification::NeverStarted,
        ] {
            for output in [
                OutputCompleteness::Complete,
                OutputCompleteness::VisiblyIncomplete,
            ] {
                let outcome = SpellOutcome {
                    terminal: terminal.clone(),
                    startup,
                    output,
                };
                for words in [Words::Necromancer, Words::Plain] {
                    let expected_noun = match words {
                        Words::Necromancer => "Spell",
                        Words::Plain => "script",
                    };
                    let terminal_fragments: &[&str] = match &outcome.terminal {
                        TerminalCause::Cancelled => &["cancelled"],
                        TerminalCause::Shutdown => &["shutdown"],
                        TerminalCause::Exit(0) => &["done"],
                        TerminalCause::Exit(code) => {
                            assert_eq!(*code, 9);
                            &["exit", "9"]
                        }
                        TerminalCause::Signal(signal) => {
                            assert_eq!(*signal, 9);
                            &["signal", "9"]
                        }
                        TerminalCause::ProcessFailure { .. } => &["wait", "lost"],
                    };
                    for prose in [
                        outcome.full_in(&spell, words),
                        outcome.compact_in(&spell, words),
                    ] {
                        assert_contains_all(&prose, &[expected_noun, "deploy"], "outcome identity");
                        assert_contains_all(&prose, terminal_fragments, "terminal cause");
                        match outcome.startup {
                            StartupClassification::Started => {
                                assert!(!prose.contains("never started"));
                            }
                            StartupClassification::NeverStarted => {
                                assert!(prose.contains("never started"));
                            }
                        }
                        match outcome.output {
                            OutputCompleteness::Complete => {
                                assert!(!prose.contains("output incomplete"));
                            }
                            OutputCompleteness::VisiblyIncomplete => {
                                assert!(prose.contains("output incomplete"));
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a45_hostile_operating_system_details_are_scrubbed_once_before_any_prose_surface() {
    let hostile = "permission \u{1b}]0;owned\u{7} denied \u{202e} detail";
    let hostile_folder = PathBuf::from("/folder\u{1b}]0;folder-owned\u{7}\u{202e}/spells");
    let detail = DiagnosticDetail::from_untrusted(hostile);
    assert!(detail.as_str().contains("owned"));
    assert!(!detail.as_str().contains(['\u{1b}', '\u{7}', '\u{202e}']));

    let spell = name("deploy", Words::Plain);
    let id = SpellId::new("/spells/deploy".into());
    for refusal in [
        SpellRefusal::SpellbookUnreadable {
            folder: SpellFolder::from_untrusted(&hostile_folder),
            detail: detail.clone(),
        },
        SpellRefusal::SpawnFailed {
            spell: id,
            name: spell.clone(),
            detail: detail.clone(),
        },
    ] {
        for prose in [
            refusal.full_in(Words::Necromancer),
            refusal.compact_in(Words::Plain),
        ] {
            assert!(prose.contains("owned"));
            if matches!(refusal, SpellRefusal::SpellbookUnreadable { .. }) {
                assert!(prose.contains("folder-owned"));
            }
            assert!(!prose.contains(['\u{1b}', '\u{7}', '\u{202e}']));
        }
    }

    let outcome = SpellOutcome {
        terminal: TerminalCause::ProcessFailure {
            operation: "wait".into(),
            detail,
        },
        startup: StartupClassification::Started,
        output: OutputCompleteness::Complete,
    };
    for prose in [
        outcome.full_in(&spell, Words::Necromancer),
        outcome.compact_in(&spell, Words::Plain),
    ] {
        assert!(prose.contains("owned"));
        assert!(!prose.contains(['\u{1b}', '\u{7}', '\u{202e}']));
    }
}

#[test]
fn a7_and_a31_reserve_spawn_commit_abort_define_one_at_a_time_and_retention() {
    let mut history = SpellHistory::new();
    let first = history.reserve(name("first", Words::Plain)).unwrap();
    let first_generation = first.generation();
    assert!(
        history.transcript().is_none(),
        "reserve is not the spawn commit"
    );
    let first = history.commit_spawn(first);
    history
        .transcript_for(first_generation)
        .unwrap()
        .push(first_generation, line("before"));
    assert!(matches!(
        history.reserve(name("second", Words::Plain)),
        Err(SpellRefusal::AlreadyRunning { .. })
    ));
    history
        .transcript_for(first_generation)
        .unwrap()
        .push(first_generation, line("after"));
    history.completed(
        first,
        SpellOutcome {
            terminal: TerminalCause::Exit(0),
            startup: StartupClassification::Started,
            output: OutputCompleteness::Complete,
        },
    );
    let retained = history.transcript().unwrap().clone();
    let refused = history.reserve(name("refused", Words::Plain)).unwrap();
    history.abort_spawn(refused);
    assert_eq!(history.transcript(), Some(&retained));
    let next = history.reserve(name("next", Words::Plain)).unwrap();
    let _next = history.commit_spawn(next);
    assert!(
        history.transcript().unwrap().lines().is_empty(),
        "expected an empty result"
    );
}

#[test]
fn a29_old_generation_writes_cannot_contaminate_the_committed_run() {
    let mut transcript = Transcript::new(2);
    transcript.push(1, line("late old output"));
    transcript.push(2, line("new output"));
    assert_eq!(transcript.lines(), &[line("new output")]);
}

#[test]
fn a33_collision_identity_order_fallback_and_doctor_alphabet_are_exact() {
    let stripped = OsString::from_vec(vec![0x1b]);
    let literal = OsString::from("(unnameable Spell)");
    let stripped_name = SpellName::from_file_name(&stripped, Words::Necromancer);
    let literal_name = SpellName::from_file_name(&literal, Words::Necromancer);
    assert_eq!(stripped_name, literal_name);
    assert_ne!(
        SpellId::new(stripped.clone().into()),
        SpellId::new(literal.clone().into())
    );
    assert_eq!(doctor_escape(&stripped), "\\x1b");
    assert_eq!(doctor_escape(OsStr::new("\\x1b")), "\\x5cx1b");
}

#[test]
fn a34_transcript_drops_old_head_and_retains_newest_complete_lines_within_cap() {
    let mut transcript = Transcript::new(1);
    for number in 0..10_000 {
        transcript.push(1, line(format!("old-{number:05}")));
    }
    transcript.push(1, line("newest-complete"));
    assert!(transcript.retained_bytes() <= TRANSCRIPT_CAP_BYTES);
    assert!(transcript.dropped_lines() > 0);
    assert!(transcript.lines().iter().all(|row| row.text != "old-00000"));
    assert_eq!(transcript.lines().last().unwrap().text, "newest-complete");
}

#[test]
fn d18_blank_lines_consume_bounded_transcript_storage() {
    let mut transcript = Transcript::new(1);
    for _ in 0..TRANSCRIPT_CAP_BYTES * 2 {
        transcript.push(1, line(""));
    }
    assert!(transcript.retained_bytes() <= TRANSCRIPT_CAP_BYTES);
    assert!(transcript.lines().len() <= TRANSCRIPT_CAP_BYTES);
    assert!(transcript.dropped_lines() >= TRANSCRIPT_CAP_BYTES);
}

#[test]
fn a35_boundary_is_consumed_and_every_line_retains_stream_and_attribution() {
    for stream in [SpellStream::Stdout, SpellStream::Stderr] {
        let mut decoder = StreamDecoder::new(stream, "nonce".into());
        let lines = decoder.push(b"rc warning\nnonce\nspell warning\n");
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0].attribution,
            SpellAttribution::LoginShellDiagnostics
        );
        assert_eq!(lines[1].attribution, SpellAttribution::Spell);
        assert!(lines.iter().all(|row| row.stream == stream));
        assert!(lines.iter().all(|row| !row.text.contains("nonce")));
    }
}

#[test]
fn a36_and_a38_both_boundaries_are_required_without_erasing_other_terminal_facts() {
    for boundary_stream in [SpellStream::Stdout, SpellStream::Stderr] {
        let mut stdout = StreamDecoder::new(SpellStream::Stdout, "nonce".into());
        let mut stderr = StreamDecoder::new(SpellStream::Stderr, "nonce".into());
        let boundaryless = match boundary_stream {
            SpellStream::Stdout => {
                let _ = stdout.push(b"nonce\nspell\n");
                stderr.push(b"diagnostic\n")
            }
            SpellStream::Stderr => {
                let _ = stderr.push(b"nonce\nspell\n");
                stdout.push(b"diagnostic\n")
            }
        };
        assert!(
            boundaryless
                .iter()
                .all(|line| line.attribution == SpellAttribution::LoginShellDiagnostics)
        );
        let outcome = complete_outcome(
            TerminalCause::Exit(7),
            OutputCompleteness::Complete,
            stdout.boundary_seen(),
            stderr.boundary_seen(),
        );
        assert_eq!(outcome.startup, StartupClassification::NeverStarted);
        assert_eq!(outcome.terminal, TerminalCause::Exit(7));
    }
    let cancelled = complete_outcome(
        TerminalCause::Cancelled,
        OutputCompleteness::Complete,
        false,
        false,
    );
    assert_eq!(cancelled.terminal, TerminalCause::Cancelled);
    assert_eq!(cancelled.startup, StartupClassification::NeverStarted);
    let incomplete = complete_outcome(
        TerminalCause::Exit(9),
        OutputCompleteness::VisiblyIncomplete,
        true,
        true,
    );
    assert_eq!(incomplete.terminal, TerminalCause::Exit(9));
    assert_eq!(incomplete.output, OutputCompleteness::VisiblyIncomplete);
}

#[test]
fn a39_split_scalar_survives_reads_while_malformed_input_gets_replacement() {
    let mut decoder = StreamDecoder::new(SpellStream::Stdout, "nonce".into());
    let mut lines = decoder.push(b"nonce\n\xe2");
    lines.extend(decoder.push(b"\x82\xac\n\xff\n"));
    assert_eq!(lines[0].text, "€");
    assert!(!lines[0].text.contains('�'));
    assert!(lines[1].text.contains('�'));
}

#[test]
fn d18_unterminated_final_fragment_is_retained_and_visibly_incomplete() {
    let mut decoder = StreamDecoder::new(SpellStream::Stderr, "nonce".into());
    assert!(
        decoder.push(b"nonce\nlast words").is_empty(),
        "expected an empty result"
    );
    let lines = decoder.finish();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, "last words");
    assert!(lines[0].incomplete);
    assert_eq!(lines[0].stream, SpellStream::Stderr);
    assert_eq!(lines[0].attribution, SpellAttribution::Spell);
}

#[test]
fn a22_line_cap_is_post_scrub_bounded_visible_and_on_a_character_boundary() {
    let mut decoder = StreamDecoder::new(SpellStream::Stdout, "nonce".into());
    let mut bytes = b"nonce\n".to_vec();
    bytes.extend(std::iter::repeat_n(0xff, 2_000));
    bytes.push(b'\n');
    let lines = decoder.push(&bytes);
    assert!(lines[0].text.len() <= LINE_CAP_BYTES);
    assert!(lines[0].incomplete);
    assert!(lines[0].text.is_char_boundary(lines[0].text.len()));

    let mut scrubbed = StreamDecoder::new(SpellStream::Stdout, "nonce".into());
    let raw_over_cap_but_short_after_scrub = format!(
        "nonce\n{}kept\n",
        "\u{1b}".repeat(LINE_CAP_BYTES.saturating_add(100))
    );
    let scrubbed_lines = scrubbed.push(raw_over_cap_but_short_after_scrub.as_bytes());
    assert_eq!(scrubbed_lines[0].text, "kept");
    assert!(!scrubbed_lines[0].incomplete);
}

#[test]
fn d18_decoder_physically_retains_only_bounded_post_scrub_state_before_newline() {
    let mut decoder = StreamDecoder::new(SpellStream::Stdout, "nonce".into());
    decoder.push(b"nonce\n");

    let mut raw = vec![0x1b; LINE_CAP_BYTES * 64];
    raw.extend_from_slice(b"kept\xe2");
    decoder.push(&raw);

    let retained = decoder.retained_state();
    assert_eq!(retained.partial, b"kept");
    assert_eq!(retained.utf8_remainder, b"\xe2");
    assert!(
        retained
            .partial
            .len()
            .saturating_add(retained.utf8_remainder.len())
            <= LINE_CAP_BYTES + 3
    );
}

#[test]
fn d18_transcript_cap_counts_the_retained_post_scrub_representation() {
    let mut decoder = StreamDecoder::new(SpellStream::Stdout, "nonce".into());
    let mut raw = b"nonce\n".to_vec();
    for number in 0..100 {
        raw.extend(std::iter::repeat_n(0x1b, 1_000));
        raw.extend(format!("kept-{number:03}\n").bytes());
    }
    assert!(raw.len() > TRANSCRIPT_CAP_BYTES);

    let rows = decoder.push(&raw);
    assert_eq!(rows.len(), 100);
    let mut transcript = Transcript::new(1);
    for row in rows {
        transcript.push(1, row);
    }
    assert_eq!(transcript.lines().len(), 100);
    assert_eq!(transcript.dropped_lines(), 0);
    assert!(transcript.retained_bytes() < TRANSCRIPT_CAP_BYTES);
}

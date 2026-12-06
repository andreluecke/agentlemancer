//! bugfix-3 slice 1, S1-A3 (#14, ruling H5; ADR-0057's amendment of 2026-11-15): a held Final focus whose client lags
//! is read back **focused**, and every not-focused reading names what the listing and the client showed.
//!
//! Black-box over today's public surface — `classify_sample`, `readback_of`, `focus_outcome` and `FocusRecord::line` —
//! so it names no variant the slice adds. The words are the contract (ADR-0057); [`oracle`] is an independent
//! spelling of ADR-0057's aggregation, never the production function.

#![expect(
    clippy::unwrap_used,
    reason = "a test's failed `unwrap` is its failure"
)]

use agentlemancer_core::domain::{PaneId, TabId, WindowId};
use agentlemancer_core::ports::{DEFAULT_WORKSPACE, FocusReading, PaneObservation};
use agentlemancer_core::spell::definition::StepIndex;
use agentlemancer_core::spell::steps::{
    FOCUS_SAMPLES, FinalFocus, FocusError, FocusOutcome, FocusRecord, FocusWhy, Sample,
    classify_sample, focus_outcome, readback_of,
};
use proptest::prelude::*;

/// The Final focus's pane: tab 2 of window 1.
const TARGET: u64 = 12;
/// The cockpit's pane in the same window (tab 1) — what a lagging GUI client still names.
const COCKPIT: u64 = 11;

const HEAD: &str = "focus: pane 12 (step 2, the last pane) was not focused: WezTerm accepted the request, but the read-back does not show it done; ";
const FOCUSED: &str = "focus: pane 12 (step 2, the last pane) is its tab's active pane";

fn listed(pane: u64, tab: u64, window: u64, active: bool) -> PaneObservation {
    PaneObservation {
        pane: PaneId::new(pane),
        tab: TabId::new(tab),
        window: WindowId::new(window),
        workspace: DEFAULT_WORKSPACE.to_owned(),
        cwd: None,
        tty: None,
        tab_title: None,
        is_active: active,
        is_zoomed: false,
        pane_title: None,
    }
}

/// What every listing of the recorded case shows: the target its tab's active pane, the cockpit its own tab's.
#[expect(
    clippy::unnecessary_wraps,
    reason = "`classify_sample` takes the listing as the adapter answers it: a `Result`."
)]
fn listing() -> Result<Vec<PaneObservation>, String> {
    Ok(vec![
        listed(COCKPIT, 1, 1, true),
        listed(TARGET, 2, 1, true),
    ])
}

fn target() -> FinalFocus {
    FinalFocus {
        pane: PaneId::new(TARGET),
        step: StepIndex::new(2),
        why: FocusWhy::LastPane,
    }
}

/// The transcript line an accepted activation followed by `samples` gives.
fn line(samples: &[Sample]) -> String {
    FocusRecord {
        target: target(),
        outcome: focus_outcome(Ok(()), readback_of(samples)),
    }
    .line()
}

fn elsewhere(pane: u64) -> Sample {
    Sample::ClientElsewhere(PaneId::new(pane))
}

fn is_listed(sample: &Sample) -> bool {
    matches!(sample, Sample::Shown | Sample::ClientElsewhere(_))
}

/// Transitions between consecutive samples that differ under `key`.
fn changes(samples: &[Sample], key: impl Fn(&Sample) -> bool) -> usize {
    samples
        .windows(2)
        .filter(|pair| key(&pair[0]) != key(&pair[1]))
        .count()
}

fn is_unread(sample: &Sample) -> bool {
    matches!(sample, Sample::Unreadable(_))
}

/// A not-listed sample's reading, in the present tense (a lone reading) or the past (after `then `).
fn listing_words(sample: &Sample, past: bool) -> String {
    match (sample, past) {
        (
            Sample::Hidden {
                active: Some(other),
            },
            false,
        ) => {
            format!("pane {} is its tab's active pane", other.as_u64())
        }
        (
            Sample::Hidden {
                active: Some(other),
            },
            true,
        ) => format!("pane {} was", other.as_u64()),
        (Sample::Hidden { active: None }, false) => "its tab has no active pane".to_owned(),
        (Sample::Hidden { active: None }, true) => "its tab had no active pane".to_owned(),
        (Sample::Gone, false) => "it is no longer listed".to_owned(),
        (Sample::Gone, true) => "it was no longer listed".to_owned(),
        (Sample::Unreadable(why), false) => format!("which pane is active is unknown: {why}"),
        (Sample::Unreadable(why), true) => format!("which pane is active was unknown: {why}"),
        (Sample::Shown | Sample::ClientElsewhere(_), _) => {
            unreachable!("only a sample the listing did not show active has a listing reading")
        }
    }
}

/// What the readable samples show.
enum Settled {
    /// Every readable read-back showed it its tab's active pane with its client agreeing in the end, all 15 taken.
    Active,
    /// The same, with fewer than 15 taken.
    Incomplete(usize),
    /// A contradiction, in words.
    Clause(String),
}

/// The aggregation's `settled`, spelled independently, over samples holding no `Unreadable`.
fn settled(samples: &[Sample]) -> Settled {
    let m = samples.len();
    let of = FOCUS_SAMPLES as usize;
    let last = samples.last().unwrap();
    let listed = samples.iter().filter(|sample| is_listed(sample)).count();
    if listed < m {
        if listed == 0 {
            return Settled::Clause(listing_words(last, false));
        }
        let lead = samples
            .iter()
            .take_while(|sample| is_listed(sample))
            .count();
        if lead > 0 && samples[lead..].iter().all(|sample| !is_listed(sample)) {
            return Settled::Clause(format!(
                "it was its tab's active pane in the first {lead} of {m} read-backs, then {}",
                listing_words(last, true)
            ));
        }
        let first = samples.iter().position(is_listed).unwrap();
        if samples[first..].iter().all(is_listed) {
            return Settled::Clause(format!(
                "it was not its tab's active pane until read-back {} of {m}",
                first + 1
            ));
        }
        return Settled::Clause(format!(
            "it was its tab's active pane in {listed} of {m} read-backs and changed {} times",
            changes(samples, is_listed)
        ));
    }
    let lead = samples
        .iter()
        .take_while(|sample| matches!(sample, Sample::ClientElsewhere(_)))
        .count();
    if lead < m
        && samples[lead..]
            .iter()
            .all(|sample| *sample == Sample::Shown)
    {
        return if m >= of {
            Settled::Active
        } else {
            Settled::Incomplete(m)
        };
    }
    let all = format!("it was its tab's active pane in all {m} read-backs, but its client showed");
    if let Sample::ClientElsewhere(pane) = last {
        let run = samples
            .iter()
            .rev()
            .take_while(|sample| *sample == last)
            .count();
        let from = m - run + 1;
        let pane = pane.as_u64();
        return Settled::Clause(if from == 1 {
            format!("{all} pane {pane} of its window in every one")
        } else {
            format!("{all} pane {pane} of its window from read-back {from} to the last")
        });
    }
    let away = samples
        .iter()
        .filter(|sample| matches!(sample, Sample::ClientElsewhere(_)))
        .count();
    Settled::Clause(format!(
        "{all} another pane of its window in {away} of them and changed {} times",
        changes(samples, |sample| *sample == Sample::Shown)
    ))
}

/// ADR-0057's aggregation and words, spelled independently: `None` when the read-back is focused, else the clause after `; `.
fn oracle(samples: &[Sample]) -> Option<String> {
    let t = samples.len();
    let of = FOCUS_SAMPLES as usize;
    let Some(last) = samples.last() else {
        return Some(format!("only 0 of {of} read-backs were begun in time"));
    };
    let unread = samples.iter().filter(|sample| is_unread(sample)).count();
    if unread == 0 {
        return match settled(samples) {
            Settled::Active => None,
            Settled::Incomplete(taken) => Some(format!(
                "only {taken} of {of} read-backs were begun in time"
            )),
            Settled::Clause(clause) => Some(clause),
        };
    }
    if unread == t {
        return Some(listing_words(last, false));
    }
    let readable: Vec<Sample> = samples
        .iter()
        .filter(|sample| !is_unread(sample))
        .cloned()
        .collect();
    let why = samples
        .iter()
        .rev()
        .find_map(|sample| match sample {
            Sample::Unreadable(why) => Some(why.clone()),
            _ => None,
        })
        .unwrap();
    let m = readable.len();
    Some(match settled(&readable) {
        Settled::Active | Settled::Incomplete(_) => format!(
            "every one of the {m} of {t} read-backs that could be read showed it its tab's active pane, but {unread} could not be read: {why}"
        ),
        Settled::Clause(clause) => format!(
            "{clause}; counting only the {m} of {t} read-backs that could be read ({unread} could not be read: {why})"
        ),
    })
}

fn expected_line(samples: &[Sample]) -> String {
    oracle(samples).map_or_else(|| FOCUSED.to_owned(), |clause| format!("{HEAD}{clause}"))
}

/// The seven kinds of sample, two client panes among them.
fn alphabet() -> Vec<Sample> {
    vec![
        Sample::Shown,
        elsewhere(COCKPIT),
        elsewhere(13),
        Sample::Hidden {
            active: Some(PaneId::new(COCKPIT)),
        },
        Sample::Hidden { active: None },
        Sample::Gone,
        Sample::Unreadable("list timed out".to_owned()),
    ]
}

/// The S1-A3 witness property, independent of the exact words: **no claim without a witnessing sample**. An unread
/// read-back observed nothing, so it witnesses no absence and no change; a client elsewhere witnesses only the client's
/// pane; a listing that showed the target active in every readable read-back never reads "not its tab's active pane".
fn assert_every_claim_has_a_witness(samples: &[Sample], line: &str) {
    assert!(!line.contains("raised"), "{line}");
    let not_active = |sample: &Sample| matches!(sample, Sample::Hidden { .. } | Sample::Gone);
    let any = |pred: &dyn Fn(&Sample) -> bool| samples.iter().any(pred);
    if line == FOCUSED {
        assert!(
            !any(&is_unread),
            "a focused reading has no unread read-back: {samples:?}"
        );
        let first_shown = samples.iter().position(|sample| *sample == Sample::Shown);
        if let Some(first) = first_shown {
            assert!(
                samples[first..]
                    .iter()
                    .all(|sample| *sample == Sample::Shown),
                "a client elsewhere after it agreed is not focused: {samples:?}"
            );
        }
        return;
    }
    for claim in [
        "not its tab's active pane",
        "until read-back",
        "in the first",
    ] {
        if line.contains(claim) {
            assert!(
                any(&not_active),
                "`{claim}` without a read-back that showed it not active: {samples:?} → {line}"
            );
        }
    }
    if line.contains("changed") {
        assert!(
            any(&not_active) || any(&|sample| matches!(sample, Sample::ClientElsewhere(_))),
            "`changed` without a readable read-back that differed: {samples:?} → {line}"
        );
    }
    if line.contains("no longer listed") {
        assert!(
            any(&|sample| *sample == Sample::Gone),
            "{samples:?} → {line}"
        );
    }
    if line.contains("no active pane") {
        assert!(
            any(&|sample| *sample == Sample::Hidden { active: None }),
            "{samples:?} → {line}"
        );
    }
    if line.contains("which pane is active") || line.contains("could not be read") {
        assert!(any(&is_unread), "{samples:?} → {line}");
    }
    if any(&is_unread) {
        assert!(
            line.contains("which pane is active") || line.contains("could not be read"),
            "an unread read-back is named as unread: {samples:?} → {line}"
        );
    }
    for pane in [COCKPIT, TARGET, 13] {
        if line.contains(&format!("pane {pane} is its tab's active pane"))
            || line.contains(&format!("pane {pane} was"))
        {
            assert!(
                any(&|sample| *sample
                    == Sample::Hidden {
                        active: Some(PaneId::new(pane))
                    }),
                "{samples:?} → {line}"
            );
        }
        if line.contains(&format!("client showed pane {pane} of"))
            || line.contains(&format!("client shows pane {pane} of"))
        {
            assert!(
                any(&|sample| *sample == elsewhere(pane)),
                "{samples:?} → {line}"
            );
        }
    }
    let readable_all_listed = samples
        .iter()
        .filter(|sample| !is_unread(sample))
        .all(is_listed);
    if readable_all_listed && samples.iter().any(|sample| !is_unread(sample)) {
        assert!(
            !line.contains("not its tab's active pane") && !line.contains("in the first"),
            "every readable read-back showed it active: {samples:?} → {line}"
        );
    }
}

#[test]
fn s1_a3_the_issues_recorded_sequence_reads_focused() {
    // Issue #14 (R2-1): read-back 1 — the listing shows the target its tab's active pane, the GUI client still names
    // the cockpit's pane of the same window; read-backs 2–15 — the client names the target.
    let mut samples = vec![classify_sample(
        PaneId::new(TARGET),
        &listing(),
        &FocusReading::Known(PaneId::new(COCKPIT)),
    )];
    assert_eq!(
        samples[0],
        elsewhere(COCKPIT),
        "the per-sample facts are today's"
    );
    for _ in 2..=FOCUS_SAMPLES {
        samples.push(classify_sample(
            PaneId::new(TARGET),
            &listing(),
            &FocusReading::Known(PaneId::new(TARGET)),
        ));
    }
    assert_eq!(
        focus_outcome(Ok(()), readback_of(&samples)),
        FocusOutcome::Focused,
        "a client that caught up after one read-back and stayed: the focus held"
    );
    assert_eq!(line(&samples), FOCUSED);

    // A longer leading run, over two client panes, still ends in agreement.
    let mut longer = vec![elsewhere(COCKPIT), elsewhere(13), elsewhere(COCKPIT)];
    longer.extend(vec![Sample::Shown; 12]);
    assert_eq!(
        focus_outcome(Ok(()), readback_of(&longer)),
        FocusOutcome::Focused
    );
}

#[test]
fn s1_a3_a_client_elsewhere_to_the_last_read_back_is_not_focused_and_says_so() {
    let n = FOCUS_SAMPLES as usize;
    let every = vec![
        classify_sample(
            PaneId::new(TARGET),
            &listing(),
            &FocusReading::Known(PaneId::new(COCKPIT)),
        );
        n
    ];
    assert_eq!(
        line(&every),
        format!(
            "{HEAD}it was its tab's active pane in all 15 read-backs, but its client showed pane 11 of its window in every one"
        )
    );

    let mut from_six = vec![Sample::Shown; 5];
    from_six.extend(vec![elsewhere(COCKPIT); 10]);
    assert_eq!(
        line(&from_six),
        format!(
            "{HEAD}it was its tab's active pane in all 15 read-backs, but its client showed pane 11 of its window from read-back 6 to the last"
        )
    );

    let mut late_then_left = vec![elsewhere(13); 2];
    late_then_left.extend(vec![Sample::Shown; 3]);
    late_then_left.extend(vec![elsewhere(COCKPIT); 10]);
    assert_eq!(
        line(&late_then_left),
        format!(
            "{HEAD}it was its tab's active pane in all 15 read-backs, but its client showed pane 11 of its window from read-back 6 to the last"
        ),
        "the trailing run is the one that persisted"
    );

    let mut wavered = vec![elsewhere(COCKPIT); 2];
    wavered.extend(vec![Sample::Shown; 4]);
    wavered.push(elsewhere(COCKPIT));
    wavered.extend(vec![Sample::Shown; 8]);
    assert_eq!(
        line(&wavered),
        format!(
            "{HEAD}it was its tab's active pane in all 15 read-backs, but its client showed another pane of its window in 3 of them and changed 3 times"
        ),
        "a client that came back after agreeing did not stay"
    );
}

#[test]
fn s1_a3_a_listing_loss_is_named_by_the_listing_whatever_the_client_said() {
    // Read-backs 1–5 listed active (2 of them with a client elsewhere), then the target gone: the listing lost it
    // after 5, not after 2.
    let mut samples = vec![Sample::Shown; 2];
    samples.extend(vec![elsewhere(COCKPIT); 3]);
    samples.push(Sample::Gone);
    assert_eq!(
        line(&samples),
        format!(
            "{HEAD}it was its tab's active pane in the first 5 of 6 read-backs, then it was no longer listed"
        )
    );
}

#[test]
fn s1_a3_a_refused_activation_is_not_focused_whatever_the_read_back() {
    let mut caught_up = vec![elsewhere(COCKPIT)];
    caught_up.extend(vec![Sample::Shown; 14]);
    for samples in [vec![Sample::Shown; FOCUS_SAMPLES as usize], caught_up] {
        assert!(
            matches!(
                focus_outcome(Err("no such pane".to_owned()), readback_of(&samples)),
                FocusOutcome::NotFocused {
                    error: FocusError::Refused(_),
                    ..
                }
            ),
            "{samples:?}"
        );
    }
    // A refused activation takes one sample; its lone reading separates the listing from the client.
    let lone = FocusRecord {
        target: target(),
        outcome: focus_outcome(Err("no such pane".to_owned()), elsewhere(COCKPIT).reading()),
    }
    .line();
    assert_eq!(
        lone,
        "focus: pane 12 (step 2, the last pane) was not focused: WezTerm refused to bring the pane to the front: no such pane; it is its tab's active pane, but its client shows pane 11 of its window"
    );
}

#[test]
fn s1_a3_unreadable_read_backs_are_unread_never_a_change_or_a_not_active_pane() {
    let unread = |why: &str| Sample::Unreadable(why.to_owned());
    let t = "list timed out";
    // Two probes: neither observed an inactive pane or a change.
    let lead = vec![unread(t), Sample::Shown];
    assert_eq!(
        line(&lead),
        format!(
            "{HEAD}every one of the 1 of 2 read-backs that could be read showed it its tab's active pane, but 1 could not be read: {t}"
        )
    );
    let gap = vec![Sample::Shown, unread(t), Sample::Shown];
    assert_eq!(
        line(&gap),
        format!(
            "{HEAD}every one of the 2 of 3 read-backs that could be read showed it its tab's active pane, but 1 could not be read: {t}"
        )
    );
    // A readable inactive pane keeps its word, counted over the readable read-backs, with the unread one named.
    let inactive = vec![
        Sample::Hidden {
            active: Some(PaneId::new(COCKPIT)),
        },
        unread(t),
    ];
    assert_eq!(
        line(&inactive),
        format!(
            "{HEAD}pane 11 is its tab's active pane; counting only the 1 of 2 read-backs that could be read (1 could not be read: {t})"
        )
    );
    let mut suffix = vec![Sample::Shown; 14];
    suffix.push(unread(t));
    assert_eq!(
        line(&suffix),
        format!(
            "{HEAD}every one of the 14 of 15 read-backs that could be read showed it its tab's active pane, but 1 could not be read: {t}"
        ),
        "fifteen taken, one unread: never focused"
    );
    assert_ne!(line(&suffix), FOCUSED);
    // Late, Lost and the client's track over the readable read-backs only.
    let late = vec![Sample::Gone, unread(t), Sample::Shown, Sample::Shown];
    assert_eq!(
        line(&late),
        format!(
            "{HEAD}it was not its tab's active pane until read-back 2 of 3; counting only the 3 of 4 read-backs that could be read (1 could not be read: {t})"
        )
    );
    let lost = vec![Sample::Shown, unread(t), Sample::Hidden { active: None }];
    assert_eq!(
        line(&lost),
        format!(
            "{HEAD}it was its tab's active pane in the first 1 of 2 read-backs, then its tab had no active pane; counting only the 2 of 3 read-backs that could be read (1 could not be read: {t})"
        )
    );
    let client = vec![elsewhere(COCKPIT), unread(t), elsewhere(COCKPIT)];
    assert_eq!(
        line(&client),
        format!(
            "{HEAD}it was its tab's active pane in all 2 read-backs, but its client showed pane 11 of its window in every one; counting only the 2 of 3 read-backs that could be read (1 could not be read: {t})"
        )
    );
    // The reason named is the last unreadable read-back's.
    let two = vec![unread("first"), Sample::Shown, unread("second")];
    assert_eq!(
        line(&two),
        format!(
            "{HEAD}every one of the 1 of 3 read-backs that could be read showed it its tab's active pane, but 2 could not be read: second"
        )
    );
    // Nothing readable: the lone reading, as before.
    assert_eq!(
        line(&[unread("first"), unread(t)]),
        format!("{HEAD}which pane is active is unknown: {t}")
    );
    for samples in [&lead, &gap, &inactive, &suffix, &late, &lost, &client, &two] {
        assert_every_claim_has_a_witness(samples, &line(samples));
    }
}

/// ADR-0026: the unreadable listing's reason is the mux adapter's text — foreign bytes — and reaches the transcript
/// only as inert text, in every sentence that carries it: the lone reading, `Partial` over listed read-backs and
/// `Partial` after another reading's words (S-12).
#[test]
fn s1_a3_an_unreadable_reason_reaches_the_transcript_inert() {
    let hostile = "mux\u{1b}[2J\nforged focus\u{7}";
    let unread = || Sample::Unreadable(hostile.to_owned());
    let cases = [
        // The lone reading: nothing readable.
        vec![unread(), unread()],
        // `Partial`, every readable read-back showing it active.
        vec![Sample::Shown, unread()],
        // `Partial` after another reading's words.
        vec![
            Sample::Hidden {
                active: Some(PaneId::new(COCKPIT)),
            },
            unread(),
        ],
    ];
    for samples in cases {
        let said = line(&samples);
        assert!(
            said.contains("mux") && said.contains("forged focus"),
            "the reason stays readable: {said:?}"
        );
        assert!(
            !said.chars().any(char::is_control),
            "no raw control character reaches the transcript: {said:?}"
        );
    }
}

#[test]
fn s1_a3_every_short_sequence_reads_as_the_rule_says() {
    let alphabet = alphabet();
    let mut sequences: Vec<Vec<Sample>> = vec![Vec::new()];
    let mut frontier: Vec<Vec<Sample>> = vec![Vec::new()];
    for _ in 1..=4 {
        let mut next = Vec::new();
        for prefix in &frontier {
            for sample in &alphabet {
                let mut longer = prefix.clone();
                longer.push(sample.clone());
                next.push(longer);
            }
        }
        sequences.extend(next.iter().cloned());
        frontier = next;
    }
    for samples in &sequences {
        let line = line(samples);
        assert_eq!(line, expected_line(samples), "{samples:?}");
        assert_every_claim_has_a_witness(samples, &line);
        assert!(!line.contains("raised"), "{line}");
    }
}

fn fifteen() -> impl Strategy<Value = Vec<Sample>> {
    let alphabet = alphabet();
    proptest::collection::vec(0..alphabet.len(), FOCUS_SAMPLES as usize).prop_map(move |picks| {
        picks
            .into_iter()
            .map(|pick| alphabet[pick].clone())
            .collect()
    })
}

/// Fifteen read-backs mostly listed active, so the client's track is exercised as often as the listing's.
fn fifteen_listed() -> impl Strategy<Value = Vec<Sample>> {
    proptest::collection::vec(0..3_usize, FOCUS_SAMPLES as usize).prop_map(|picks| {
        picks
            .into_iter()
            .map(|pick| match pick {
                0 => Sample::Shown,
                1 => elsewhere(COCKPIT),
                _ => elsewhere(13),
            })
            .collect()
    })
}

proptest! {
    // No regression file beside the test: a failing case is printed, and the exhaustive short sequences pin the rule.
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn s1_a3_fifteen_read_backs_never_contradict_their_samples(samples in fifteen()) {
        let line = line(&samples);
        prop_assert_eq!(&line, &expected_line(&samples));
        assert_every_claim_has_a_witness(&samples, &line);
    }

    #[test]
    fn s1_a3_fifteen_listed_read_backs_are_decided_by_the_client(samples in fifteen_listed()) {
        let line = line(&samples);
        prop_assert_eq!(&line, &expected_line(&samples));
        assert_every_claim_has_a_witness(&samples, &line);
    }
}

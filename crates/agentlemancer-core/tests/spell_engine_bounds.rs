//! Acceptance tests for two pure Spell-engine invariants (ADR-0057): the exact
//! byte bound of one Result's value, and a Step report only ever settling the Step in flight.
#![expect(clippy::unwrap_used, reason = "acceptance fixtures fail immediately")]

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::lexicon::Words;
use agentlemancer_core::spell::cast::{CastContext, ProjectKind, SpellProject};
use agentlemancer_core::spell::definition::{
    Field, ResultKey, SpellDefinition, StepBody, StepDeclaration, StepId, StepIndex, Template,
};
use agentlemancer_core::spell::document::{Located, SourceLine};
use agentlemancer_core::spell::result_file::{
    RESULT_VALUE_MAX_BYTES, ResultProblem, parse as parse_result_file,
};
use agentlemancer_core::spell::steps::{
    AnsweredSpell, NextStep, StepReport, StepStart, StepStatus, StepsRun,
};
use agentlemancer_core::spell::{SpellContext, SpellId, SpellName};

fn key(text: &str) -> ResultKey {
    ResultKey::parse(text).unwrap()
}

#[test]
fn s2_a_result_value_of_exactly_4096_bytes_is_kept_whole_and_one_byte_more_is_refused() {
    let declared = [key("a")];
    let at_bound = "x".repeat(RESULT_VALUE_MAX_BYTES);
    let published = parse_result_file(format!("a={at_bound}\n").as_bytes(), &declared).unwrap();
    assert_eq!(published, vec![(key("a"), at_bound)], "4096 bytes, whole");

    let over = "x".repeat(RESULT_VALUE_MAX_BYTES + 1);
    assert_eq!(
        parse_result_file(format!("a={over}\n").as_bytes(), &declared),
        Err(ResultProblem::ValueTooLong {
            key: "a".to_owned()
        }),
        "4097 bytes"
    );
    // The bound is in bytes: 2048 two-byte characters sit exactly on it, 2049 are over it.
    let wide_at_bound = "é".repeat(RESULT_VALUE_MAX_BYTES / 2);
    assert_eq!(
        parse_result_file(format!("a={wide_at_bound}").as_bytes(), &declared).unwrap(),
        vec![(key("a"), wide_at_bound)]
    );
    let wide_over = "é".repeat(RESULT_VALUE_MAX_BYTES / 2 + 1);
    assert!(
        parse_result_file(format!("a={wide_over}").as_bytes(), &declared).is_err(),
        "4098 bytes in 2049 characters"
    );
}

fn field(text: &str, line: usize) -> Field {
    Field {
        template: Template::parse(text).unwrap(),
        line: SourceLine::new(line),
    }
}

/// `run lookup` (outputs `branch`), then a `worktree.add` named by `{steps.lookup.branch}`.
fn two_step_spell() -> StepsRun {
    let steps = vec![
        StepDeclaration {
            index: StepIndex::new(1),
            id: Some(StepId::parse("lookup").unwrap()),
            line: SourceLine::new(5),
            body: StepBody::Run {
                command: Located::new("true".to_owned(), SourceLine::new(6)),
                cwd: None,
                outputs: vec![key("branch")],
            },
        },
        StepDeclaration {
            index: StepIndex::new(2),
            id: Some(StepId::parse("wt").unwrap()),
            line: SourceLine::new(9),
            body: StepBody::WorktreeAdd {
                name: field("{steps.lookup.branch}", 11),
                repo: None,
            },
        },
    ];
    StepsRun::new(AnsweredSpell {
        definition: SpellDefinition {
            source: SpellId::new(PathBuf::from("/spells/x.toml")),
            name: SpellName::from_authored("X"),
            key: None,
            glyph: None,
            inputs: Vec::new(),
            steps,
        },
        answers: Vec::new(),
        context: CastContext {
            project: Some(SpellProject {
                title: "proj".to_owned(),
                kind: ProjectKind::Repository {
                    main: PathBuf::from("/w/proj"),
                },
                worktree: None,
            }),
            legacy: SpellContext::default(),
            inherited: BTreeMap::new(),
            spells_dir: PathBuf::from("/spells"),
        },
        words: Words::Necromancer,
    })
}

#[test]
fn s14_a_report_for_a_step_that_is_not_in_flight_changes_nothing() {
    let mut run = two_step_spell();
    let NextStep::Start { index: one, .. } = run.next_step() else {
        panic!("Step 1 starts")
    };
    assert_eq!(one, StepIndex::new(1));
    let before = run.account().clone();

    let stray = StepReport::Ran {
        results: vec![(key("branch"), "stray".to_owned())],
        line: "stray".to_owned(),
        made: Vec::new(),
    };
    assert!(
        !run.settle(StepIndex::new(2), stray),
        "a report for Step 2 while Step 1 runs is refused"
    );
    assert_eq!(run.account(), &before, "the account is untouched");
    assert_eq!(run.in_flight(), Some(one), "Step 1 is still in flight");
    assert_eq!(
        run.next_step(),
        NextStep::Waiting,
        "the cursor did not move"
    );

    let real = StepReport::Ran {
        results: vec![(key("branch"), "real".to_owned())],
        line: "ran".to_owned(),
        made: Vec::new(),
    };
    assert!(run.settle(one, real), "Step 1's own report settles it");
    assert_eq!(run.account().steps[0].status, StepStatus::Ran);
    let NextStep::Start {
        index,
        start: StepStart::WorktreeAdd(worktree),
        ..
    } = run.next_step()
    else {
        panic!("Step 2 starts")
    };
    assert_eq!(index, StepIndex::new(2));
    assert_eq!(
        worktree.name, "real",
        "only Step 1's own Result was published, never the stray one"
    );
    assert!(
        !run.settle(
            one,
            StepReport::Failed {
                reason: "late".to_owned(),
                made: Vec::new()
            }
        ),
        "a settled Step's late report is refused too"
    );
    assert_eq!(run.account().steps[0].status, StepStatus::Ran);
}

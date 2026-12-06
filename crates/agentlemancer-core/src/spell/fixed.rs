//! The fixed gate and the answered gate (ADR-0057): `check_document` reads a located
//! document into a definition and every pure finding before any Input is asked; `check_answers`
//! judges the Answers before Step 1. Both judge a value by the consumer's whole intrinsic rule
//! (`value_problems` and, after git's answer, `branch_problem`).

use std::collections::BTreeMap;

use super::SpellId;
use super::SpellName;
use super::check::{
    AnchorFault, BRANCH_QUESTIONS_MAX, BranchAnswer, CHOICE_MAX_CHARS, CHOICES_MAX, Checker,
    ChoiceFault, FILLINGS_MAX, FillingSource, Finding, INPUT_KEYS, INPUTS_MAX, Limit,
    NAME_MAX_CHARS, OUTPUTS_MAX, Place, Problem, SPELL_KEYS, STEPS_MAX, StepScan, ValueField,
    Wanted, branch_problem, harness_kind, step_keys, value_problems,
};
use super::definition::{
    COMMAND_MAX_BYTES, Field, InputDeclaration, InputId, InputKind, ResultKey, Segment,
    SpellDefinition, StepBody, StepDeclaration, StepId, StepIndex, StepKind, StepLayout, is_id,
};
use super::document::{AuthoredTable, AuthoredValue, DocumentReading, Located, SourceLine};
use crate::ports::{PaneThen, PromptJudge, PromptRefusal, SplitDirection, SplitPercent};

/// A fixed-gate verdict: the definition the file declares (even when it has findings, so that the
/// binary can ask git about what it does declare) and every pure finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedCheck {
    /// What the file declares; `None` when TOML refused it.
    pub definition: Option<SpellDefinition>,
    /// The pure findings, unsorted.
    pub findings: Vec<Finding>,
}

/// Reads one document. Pure: nothing is asked of the world.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "the envelope, Inputs, Steps and values, in the table's order"
)]
pub fn check_document(
    reading: &DocumentReading,
    source: &SpellId,
    judge: PromptJudge,
) -> FixedCheck {
    let table = match reading {
        DocumentReading::Parsed(table) => table,
        DocumentReading::Unparsable {
            line,
            message,
            duplicate,
        } => {
            return FixedCheck {
                definition: None,
                findings: vec![Finding {
                    line: *line,
                    problem: Problem::NotToml {
                        message: message.clone(),
                        duplicate: *duplicate,
                    },
                }],
            };
        }
    };
    let mut cx = Checker::new();
    for (key, _) in &table.entries {
        if !matches!(
            key.value.as_str(),
            "version" | "name" | "key" | "glyph" | "inputs" | "steps"
        ) {
            cx.flag(
                key.line,
                Problem::UnknownField {
                    key: key.value.clone(),
                    place: Place::Spell,
                    takes: SPELL_KEYS,
                },
            );
        }
    }
    match table.get("version") {
        None => cx.findings.push(Finding {
            line: None,
            problem: Problem::VersionMissing,
        }),
        Some(entry) => match &entry.value {
            AuthoredValue::Integer(1) => {}
            AuthoredValue::Integer(other) => {
                cx.flag(entry.line, Problem::VersionUnsupported(*other));
            }
            AuthoredValue::String(_)
            | AuthoredValue::Boolean(_)
            | AuthoredValue::Array(_)
            | AuthoredValue::Table(_)
            | AuthoredValue::Other => cx.wrong("version", entry.line, Wanted::Integer),
        },
    }
    let name = match table.get("name") {
        None => {
            cx.findings.push(Finding {
                line: None,
                problem: Problem::Needs {
                    place: Place::Spell,
                    field: "name",
                },
            });
            None
        }
        Some(entry) => match cx.string("name", entry) {
            Some(text) if cx.short_text("name", text, entry.line, NAME_MAX_CHARS, false) => {
                Some(SpellName::from_authored(text))
            }
            Some(_) | None => None,
        },
    };
    let mut key = None;
    if let Some(entry) = table.get("key") {
        match &entry.value {
            AuthoredValue::Integer(number) => {
                if super::catalog::SpellKey::new(*number).is_none() {
                    cx.flag(entry.line, Problem::KeyOutOfRange(*number));
                }
                key = Some(Located::new(*number, entry.line));
            }
            AuthoredValue::String(_)
            | AuthoredValue::Boolean(_)
            | AuthoredValue::Array(_)
            | AuthoredValue::Table(_)
            | AuthoredValue::Other => cx.wrong("key", entry.line, Wanted::Integer),
        }
    }
    let mut glyph = None;
    if let Some(entry) = table.get("glyph") {
        glyph = cx
            .string("glyph", entry)
            .map(|text| Located::new(text.to_owned(), entry.line));
    }
    let inputs = read_inputs(&mut cx, table);
    let scans = scan_steps(table);
    let mut steps = Vec::new();
    match table.get("steps") {
        None => cx.findings.push(Finding {
            line: None,
            problem: Problem::NoSteps,
        }),
        Some(entry) => match &entry.value {
            AuthoredValue::Array(items) if items.is_empty() => {
                cx.flag(entry.line, Problem::NoSteps);
            }
            AuthoredValue::Array(items) => {
                if items.len() > STEPS_MAX {
                    cx.flag(
                        entry.line,
                        Problem::TooMany {
                            limit: Limit::Steps,
                            max: STEPS_MAX,
                        },
                    );
                }
                for item in items {
                    if !matches!(item.value, AuthoredValue::Table(_)) {
                        cx.wrong("steps", item.line, Wanted::Tables("steps"));
                    }
                }
                let mut seen_ids = Vec::new();
                for scan in &scans {
                    steps.push(read_step(&mut cx, scan, &scans, &mut seen_ids));
                }
            }
            AuthoredValue::String(_)
            | AuthoredValue::Integer(_)
            | AuthoredValue::Boolean(_)
            | AuthoredValue::Table(_)
            | AuthoredValue::Other => cx.wrong("steps", entry.line, Wanted::Tables("steps")),
        },
    }
    collisions(&mut cx, &scans);
    let name = name.unwrap_or_else(|| {
        SpellName::from_file_name(
            source.file_name().unwrap_or_default(),
            crate::lexicon::Words::Necromancer,
        )
    });
    let definition = SpellDefinition {
        source: source.clone(),
        name,
        key,
        glyph,
        inputs,
        steps,
    };
    let mut findings = cx.findings;
    findings.extend(fixed_values(&definition, judge));
    FixedCheck {
        definition: Some(definition),
        findings,
    }
}

fn read_inputs(cx: &mut Checker, table: &AuthoredTable) -> Vec<InputDeclaration> {
    let mut inputs = Vec::new();
    let Some(entry) = table.get("inputs") else {
        return inputs;
    };
    let AuthoredValue::Array(items) = &entry.value else {
        cx.wrong("inputs", entry.line, Wanted::Tables("inputs"));
        return inputs;
    };
    if items.len() > INPUTS_MAX {
        cx.flag(
            entry.line,
            Problem::TooMany {
                limit: Limit::Inputs,
                max: INPUTS_MAX,
            },
        );
    }
    let mut seen = Vec::new();
    for (at, item) in items.iter().enumerate() {
        match &item.value {
            AuthoredValue::Table(input) => {
                if let Some(declaration) = read_input(cx, at + 1, input, &mut seen) {
                    inputs.push(declaration);
                }
            }
            AuthoredValue::String(_)
            | AuthoredValue::Integer(_)
            | AuthoredValue::Boolean(_)
            | AuthoredValue::Array(_)
            | AuthoredValue::Other => cx.wrong("inputs", item.line, Wanted::Tables("inputs")),
        }
    }
    inputs
}

fn read_input(
    cx: &mut Checker,
    n: usize,
    table: &AuthoredTable,
    seen: &mut Vec<(String, SourceLine)>,
) -> Option<InputDeclaration> {
    for (key, _) in &table.entries {
        if !matches!(key.value.as_str(), "id" | "label" | "choices") {
            cx.flag(
                key.line,
                Problem::UnknownField {
                    key: key.value.clone(),
                    place: Place::Input(n),
                    takes: INPUT_KEYS,
                },
            );
        }
    }
    let id = match table.get("id") {
        None => {
            cx.flag(
                table.line,
                Problem::Needs {
                    place: Place::Input(n),
                    field: "id",
                },
            );
            None
        }
        Some(entry) => {
            if let AuthoredValue::String(text) = &entry.value
                && is_id(text)
            {
                cx.input_ids.insert(text.clone());
            }
            cx.id("id", entry, seen)
        }
    };
    let label = match table.get("label") {
        None => {
            cx.flag(
                table.line,
                Problem::Needs {
                    place: Place::Input(n),
                    field: "label",
                },
            );
            None
        }
        Some(entry) => match cx.string("label", entry) {
            Some(text) if cx.short_text("label", text, entry.line, NAME_MAX_CHARS, true) => {
                Some(text.to_owned())
            }
            Some(_) | None => None,
        },
    };
    let kind = match table.get("choices") {
        None => Some(InputKind::Text),
        Some(entry) => read_choices(cx, entry).map(InputKind::Choices),
    };
    Some(InputDeclaration {
        id: InputId::parse(&id?)?,
        label: label?,
        kind: kind?,
        line: table.line,
        choices_line: table.get("choices").map_or(table.line, |entry| entry.line),
    })
}

fn read_choices(cx: &mut Checker, entry: &Located<AuthoredValue>) -> Option<Vec<String>> {
    let AuthoredValue::Array(items) = &entry.value else {
        cx.wrong("choices", entry.line, Wanted::Strings);
        return None;
    };
    let mut values = Vec::new();
    let mut sound = true;
    for item in items {
        if let AuthoredValue::String(text) = &item.value {
            values.push(text.clone());
        } else {
            cx.wrong("choices", entry.line, Wanted::Strings);
            return None;
        }
    }
    if values.is_empty() {
        cx.flag(
            entry.line,
            Problem::Empty {
                field: "choices".to_owned(),
            },
        );
        return None;
    }
    if values.len() > CHOICES_MAX {
        cx.flag(
            entry.line,
            Problem::TooMany {
                limit: Limit::Choices,
                max: CHOICES_MAX,
            },
        );
        sound = false;
    }
    for (at, value) in values.iter().enumerate() {
        let fault = if value.is_empty() {
            Some(ChoiceFault::Empty)
        } else if value.chars().count() > CHOICE_MAX_CHARS {
            Some(ChoiceFault::TooLong)
        } else if value.contains('\0') {
            Some(ChoiceFault::Nul)
        } else {
            None
        };
        if let Some(fault) = fault {
            cx.flag(entry.line, Problem::BadChoice { n: at + 1, fault });
            sound = false;
        } else if values[..at].contains(value) {
            cx.flag(entry.line, Problem::DuplicateChoice(value.clone()));
            sound = false;
        }
    }
    sound.then_some(values)
}

fn scan_steps(table: &AuthoredTable) -> Vec<StepScan<'_>> {
    let Some(entry) = table.get("steps") else {
        return Vec::new();
    };
    let AuthoredValue::Array(items) = &entry.value else {
        return Vec::new();
    };
    items
        .iter()
        .enumerate()
        .filter_map(|(at, item)| match &item.value {
            AuthoredValue::Table(step) => Some(StepScan {
                index: at + 1,
                table: step,
                id: step.get("id").and_then(|id| match &id.value {
                    AuthoredValue::String(text) => {
                        StepId::parse(text).map(|parsed| (parsed, id.line))
                    }
                    AuthoredValue::Integer(_)
                    | AuthoredValue::Boolean(_)
                    | AuthoredValue::Array(_)
                    | AuthoredValue::Table(_)
                    | AuthoredValue::Other => None,
                }),
                kind: step.get("kind").and_then(|kind| match &kind.value {
                    AuthoredValue::String(text) => StepKind::from_spelling(text),
                    AuthoredValue::Integer(_)
                    | AuthoredValue::Boolean(_)
                    | AuthoredValue::Array(_)
                    | AuthoredValue::Table(_)
                    | AuthoredValue::Other => None,
                }),
                outputs: step
                    .get("outputs")
                    .map(|outputs| match &outputs.value {
                        AuthoredValue::Array(keys) => keys
                            .iter()
                            .filter_map(|key| match &key.value {
                                AuthoredValue::String(text) => ResultKey::parse(text),
                                AuthoredValue::Integer(_)
                                | AuthoredValue::Boolean(_)
                                | AuthoredValue::Array(_)
                                | AuthoredValue::Table(_)
                                | AuthoredValue::Other => None,
                            })
                            .collect(),
                        AuthoredValue::String(_)
                        | AuthoredValue::Integer(_)
                        | AuthoredValue::Boolean(_)
                        | AuthoredValue::Table(_)
                        | AuthoredValue::Other => Vec::new(),
                    })
                    .unwrap_or_default(),
            }),
            AuthoredValue::String(_)
            | AuthoredValue::Integer(_)
            | AuthoredValue::Boolean(_)
            | AuthoredValue::Array(_)
            | AuthoredValue::Other => None,
        })
        .collect()
}

/// Reads one `[[steps]]` table: its findings into `cx`, its declaration out.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per kind, each listing its fields"
)]
fn read_step(
    cx: &mut Checker,
    scan: &StepScan<'_>,
    scans: &[StepScan<'_>],
    seen_ids: &mut Vec<(String, SourceLine)>,
) -> StepDeclaration {
    let (n, table) = (scan.index, scan.table);
    let id = table
        .get("id")
        .and_then(|entry| cx.id("id", entry, seen_ids))
        .and_then(|text| StepId::parse(&text));
    let kind_entry = table.get("kind");
    let kind = match kind_entry {
        None => {
            cx.flag(
                table.line,
                Problem::Needs {
                    place: Place::StepBare(n),
                    field: "kind",
                },
            );
            None
        }
        Some(entry) => match cx.string("kind", entry) {
            None => None,
            Some(text) => {
                let kind = StepKind::from_spelling(text);
                if kind.is_none() {
                    cx.flag(entry.line, Problem::UnknownKind(text.to_owned()));
                }
                kind
            }
        },
    };
    let Some(kind) = kind else {
        return StepDeclaration {
            index: StepIndex::new(n),
            id,
            line: table.line,
            body: StepBody::NotRunnable(StepKind::Run),
        };
    };
    let place = Place::Step(n, kind);
    let mut fields = StepFields::default();
    for (key, value) in &table.entries {
        let name = key.value.as_str();
        match (kind, name) {
            (_, "kind" | "id") => {}
            (StepKind::WorktreeAdd, "name") => {
                fields.name = cx.template("name", value, n, scans);
            }
            (StepKind::WorktreeAdd, "repo") => {
                if let Some(text) = cx.string("repo", value) {
                    fields.repo = literal_repo(cx, text, value.line);
                }
            }
            (StepKind::Run | StepKind::Pane, "command") => {
                fields.command = read_command(cx, value);
            }
            (StepKind::Run | StepKind::Summon | StepKind::Pane, "cwd") => {
                fields.cwd = cx.template("cwd", value, n, scans);
            }
            (StepKind::Run, "outputs") => {
                fields.outputs = read_outputs(cx, value);
            }
            (StepKind::Summon, "harness") => {
                fields.harness = cx.template("harness", value, n, scans);
            }
            (StepKind::Summon | StepKind::Pane, "at") => {
                fields.at_present = true;
                match cx.string("at", value) {
                    Some("tab") => fields.at = Some(At::Tab),
                    Some("window") => fields.at = Some(At::Window),
                    Some("split") => fields.at = Some(At::Split),
                    Some(other) => {
                        cx.flag(value.line, Problem::BadAt(other.to_owned()));
                        fields.at_bad = true;
                    }
                    None => fields.at_bad = true,
                }
            }
            (StepKind::Summon | StepKind::Pane, "anchor") => {
                fields.anchor_line = Some(value.line);
                fields.anchor = cx
                    .string("anchor", value)
                    .map(|text| Located::new(text.to_owned(), value.line));
            }
            (StepKind::Summon | StepKind::Pane, "direction") => {
                fields.direction_line = Some(value.line);
                fields.direction = match cx.string("direction", value) {
                    Some("right") => Some(SplitDirection::Right),
                    Some("down") => Some(SplitDirection::Down),
                    Some("left") => Some(SplitDirection::Left),
                    Some("up") => Some(SplitDirection::Up),
                    Some(other) => {
                        cx.flag(value.line, Problem::BadDirection(other.to_owned()));
                        None
                    }
                    None => None,
                };
            }
            (StepKind::Summon | StepKind::Pane, "percent") => {
                fields.percent_line = Some(value.line);
                match &value.value {
                    AuthoredValue::Integer(number) => {
                        match u8::try_from(*number).ok().and_then(SplitPercent::new) {
                            Some(percent) => fields.percent = Some(percent),
                            None => cx.flag(value.line, Problem::BadPercent(*number)),
                        }
                    }
                    AuthoredValue::String(_)
                    | AuthoredValue::Boolean(_)
                    | AuthoredValue::Array(_)
                    | AuthoredValue::Table(_)
                    | AuthoredValue::Other => cx.wrong(name, value.line, Wanted::Integer),
                }
            }
            (StepKind::Summon | StepKind::Pane, "title") => {
                fields.title_line = Some(value.line);
                fields.title = cx.template("title", value, n, scans);
            }
            (StepKind::Summon, "prompt") => {
                fields.prompt = cx.template("prompt", value, n, scans);
            }
            (StepKind::Summon | StepKind::Pane, "focus") => match &value.value {
                AuthoredValue::Boolean(true) => fields.focus = true,
                AuthoredValue::Boolean(false) => cx.flag(value.line, Problem::FocusFalse),
                AuthoredValue::String(_)
                | AuthoredValue::Integer(_)
                | AuthoredValue::Array(_)
                | AuthoredValue::Table(_)
                | AuthoredValue::Other => cx.wrong(name, value.line, Wanted::Boolean),
            },
            (StepKind::Pane, "then") => match cx.string("then", value) {
                Some("close") => fields.then = PaneThen::Close,
                Some(other) => cx.flag(value.line, Problem::BadThen(other.to_owned())),
                None => {}
            },
            _ => cx.flag(
                key.line,
                Problem::UnknownField {
                    key: name.to_owned(),
                    place: place.clone(),
                    takes: step_keys(kind),
                },
            ),
        }
    }
    let need = |cx: &mut Checker, field: &'static str, present: bool| {
        if !present && table.get(field).is_none() {
            cx.flag(
                table.line,
                Problem::Needs {
                    place: place.clone(),
                    field,
                },
            );
        }
    };
    let layout = if matches!(kind, StepKind::Summon | StepKind::Pane) && !fields.at_bad {
        read_layout(cx, &fields, kind, n, scans, &need)
    } else {
        None
    };
    // A `summon` without `at` lands as Summon lands; anything else needs a complete layout.
    let layout_sound =
        !fields.at_bad && (layout.is_some() || (kind == StepKind::Summon && !fields.at_present));
    let body = match kind {
        StepKind::WorktreeAdd => {
            need(cx, "name", fields.name.is_some());
            match fields.name {
                Some(name) => StepBody::WorktreeAdd {
                    name,
                    repo: fields.repo,
                },
                None => StepBody::NotRunnable(kind),
            }
        }
        StepKind::Run => {
            need(cx, "command", fields.command.is_some());
            match fields.command {
                Some(command) => StepBody::Run {
                    command,
                    cwd: fields.cwd,
                    outputs: fields.outputs,
                },
                None => StepBody::NotRunnable(kind),
            }
        }
        StepKind::Summon => {
            need(cx, "harness", fields.harness.is_some());
            need(cx, "cwd", fields.cwd.is_some());
            match (fields.harness, fields.cwd) {
                (Some(harness), Some(cwd)) if layout_sound => StepBody::Summon {
                    harness,
                    cwd,
                    layout,
                    title: fields.title,
                    prompt: fields.prompt,
                    focus: fields.focus,
                },
                _ => StepBody::NotRunnable(kind),
            }
        }
        StepKind::Pane => {
            need(cx, "command", fields.command.is_some());
            match (fields.command, layout) {
                (Some(command), Some(layout)) => StepBody::Pane {
                    command,
                    cwd: fields.cwd,
                    layout,
                    title: fields.title,
                    then: fields.then,
                    focus: fields.focus,
                },
                _ => StepBody::NotRunnable(kind),
            }
        }
    };
    StepDeclaration {
        index: StepIndex::new(n),
        id,
        line: table.line,
        body,
    }
}

/// A valid `at`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum At {
    Tab,
    Window,
    Split,
}

struct StepFields {
    name: Option<Field>,
    repo: Option<Located<String>>,
    command: Option<Located<String>>,
    cwd: Option<Field>,
    outputs: Vec<ResultKey>,
    harness: Option<Field>,
    at: Option<At>,
    at_present: bool,
    at_bad: bool,
    anchor: Option<Located<String>>,
    anchor_line: Option<SourceLine>,
    direction: Option<SplitDirection>,
    direction_line: Option<SourceLine>,
    percent: Option<SplitPercent>,
    percent_line: Option<SourceLine>,
    title: Option<Field>,
    title_line: Option<SourceLine>,
    prompt: Option<Field>,
    focus: bool,
    then: PaneThen,
}

impl Default for StepFields {
    fn default() -> Self {
        Self {
            name: None,
            repo: None,
            command: None,
            cwd: None,
            outputs: Vec::new(),
            harness: None,
            at: None,
            at_present: false,
            at_bad: false,
            anchor: None,
            anchor_line: None,
            direction: None,
            direction_line: None,
            percent: None,
            percent_line: None,
            title: None,
            title_line: None,
            prompt: None,
            focus: false,
            then: PaneThen::KeepShell,
        }
    }
}

/// The layout a `summon` or `pane` Step's `at` and its companions declare, with F59, F60, F61
/// and the F10s of a split; `None` when there is no complete layout.
fn read_layout(
    cx: &mut Checker,
    fields: &StepFields,
    kind: StepKind,
    n: usize,
    scans: &[StepScan<'_>],
    need: &impl Fn(&mut Checker, &'static str, bool),
) -> Option<StepLayout> {
    let split_only = [
        ("anchor", fields.anchor_line),
        ("direction", fields.direction_line),
        ("percent", fields.percent_line),
    ];
    let flag_split_only = |cx: &mut Checker| {
        for (field, line) in split_only {
            if let Some(line) = line {
                cx.flag(line, Problem::NeedsSplit(field));
            }
        }
    };
    match fields.at {
        None => {
            if kind == StepKind::Pane {
                need(cx, "at", false);
            }
            flag_split_only(cx);
            if let (StepKind::Summon, Some(line)) = (kind, fields.title_line) {
                cx.flag(line, Problem::TitleWithoutTab);
            }
            None
        }
        Some(At::Tab) => {
            flag_split_only(cx);
            Some(StepLayout::Tab)
        }
        Some(At::Window) => {
            flag_split_only(cx);
            Some(StepLayout::Window)
        }
        Some(At::Split) => {
            need(cx, "anchor", fields.anchor.is_some());
            need(cx, "direction", fields.direction.is_some());
            if let Some(line) = fields.title_line {
                cx.flag(line, Problem::TitleWithoutTab);
            }
            let anchor = fields.anchor.as_ref().and_then(|anchor| {
                match anchor_fault(&anchor.value, n, scans) {
                    Some(fault) => {
                        cx.flag(
                            anchor.line,
                            Problem::BadAnchor {
                                anchor: anchor.value.clone(),
                                fault,
                            },
                        );
                        None
                    }
                    None => StepId::parse(&anchor.value).map(|id| Located::new(id, anchor.line)),
                }
            });
            Some(StepLayout::Split {
                anchor: anchor?,
                direction: fields.direction?,
                percent: fields.percent,
            })
        }
    }
}

/// Why `anchor` cannot be the pane another Step opens beside, from Step `n`'s place in the file.
fn anchor_fault(anchor: &str, n: usize, scans: &[StepScan<'_>]) -> Option<AnchorFault> {
    let Some(scan) = scans.iter().find(|scan| {
        scan.id
            .as_ref()
            .is_some_and(|(id, _)| id.as_str() == anchor)
    }) else {
        return Some(AnchorFault::NoStep);
    };
    if scan.index == n {
        return Some(AnchorFault::ThisStep);
    }
    if scan.index > n {
        return Some(AnchorFault::LaterStep);
    }
    match scan.kind {
        Some(kind @ (StepKind::WorktreeAdd | StepKind::Run)) => {
            Some(AnchorFault::OpensNoPane(kind))
        }
        Some(StepKind::Summon | StepKind::Pane) | None => None,
    }
}

fn literal_repo(cx: &mut Checker, text: &str, line: SourceLine) -> Option<Located<String>> {
    if let Some(problem) = value_problems(ValueField::Repo, text) {
        cx.flag(
            line,
            Problem::Value {
                field: ValueField::Repo,
                problem,
                value: text.to_owned(),
                source: None,
            },
        );
        return None;
    }
    Some(Located::new(text.to_owned(), line))
}

fn read_command(cx: &mut Checker, entry: &Located<AuthoredValue>) -> Option<Located<String>> {
    let text = cx.string("command", entry)?;
    if text.is_empty() {
        cx.flag(
            entry.line,
            Problem::Empty {
                field: "command".to_owned(),
            },
        );
        return None;
    }
    if text.len() > COMMAND_MAX_BYTES {
        cx.flag(
            entry.line,
            Problem::TooLong {
                field: "command".to_owned(),
                max: COMMAND_MAX_BYTES,
                bytes: true,
            },
        );
        return None;
    }
    if text.contains('\0') {
        cx.flag(entry.line, Problem::CommandNul);
        return None;
    }
    Some(Located::new(text.to_owned(), entry.line))
}

fn read_outputs(cx: &mut Checker, entry: &Located<AuthoredValue>) -> Vec<ResultKey> {
    let AuthoredValue::Array(items) = &entry.value else {
        cx.wrong("outputs", entry.line, Wanted::Strings);
        return Vec::new();
    };
    if items.len() > OUTPUTS_MAX {
        cx.flag(
            entry.line,
            Problem::TooMany {
                limit: Limit::Outputs,
                max: OUTPUTS_MAX,
            },
        );
    }
    let mut keys: Vec<ResultKey> = Vec::new();
    for item in items {
        let AuthoredValue::String(text) = &item.value else {
            cx.wrong("outputs", entry.line, Wanted::Strings);
            return Vec::new();
        };
        match ResultKey::parse(text) {
            None => cx.flag(entry.line, Problem::BadId(text.clone())),
            Some(key) if keys.contains(&key) => cx.flag(
                entry.line,
                Problem::DuplicateId {
                    id: text.clone(),
                    first: entry.line,
                },
            ),
            Some(key) => keys.push(key),
        }
    }
    keys
}

/// F17: two (Step, Result) pairs that spell one environment variable.
fn collisions(cx: &mut Checker, scans: &[StepScan<'_>]) {
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for scan in scans {
        let Some((id, line)) = &scan.id else {
            continue;
        };
        for result in scan.results() {
            let name = format!(
                "AGENTLEMANCER_STEP_{}_{}",
                id.env_suffix(),
                result.to_ascii_uppercase()
            );
            let pair = format!("{id}.{result}");
            if let Some(first) = names.get(&name) {
                if *first != pair {
                    cx.flag(
                        *line,
                        Problem::EnvCollision {
                            name,
                            a: first.clone(),
                            b: pair,
                            line: *line,
                        },
                    );
                }
            } else {
                names.insert(name, pair);
            }
        }
    }
}

/// Every ★ field of a runnable Step, with the rule its value is judged as.
fn star_fields(step: &StepDeclaration) -> Vec<(ValueField, &Field)> {
    match &step.body {
        StepBody::WorktreeAdd { name, .. } => vec![(ValueField::Name, name)],
        StepBody::Run { cwd, .. } => cwd.iter().map(|field| (ValueField::Cwd, field)).collect(),
        StepBody::Summon {
            harness,
            cwd,
            title,
            prompt,
            ..
        } => {
            let mut fields = vec![(ValueField::Harness, harness), (ValueField::Cwd, cwd)];
            fields.extend(title.iter().map(|field| (ValueField::Title, field)));
            fields.extend(prompt.iter().map(|field| (ValueField::Prompt, field)));
            fields
        }
        StepBody::Pane { cwd, title, .. } => {
            let mut fields: Vec<(ValueField, &Field)> =
                cwd.iter().map(|field| (ValueField::Cwd, field)).collect();
            fields.extend(title.iter().map(|field| (ValueField::Title, field)));
            fields
        }
        StepBody::NotRunnable(_) => Vec::new(),
    }
}

/// One way a ★ field made only of choices can be filled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filling {
    /// The filled-in value.
    pub value: String,
    /// The 1-based choice of each referenced choices Input, in declaration order.
    pub picks: Picks,
}

/// The 1-based choice of each referenced choices Input, in declaration order, with its id.
type Picks = Vec<(usize, String)>;

/// One filling of several templates at once: each template's value, and the choices behind them.
type Combination = (Vec<String>, Picks);

/// A prompt refusal's first failing pair: its refusal, Harness spelling, prompt, choices and the
/// count of other combinations that fail the same way.
type RefusalGroup = (PromptRefusal, String, String, Picks, usize);

/// Every filling of `template` decidable before any input, at most `cap`: `None` when it holds a
/// reference to a text Input or to a Result, or has more combinations than `cap`.
#[must_use]
pub fn fillings(
    inputs: &[InputDeclaration],
    template: &super::definition::Template,
    cap: usize,
) -> Option<Vec<Filling>> {
    let all = fillings_of(inputs, &[template], cap)?;
    Some(
        all.into_iter()
            .filter_map(|(values, picks)| {
                let [value] = <[String; 1]>::try_from(values).ok()?;
                Some(Filling { value, picks })
            })
            .collect(),
    )
}

/// Every filling of several templates at once over the **union** of the choices Inputs they
/// reference (each distinct Input once, the first declared varying slowest), at most `cap`:
/// each filling is the templates' values in order and the 1-based choice of each Input.
fn fillings_of(
    inputs: &[InputDeclaration],
    templates: &[&super::definition::Template],
    cap: usize,
) -> Option<Vec<Combination>> {
    let mut used: Vec<&InputDeclaration> = Vec::new();
    for template in templates {
        for segment in template.references() {
            match segment {
                Segment::Result { .. } => return None,
                Segment::Input(id) => {
                    let declaration = inputs.iter().find(|input| &input.id == id)?;
                    if !matches!(declaration.kind, InputKind::Choices(_)) {
                        return None;
                    }
                    if !used.iter().any(|seen| seen.id == declaration.id) {
                        used.push(declaration);
                    }
                }
                Segment::Literal(_) => {}
            }
        }
    }
    used.sort_by_key(|declaration| {
        inputs
            .iter()
            .position(|input| input.id == declaration.id)
            .unwrap_or(usize::MAX)
    });
    let sizes: Vec<usize> = used
        .iter()
        .map(|declaration| match &declaration.kind {
            InputKind::Choices(values) => values.len(),
            InputKind::Text => 1,
        })
        .collect();
    let mut total: usize = 1;
    for size in &sizes {
        total = total.checked_mul(*size)?;
        if total > cap {
            return None;
        }
    }
    let mut out = Vec::with_capacity(total);
    for mut combination in 0..total {
        let mut picks = vec![0_usize; used.len()];
        for at in (0..used.len()).rev() {
            picks[at] = combination % sizes[at];
            combination /= sizes[at];
        }
        let mut values = Vec::with_capacity(templates.len());
        for template in templates {
            let value = template
                .fill(|segment| match segment {
                    Segment::Input(id) => {
                        let at = used.iter().position(|declaration| &declaration.id == id)?;
                        match &used[at].kind {
                            InputKind::Choices(choices) => choices.get(picks[at]).cloned(),
                            InputKind::Text => None,
                        }
                    }
                    Segment::Result { .. } | Segment::Literal(_) => None,
                })
                .ok()?;
            values.push(value);
        }
        out.push((
            values,
            used.iter()
                .zip(&picks)
                .map(|(declaration, pick)| (pick + 1, declaration.id.to_string()))
                .collect(),
        ));
    }
    Some(out)
}

/// One finding per ★ field and rule, from the first filling that fails it.
fn grouped<K: PartialEq + Clone>(
    verdicts: impl IntoIterator<Item = (K, Filling)>,
) -> Vec<(K, Filling, usize)> {
    let mut groups: Vec<(K, Filling, usize)> = Vec::new();
    for (key, filling) in verdicts {
        if let Some(group) = groups.iter_mut().find(|group| group.0 == key) {
            group.2 += 1;
        } else {
            groups.push((key, filling, 0));
        }
    }
    groups
}

fn source_of(filling: &Filling, others: usize) -> Option<FillingSource> {
    (!filling.picks.is_empty()).then(|| FillingSource {
        picks: filling.picks.clone(),
        others,
    })
}

/// The fixed gate's value pass: every ★ field decidable before any input, judged by
/// [`value_problems`] for every filling, then every (Harness, prompt) pair by `judge`.
fn fixed_values(definition: &SpellDefinition, judge: PromptJudge) -> Vec<Finding> {
    let mut findings = Vec::new();
    for step in &definition.steps {
        for (rule, field) in star_fields(step) {
            let Some(all) = fillings(&definition.inputs, &field.template, FILLINGS_MAX) else {
                continue;
            };
            let failing = all.into_iter().filter_map(|filling| {
                value_problems(rule, &filling.value).map(|problem| (problem, filling))
            });
            // A Harness that is exactly one reference to a choices Input is judged where the choice
            // is written: the invalid value is in that list, not in the field that names the Input.
            let line = match (rule, field.template.segments()) {
                (ValueField::Harness, [Segment::Input(id)]) => definition
                    .input(id)
                    .map_or(field.line, |input| input.choices_line),
                _ => field.line,
            };
            for (problem, filling, others) in grouped(failing) {
                findings.push(Finding::at(
                    line,
                    Problem::Value {
                        field: rule,
                        problem,
                        value: filling.value.clone(),
                        source: source_of(&filling, others),
                    },
                ));
            }
        }
        if let StepBody::Summon {
            harness,
            prompt: Some(prompt),
            ..
        } = &step.body
        {
            findings.extend(fixed_prompt_pairs(definition, harness, prompt, judge));
        }
    }
    findings
}

/// F64 at the fixed gate: the combinations of the union of the choices Inputs `harness` and
/// `prompt` reference (at most [`FILLINGS_MAX`]), each pair whose parts pass [`value_problems`]
/// asked of `judge`; one finding per reading, from its first failing combination.
fn fixed_prompt_pairs(
    definition: &SpellDefinition,
    harness: &Field,
    prompt: &Field,
    judge: PromptJudge,
) -> Vec<Finding> {
    let Some(all) = fillings_of(
        &definition.inputs,
        &[&harness.template, &prompt.template],
        FILLINGS_MAX,
    ) else {
        return Vec::new();
    };
    let mut groups: Vec<RefusalGroup> = Vec::new();
    for (values, picks) in all {
        let [spelling, text] = values.as_slice() else {
            continue;
        };
        if value_problems(ValueField::Harness, spelling).is_some()
            || value_problems(ValueField::Prompt, text).is_some()
        {
            continue;
        }
        let Some(kind) = harness_kind(spelling) else {
            continue;
        };
        let Some(refusal) = judge(kind, text) else {
            continue;
        };
        if let Some(group) = groups.iter_mut().find(|group| group.0 == refusal) {
            group.4 += 1;
        } else {
            groups.push((refusal, spelling.clone(), text.clone(), picks, 0));
        }
    }
    groups
        .into_iter()
        .map(|(refusal, harness, prompt_text, picks, others)| {
            Finding::at(
                prompt.line,
                Problem::PromptRefused {
                    harness,
                    prompt: prompt_text,
                    refusal,
                    source: (!picks.is_empty()).then_some(FillingSource { picks, others }),
                },
            )
        })
        .collect()
}

/// The distinct branch names the fixed gate asks git about, in enumeration order, at most
/// [`BRANCH_QUESTIONS_MAX`].
#[must_use]
pub fn branch_names(definition: &SpellDefinition) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for step in &definition.steps {
        if let StepBody::WorktreeAdd { name, .. } = &step.body
            && let Some(all) = fillings(&definition.inputs, &name.template, FILLINGS_MAX)
        {
            for filling in all {
                if value_problems(ValueField::Name, &filling.value).is_none()
                    && !names.contains(&filling.value)
                    && names.len() < BRANCH_QUESTIONS_MAX
                {
                    names.push(filling.value);
                }
            }
        }
    }
    names
}

/// The fixed gate's branch-name findings from git's `answers` (a name with no answer is left to the
/// answered gate).
#[must_use]
pub fn branch_findings(
    definition: &SpellDefinition,
    answers: &BTreeMap<String, BranchAnswer>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for step in &definition.steps {
        let StepBody::WorktreeAdd { name, .. } = &step.body else {
            continue;
        };
        let Some(all) = fillings(&definition.inputs, &name.template, FILLINGS_MAX) else {
            continue;
        };
        let failing = all.into_iter().filter_map(|filling| {
            let answer = answers.get(&filling.value)?;
            let problem = branch_problem(&filling.value, answer)?;
            Some((std::mem::discriminant(&problem), (problem, filling)))
        });
        let mut groups: Vec<(std::mem::Discriminant<Problem>, Problem, Filling, usize)> =
            Vec::new();
        for (key, (problem, filling)) in failing {
            if let Some(group) = groups.iter_mut().find(|group| group.0 == key) {
                group.3 += 1;
            } else {
                groups.push((key, problem, filling, 0));
            }
        }
        for (_, problem, filling, others) in groups {
            let problem = match source_of(&filling, others) {
                Some(source) => problem.with_source(source),
                None => problem,
            };
            findings.push(Finding::at(name.line, problem));
        }
    }
    findings
}

/// A branch name an Answer made, still to be asked of git.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchQuestion {
    /// The Step whose `name` it is.
    pub step: StepIndex,
    /// The `name` field's line.
    pub line: SourceLine,
    /// The filled-in name.
    pub name: String,
    /// The Step's literal `repo`, when it has one.
    pub repo: Option<String>,
}

/// The answered gate's pure half.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnsweredCheck {
    /// Value findings, in Step order.
    pub findings: Vec<Finding>,
    /// Every fully resolved name, to be asked of git unless the fixed gate already did.
    pub questions: Vec<BranchQuestion>,
}

/// Judges the Answers (in declaration order): every ★ field whose references are only Inputs and
/// literals is filled and checked by [`value_problems`]; one that references a Result waits for its
/// consumer.
#[must_use]
pub fn check_answers(
    definition: &SpellDefinition,
    answers: &[String],
    judge: PromptJudge,
) -> AnsweredCheck {
    let mut findings = Vec::new();
    let mut questions = Vec::new();
    for step in &definition.steps {
        let repo = match &step.body {
            StepBody::WorktreeAdd { repo, .. } => repo.as_ref().map(|repo| repo.value.clone()),
            StepBody::Run { .. }
            | StepBody::Summon { .. }
            | StepBody::Pane { .. }
            | StepBody::NotRunnable(_) => None,
        };
        for (rule, field) in star_fields(step) {
            let Some(value) = fill_with_answers(definition, answers, &field.template) else {
                continue;
            };
            match value_problems(rule, &value) {
                Some(problem) => findings.push(Finding::at(
                    field.line,
                    Problem::Value {
                        field: rule,
                        problem,
                        value,
                        source: None,
                    },
                )),
                // Every fully resolved name the fixed gate did not ask (its quota, or an Answer made
                // it) is queued here, literals included: nothing escapes both gates (F-7).
                None if rule == ValueField::Name => {
                    questions.push(BranchQuestion {
                        step: step.index,
                        line: field.line,
                        name: value,
                        repo: repo.clone(),
                    });
                }
                None => {}
            }
        }
        if let StepBody::Summon {
            harness,
            prompt: Some(prompt),
            ..
        } = &step.body
            && let (Some(spelling), Some(text)) = (
                fill_with_answers(definition, answers, &harness.template),
                fill_with_answers(definition, answers, &prompt.template),
            )
            && value_problems(ValueField::Harness, &spelling).is_none()
            && value_problems(ValueField::Prompt, &text).is_none()
            && let Some(kind) = harness_kind(&spelling)
            && let Some(refusal) = judge(kind, &text)
        {
            findings.push(Finding::at(
                prompt.line,
                Problem::PromptRefused {
                    harness: spelling,
                    prompt: text,
                    refusal,
                    source: None,
                },
            ));
        }
    }
    AnsweredCheck {
        findings,
        questions,
    }
}

/// `template` filled with the Answers; `None` when it references a Result.
fn fill_with_answers(
    definition: &SpellDefinition,
    answers: &[String],
    template: &super::definition::Template,
) -> Option<String> {
    template
        .fill(|segment| match segment {
            Segment::Input(id) => {
                let at = definition.inputs.iter().position(|input| &input.id == id)?;
                answers.get(at).cloned()
            }
            Segment::Result { .. } | Segment::Literal(_) => None,
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::HarnessKind;
    use crate::spell::definition::Template;

    fn template(text: &str) -> Template {
        match Template::parse(text) {
            Ok(template) => template,
            Err(fault) => panic!("{text:?}: {fault:?}"),
        }
    }

    fn input(id: &str, choices: Option<&[&str]>, line: usize) -> InputDeclaration {
        InputDeclaration {
            id: InputId::parse(id).unwrap_or_else(|| panic!("{id}")),
            label: id.to_owned(),
            kind: choices.map_or(InputKind::Text, |values| {
                InputKind::Choices(values.iter().map(|v| (*v).to_owned()).collect())
            }),
            line: SourceLine::new(line),
            choices_line: SourceLine::new(line + 2),
        }
    }

    fn field(text: &str, line: usize) -> Field {
        Field {
            template: template(text),
            line: SourceLine::new(line),
        }
    }

    fn definition(inputs: Vec<InputDeclaration>, steps: Vec<StepBody>) -> SpellDefinition {
        SpellDefinition {
            source: SpellId::new(PathBuf::from("/spells/x.toml")),
            name: SpellName::from_authored("X"),
            key: None,
            glyph: None,
            inputs,
            steps: steps
                .into_iter()
                .enumerate()
                .map(|(at, body)| StepDeclaration {
                    index: StepIndex::new(at + 1),
                    id: None,
                    line: SourceLine::new(20 + at),
                    body,
                })
                .collect(),
        }
    }

    use std::path::PathBuf;

    fn summon(harness: Field, cwd: Field) -> StepBody {
        StepBody::Summon {
            harness,
            cwd,
            layout: None,
            title: None,
            prompt: None,
            focus: false,
        }
    }

    fn no_judge(_: HarnessKind, _: &str) -> Option<PromptRefusal> {
        None
    }

    /// A scripted judge: opencode refuses a leading `/`; claude refuses the whole prompt `update`.
    fn judge(kind: HarnessKind, prompt: &str) -> Option<PromptRefusal> {
        match kind {
            HarnessKind::Opencode => prompt.starts_with('/').then_some(PromptRefusal::SlashFirst),
            HarnessKind::ClaudeCode => (prompt == "update").then_some(PromptRefusal::CommandName),
            HarnessKind::Omp => None,
        }
    }

    fn prompted(harness: &str, prompt: &str) -> StepBody {
        StepBody::Summon {
            harness: field(harness, 11),
            cwd: field("/tmp", 12),
            layout: None,
            title: None,
            prompt: Some(field(prompt, 13)),
            focus: false,
        }
    }

    #[test]
    fn the_fixed_gate_judges_each_harness_and_prompt_pair_once_per_reading_at_the_prompt_line() {
        let def = definition(
            vec![
                input("who", Some(&["claude", "opencode", "omp"]), 4),
                input("what", Some(&["fine", "/help", "update"]), 8),
            ],
            vec![prompted("{input.who}", "{input.what}")],
        );
        let rendered: Vec<String> = fixed_values(&def, judge)
            .iter()
            .map(|f| f.render("x.toml", crate::lexicon::Words::Necromancer))
            .collect();
        assert_eq!(
            rendered,
            [
                "x.toml:13: `prompt` \"update\" is the name of a claude command, which claude would run instead of starting a session (choice 1 of input who and choice 3 of input what) — write more than that name, or remove prompt",
                "x.toml:13: `prompt` starts with \"/\", which opencode leaves in its input box without sending it (choice 2 of input who and choice 2 of input what) — start the prompt with other text, or remove prompt",
            ]
        );
        let literal = definition(vec![], vec![prompted("opencode", "/help")]);
        assert_eq!(fixed_values(&literal, judge).len(), 1);
        let fine = definition(vec![], vec![prompted("omp", "/help")]);
        assert_eq!(fixed_values(&fine, judge), []);
    }

    #[test]
    fn a_text_fed_pair_waits_and_an_invalid_part_is_not_judged_twice() {
        let text = definition(
            vec![input("q", None, 4)],
            vec![prompted("claude", "{input.q}")],
        );
        assert_eq!(fixed_values(&text, judge), []);
        let asked = check_answers(&text, &["update".to_owned()], judge);
        assert_eq!(asked.findings.len(), 1, "{asked:?}");
        assert_eq!(asked.findings[0].line.map(SourceLine::get), Some(13));
        assert_eq!(
            check_answers(&text, &["update please".to_owned()], judge).findings,
            []
        );
        // A Harness that is no Harness is F24's, not the judge's.
        let bad = definition(vec![], vec![prompted("emacs", "update")]);
        let findings = fixed_values(&bad, judge);
        assert_eq!(findings.len(), 1);
        assert!(matches!(findings[0].problem, Problem::Value { .. }));
    }

    #[test]
    fn fillings_vary_the_first_declared_input_slowest_and_are_bounded() {
        let inputs = vec![
            input("a", Some(&["x", "y"]), 4),
            input("b", Some(&["1", "2", "3"]), 8),
        ];
        let all = fillings(&inputs, &template("{input.b}-{input.a}"), FILLINGS_MAX)
            .unwrap_or_else(|| panic!("six fillings"));
        let values: Vec<&str> = all.iter().map(|f| f.value.as_str()).collect();
        assert_eq!(values, ["1-x", "2-x", "3-x", "1-y", "2-y", "3-y"]);
        assert_eq!(all[4].picks, [(2, "a".to_owned()), (2, "b".to_owned())]);
        assert_eq!(fillings(&inputs, &template("{input.a}{input.b}"), 5), None);
        let literal = fillings(&inputs, &template("fixed"), FILLINGS_MAX)
            .unwrap_or_else(|| panic!("one filling"));
        assert_eq!(literal.len(), 1);
        assert_eq!(literal[0].picks.len(), 0);
    }

    #[test]
    fn a_text_input_or_a_result_leaves_a_field_to_the_answered_gate_or_its_consumer() {
        let inputs = vec![input("t", None, 4), input("c", Some(&["x"]), 8)];
        assert_eq!(
            fillings(&inputs, &template("{input.t}"), FILLINGS_MAX),
            None
        );
        assert_eq!(
            fillings(&inputs, &template("{input.c}{steps.a.b}"), FILLINGS_MAX),
            None
        );
        assert_eq!(
            fillings(&inputs, &template("{input.gone}"), FILLINGS_MAX),
            None
        );
    }

    #[test]
    fn the_fixed_gate_judges_every_filling_once_per_rule_and_names_the_choices() {
        let inputs = vec![input("h", Some(&["om", "vi", "vx"]), 4)];
        let def = definition(
            inputs,
            vec![summon(field("{input.h}p", 11), field("~/x", 12))],
        );
        let findings = fixed_values(&def, no_judge);
        let rendered: Vec<String> = findings
            .iter()
            .map(|f| f.render("x.toml", crate::lexicon::Words::Necromancer))
            .collect();
        assert_eq!(
            rendered[0],
            "x.toml:11: \"vip\" is not a Harness (choice 2 of input h and 1 other combination) — use claude, opencode or omp"
        );
        assert!(
            rendered[1].starts_with("x.toml:12: `cwd` begins with ~"),
            "{rendered:?}"
        );
    }

    #[test]
    fn a_harness_naming_one_choices_input_is_judged_where_the_choice_is_written() {
        let def = definition(
            vec![input("agent", Some(&["claude", "emacs"]), 4)],
            vec![summon(field("{input.agent}", 11), field("/tmp", 12))],
        );
        let findings = fixed_values(&def, no_judge);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].line.map(SourceLine::get), Some(6));
    }

    #[test]
    fn branch_findings_use_git_s_answer_then_the_slug_and_skip_unanswered_names() {
        let def = definition(
            vec![input("k", Some(&["fix", "+", "a..b", "unasked"]), 4)],
            vec![StepBody::WorktreeAdd {
                name: field("{input.k}", 11),
                repo: None,
            }],
        );
        assert_eq!(branch_names(&def), ["fix", "+", "a..b", "unasked"]);
        let answers = BTreeMap::from([
            ("fix".to_owned(), BranchAnswer::Valid),
            ("+".to_owned(), BranchAnswer::Valid),
            ("a..b".to_owned(), BranchAnswer::Invalid),
        ]);
        let findings = branch_findings(&def, &answers);
        assert_eq!(findings.len(), 2);
        assert!(matches!(
            findings[0].problem,
            Problem::EmptySlug { .. } | Problem::BadBranch { .. }
        ));
        assert!(
            findings
                .iter()
                .all(|f| f.line.map(SourceLine::get) == Some(11))
        );
    }

    #[test]
    fn the_answered_gate_fills_input_only_fields_and_leaves_results_to_their_consumer() {
        let def = definition(
            vec![input("branch", None, 4), input("agent", None, 8)],
            vec![
                StepBody::WorktreeAdd {
                    name: field("{input.branch}", 11),
                    repo: None,
                },
                summon(field("{input.agent}", 12), field("{steps.wt.path}", 13)),
            ],
        );
        let checked = check_answers(&def, &["feat/x".to_owned(), "vim".to_owned()], no_judge);
        assert_eq!(checked.findings.len(), 1, "{checked:?}");
        assert_eq!(checked.findings[0].line.map(SourceLine::get), Some(12));
        assert_eq!(checked.questions.len(), 1);
        assert_eq!(checked.questions[0].name, "feat/x");
        let empty_slug = check_answers(&def, &["+".to_owned(), "omp".to_owned()], no_judge);
        assert_eq!(empty_slug.findings.len(), 0);
        assert_eq!(empty_slug.questions[0].name, "+");
    }

    #[test]
    fn a_literal_name_beyond_the_fixed_quota_is_still_asked_at_the_answered_gate() {
        // Sixteen distinct choice names fill the fixed gate's quota; the literal that follows is
        // never in `branch_names`, so only the answered gate can ask git about it.
        let choices: Vec<String> = (0..BRANCH_QUESTIONS_MAX).map(|n| format!("c{n}")).collect();
        let refs: Vec<&str> = choices.iter().map(String::as_str).collect();
        let def = definition(
            vec![input("k", Some(&refs), 4)],
            vec![
                StepBody::WorktreeAdd {
                    name: field("{input.k}", 11),
                    repo: None,
                },
                StepBody::WorktreeAdd {
                    name: field("late", 12),
                    repo: None,
                },
            ],
        );
        let asked = branch_names(&def);
        assert_eq!(asked.len(), BRANCH_QUESTIONS_MAX);
        assert!(!asked.contains(&"late".to_owned()));
        let checked = check_answers(&def, &["c0".to_owned()], no_judge);
        assert!(
            checked
                .questions
                .iter()
                .any(|question| question.name == "late"),
            "{checked:?}"
        );
    }
}

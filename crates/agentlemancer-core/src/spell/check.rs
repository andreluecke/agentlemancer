//! The shared checker (ADR-0057, G6): one pure pass from a located document to a definition and its
//! findings, used by the cockpit's cast, `gentle spell check` and doctor. What needs a process (a
//! repository, a branch name, the login-shell composer) is *asked* by the binary crate through the
//! questions this module poses and judged here again, so every gate speaks with one wording.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::catalog::{GlyphRefusal, SpellKey};
use super::definition::{
    FIELD_MAX_BYTES, Field, REFERENCES_PER_FIELD, REFERENCES_PER_FILE, ResultKey, Segment, StepId,
    StepKind, Template, TemplateFault, is_id,
};
use super::document::{AuthoredTable, AuthoredValue, Located, SourceLine};
use crate::domain::InertText;
use crate::lexicon::{Term, Words};
use crate::ports::PromptRefusal;
use crate::worktree_path::Slug;

/// The most Inputs a Spell file may declare.
pub const INPUTS_MAX: usize = 8;
/// The most Steps a Spell file may declare.
pub const STEPS_MAX: usize = 16;
/// The most choices one Input may offer.
pub const CHOICES_MAX: usize = 16;
/// The most Unicode scalar values one choice may hold.
pub const CHOICE_MAX_CHARS: usize = 256;
/// The most Result keys one `run` Step may declare.
pub const OUTPUTS_MAX: usize = 16;
/// The most Unicode scalar values an envelope `name` or an Input `label` may hold.
pub const NAME_MAX_CHARS: usize = 64;
/// The most bytes a Spell file may hold.
pub const FILE_MAX_BYTES: usize = 65_536;
/// The most fillings of one ★ field enumerated at the fixed gate.
pub const FILLINGS_MAX: usize = 64;
/// The most Unicode scalar values a `title` may hold after filling.
pub const TITLE_MAX_CHARS: usize = 64;
/// The most distinct branch names one file asks git about at the fixed gate.
pub const BRANCH_QUESTIONS_MAX: usize = 16;

pub(super) const SPELL_KEYS: &str = "version, name, key, glyph, inputs, steps";
pub(super) const INPUT_KEYS: &str = "id, label, choices";

/// The keys a Step of `kind` takes.
#[must_use]
pub const fn step_keys(kind: StepKind) -> &'static str {
    match kind {
        StepKind::WorktreeAdd => "kind, id, name, repo",
        StepKind::Run => "kind, id, command, cwd, outputs",
        StepKind::Summon => {
            "kind, id, harness, cwd, at, direction, percent, anchor, title, focus, prompt"
        }
        StepKind::Pane => {
            "kind, id, command, cwd, title, at, direction, anchor, then, percent, focus"
        }
    }
}

/// Where in a file a finding's subject sits, as words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// The envelope.
    Spell,
    /// The 1-based Input.
    Input(usize),
    /// The 1-based Step of a kind.
    Step(usize, StepKind),
    /// The 1-based Step whose kind is not known.
    StepBare(usize),
}

impl Place {
    fn words(&self, words: Words) -> String {
        match self {
            Self::Spell => format!("the {}", Term::Spell.display(words)),
            Self::Input(n) => format!("input {n}"),
            Self::Step(n, kind) => format!("step {n} ({})", kind.spelling()),
            Self::StepBare(n) => format!("step {n}"),
        }
    }
}

/// The TOML type a field must have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// A string.
    String,
    /// An integer.
    Integer,
    /// `true` or `false`.
    Boolean,
    /// A list of strings.
    Strings,
    /// A list of `[[…]]` tables.
    Tables(&'static str),
}

/// A bounded count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// Inputs.
    Inputs,
    /// Steps.
    Steps,
    /// Choices of one Input.
    Choices,
    /// Output keys of one Step.
    Outputs,
    /// References in one field.
    FieldReferences,
    /// References in the file.
    FileReferences,
}

impl Limit {
    const fn what(self) -> &'static str {
        match self {
            Self::Inputs => "inputs",
            Self::Steps => "steps",
            Self::Choices => "choices",
            Self::Outputs => "outputs",
            Self::FieldReferences => "references in this field",
            Self::FileReferences => "references in the file",
        }
    }
}

/// What is wrong with one choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceFault {
    /// No characters.
    Empty,
    /// More than [`CHOICE_MAX_CHARS`] characters.
    TooLong,
    /// A NUL.
    Nul,
}

/// Which choices made a filling (`(choice <n> of input <id> …)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FillingSource {
    /// The 1-based choice of each referenced choices Input, in declaration order.
    pub picks: Vec<(usize, String)>,
    /// How many other fillings fail the same rule.
    pub others: usize,
}

impl FillingSource {
    fn suffix(&self) -> String {
        let mut out = String::from(" (");
        for (at, (choice, input)) in self.picks.iter().enumerate() {
            if at > 0 {
                out.push_str(" and ");
            }
            let _ = write!(
                out,
                "choice {choice} of input {}",
                InertText::from_untrusted(input).as_str()
            );
        }
        if self.others > 0 {
            let _ = write!(
                out,
                " and {} other combination{}",
                self.others,
                if self.others == 1 { "" } else { "s" }
            );
        }
        out.push(')');
        out
    }
}

/// The ★ field a value is judged as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueField {
    /// `summon.harness`.
    Harness,
    /// `run.cwd`, `summon.cwd` or `pane.cwd`.
    Cwd,
    /// `worktree.add.repo`.
    Repo,
    /// `worktree.add.name`.
    Name,
    /// `summon.title` or `pane.title`.
    Title,
    /// `summon.prompt`.
    Prompt,
}

impl ValueField {
    /// The field's TOML name.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Harness => "harness",
            Self::Cwd => "cwd",
            Self::Repo => "repo",
            Self::Name => "name",
            Self::Title => "title",
            Self::Prompt => "prompt",
        }
    }
}

/// Why an `anchor` names no usable earlier pane (F61).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorFault {
    /// No Step has that id.
    NoStep,
    /// The Step itself.
    ThisStep,
    /// A Step that comes later.
    LaterStep,
    /// An earlier Step of a kind that opens no pane.
    OpensNoPane(StepKind),
}

/// A refusal the consumer makes from a value alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueProblem {
    /// More than [`FIELD_MAX_BYTES`] bytes (F41).
    TooLong,
    /// A NUL (F34).
    Nul,
    /// Empty (F33).
    Empty,
    /// Not `claude`, `opencode` or `omp` (F24).
    NotHarness,
    /// Begins with `~` (F25).
    Tilde,
    /// A control character in a title (F55).
    Control,
    /// A title of more than [`TITLE_MAX_CHARS`] characters (F65).
    TitleLong,
}

/// The Harness spellings a Spell file takes.
pub const HARNESS_TOKENS: [&str; 3] = ["claude", "opencode", "omp"];

/// The Harness a Spell file's token spells, or `None` for anything else. One total mapping beside
/// [`HARNESS_TOKENS`]; core's prompt judging never sees a token that is not one.
#[must_use]
pub fn harness_kind(token: &str) -> Option<crate::domain::HarnessKind> {
    use crate::domain::HarnessKind;
    match token {
        "claude" => Some(HarnessKind::ClaudeCode),
        "opencode" => Some(HarnessKind::Opencode),
        "omp" => Some(HarnessKind::Omp),
        _ => None,
    }
}

/// The intrinsic part of the consumer's refusals, from one value (ADR-0057 "one value rule"):
/// what no repository, remote or folder can change. `None` means nothing is wrong with the value
/// alone. A branch name's syntax and empty slug are judged by [`branch_problem`] after git has
/// answered, in the order creation planning judges them.
#[must_use]
pub fn value_problems(field: ValueField, value: &str) -> Option<ValueProblem> {
    if value.len() > FIELD_MAX_BYTES {
        return Some(ValueProblem::TooLong);
    }
    if value.contains('\0') {
        return Some(ValueProblem::Nul);
    }
    if value.is_empty() {
        return Some(ValueProblem::Empty);
    }
    match field {
        ValueField::Harness => {
            (!HARNESS_TOKENS.contains(&value)).then_some(ValueProblem::NotHarness)
        }
        ValueField::Cwd | ValueField::Repo => value.starts_with('~').then_some(ValueProblem::Tilde),
        ValueField::Title => {
            if value.chars().any(char::is_control) {
                Some(ValueProblem::Control)
            } else {
                (value.chars().count() > TITLE_MAX_CHARS).then_some(ValueProblem::TitleLong)
            }
        }
        ValueField::Name | ValueField::Prompt => None,
    }
}

/// What git said of a branch name: its syntax verdict, or why it could not be asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchAnswer {
    /// `check-ref-format --branch` accepted it.
    Valid,
    /// It refused.
    Invalid,
    /// It could not be asked.
    Unavailable(String),
}

/// A branch name judged after git's answer: syntax first, then the empty slug, as creation plans.
#[must_use]
pub fn branch_problem(name: &str, answer: &BranchAnswer) -> Option<Problem> {
    match answer {
        BranchAnswer::Invalid => Some(Problem::BadBranch {
            name: name.to_owned(),
            unavailable: None,
            source: None,
        }),
        BranchAnswer::Unavailable(why) => Some(Problem::BadBranch {
            name: name.to_owned(),
            unavailable: Some(why.clone()),
            source: None,
        }),
        BranchAnswer::Valid => Slug::of(name).is_none().then(|| Problem::EmptySlug {
            name: name.to_owned(),
            source: None,
        }),
    }
}

/// One problem a Spell file or its cast has, without its place.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    missing_docs,
    reason = "each variant is one row of the ADR-0057 findings table, F-numbered in its name or doc"
)]
pub enum Problem {
    /// F1.
    Unreadable { os: String },
    /// F2.
    TooLarge,
    /// F3.
    NotUtf8,
    /// F4/F5.
    NotToml { message: String, duplicate: bool },
    /// F6.
    VersionMissing,
    /// F7.
    VersionUnsupported(i64),
    /// F8.
    UnknownField {
        key: String,
        place: Place,
        takes: &'static str,
    },
    /// F9.
    UnknownKind(String),
    /// F10.
    Needs { place: Place, field: &'static str },
    /// F11.
    WrongType { field: String, wanted: Wanted },
    /// F12.
    NoSteps,
    /// F13.
    TooMany { limit: Limit, max: usize },
    /// F14.
    TooLong {
        field: String,
        max: usize,
        bytes: bool,
    },
    /// F15.
    BadId(String),
    /// F16.
    DuplicateId { id: String, first: SourceLine },
    /// F17.
    EnvCollision {
        name: String,
        a: String,
        b: String,
        line: SourceLine,
    },
    /// F18.
    LoneBrace { field: String, open: bool },
    /// F19, an Input.
    NoSuchInput(String),
    /// F19, a Step.
    NoSuchStep(String),
    /// F20.
    StepOrder {
        reference: String,
        step: String,
        this_step: bool,
    },
    /// F21.
    NoResult { kind: StepKind, result: String },
    /// F22.
    PaneAsText { reference: String },
    /// F26.
    NotRepository { repo: String, why: String },
    /// F27 (NUL only).
    CommandNul,
    /// F29.
    BadChoice { n: usize, fault: ChoiceFault },
    /// F30.
    DuplicateChoice(String),
    /// F56, the found spelling.
    BadAt(String),
    /// F57, the found spelling.
    BadDirection(String),
    /// F58, the found number.
    BadPercent(i64),
    /// F59, the field that needs `at = "split"`.
    NeedsSplit(&'static str),
    /// F60.
    TitleWithoutTab,
    /// F61.
    BadAnchor { anchor: String, fault: AnchorFault },
    /// F62, the found spelling.
    BadThen(String),
    /// F63.
    FocusFalse,
    /// F64: the Harness named by `harness` cannot start with this prompt.
    PromptRefused {
        harness: String,
        prompt: String,
        refusal: PromptRefusal,
        source: Option<FillingSource>,
    },
    /// F24/F25/F33/F34/F41 of a value.
    Value {
        field: ValueField,
        problem: ValueProblem,
        value: String,
        source: Option<FillingSource>,
    },
    /// F40.
    AbsentResult {
        field: String,
        reference: String,
        step: String,
    },
    /// F42.
    BadBranch {
        name: String,
        unavailable: Option<String>,
        source: Option<FillingSource>,
    },
    /// F54.
    EmptySlug {
        name: String,
        source: Option<FillingSource>,
    },
    /// F33 of an envelope or Input text.
    Empty { field: String },
    /// F34 of an envelope or Input text.
    Nul { field: String },
    /// A control character (other than NUL) in a name or label.
    Control { field: String },
    /// F66: `key` is an integer outside 1–9.
    KeyOutOfRange(i64),
    /// F67: another Spell file claims the same Spell key.
    KeyClaimedTwice { key: SpellKey, others: Vec<String> },
    /// F68: the `glyph` is refused (not fatal: ✧ is drawn).
    GlyphRefused { raw: String, refusal: GlyphRefusal },
}

fn inert(text: &str) -> String {
    InertText::from_untrusted(text).as_str().to_owned()
}

impl Problem {
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per row of the findings table"
    )]
    fn reason_remedy(&self, words: Words) -> (String, String) {
        let spell = Term::Spell.display(words);
        let (reason, remedy) = match self {
            Self::Unreadable { os } => (format!("cannot be read: {}", inert(os)), "check its permissions".to_owned()),
            Self::TooLarge => (
                format!("is larger than {FILE_MAX_BYTES} bytes"),
                format!("a {spell} file holds at most {FILE_MAX_BYTES} bytes"),
            ),
            Self::NotUtf8 => ("is not valid UTF-8".to_owned(), "save it as UTF-8".to_owned()),
            Self::NotToml { message, duplicate } => (
                format!("is not valid TOML: {}", inert(message)),
                if *duplicate {
                    "remove one of the two".to_owned()
                } else {
                    "fix the TOML at this line".to_owned()
                },
            ),
            Self::VersionMissing => (
                "version is missing".to_owned(),
                "add version = 1 as the file's first line".to_owned(),
            ),
            Self::VersionUnsupported(n) => (
                format!("version {n} is not supported"),
                "this agentlemancer reads version = 1".to_owned(),
            ),
            Self::UnknownField { key, place, takes } => {
                let place = place.words(words);
                (
                    format!("unknown field `{}` in {place}", inert(key)),
                    format!("remove it or fix its spelling; {place} takes {takes}"),
                )
            }
            Self::UnknownKind(found) => (
                format!("unknown step kind \"{}\"", inert(found)),
                "kind is \"worktree.add\", \"summon\", \"pane\" or \"run\"".to_owned(),
            ),
            Self::Needs { place, field } => (
                format!("{} needs `{field}`", place.words(words)),
                format!("add `{field}` = …"),
            ),
            Self::WrongType { field, wanted } => {
                let wanted = match wanted {
                    Wanted::String => "a string".to_owned(),
                    Wanted::Integer => "an integer".to_owned(),
                    Wanted::Boolean => "true or false".to_owned(),
                    Wanted::Strings => "a list of strings".to_owned(),
                    Wanted::Tables(name) => format!("a list of [[{name}]] tables"),
                };
                (format!("`{field}` must be {wanted}"), "write it as one".to_owned())
            }
            Self::NoSteps => (
                format!("the {spell} has no steps"),
                "add at least one [[steps]] table".to_owned(),
            ),
            Self::TooMany { limit, max } => (
                format!("more than {max} {}", limit.what()),
                format!("keep at most {max}"),
            ),
            Self::TooLong { field, max, bytes } => (
                format!(
                    "`{field}` is longer than {max} {}",
                    if *bytes { "bytes" } else { "characters" }
                ),
                "shorten it".to_owned(),
            ),
            Self::BadId(found) => (
                format!("`{}` is not a valid id", inert(found)),
                "an id is a lowercase letter, then lowercase letters, digits or _, at most 32 in all".to_owned(),
            ),
            Self::DuplicateId { id, first } => (
                format!("the id `{}` is used twice (first at line {})", inert(id), first.get()),
                "give each one its own id".to_owned(),
            ),
            Self::EnvCollision { name, a, b, line } => (
                format!("{name} would name both {a} and {b} (line {})", line.get()),
                "rename one of the two ids or results".to_owned(),
            ),
            Self::LoneBrace { field, open } => (
                format!("a lone `{}` in `{field}`", if *open { '{' } else { '}' }),
                "write {{ or }} for a literal brace; a placeholder is {input.<id>} or {steps.<id>.<result>}".to_owned(),
            ),
            Self::NoSuchInput(reference) => (
                format!("`{}` names no input", inert(reference)),
                "use an id declared in this file".to_owned(),
            ),
            Self::NoSuchStep(reference) => (
                format!("`{}` names no step", inert(reference)),
                "use an id declared in this file".to_owned(),
            ),
            Self::StepOrder { reference, step, this_step } => (
                format!(
                    "`{}` refers to step {}, which {}",
                    inert(reference),
                    inert(step),
                    if *this_step { "is this step" } else { "runs later" }
                ),
                "use only an earlier step's results".to_owned(),
            ),
            Self::NoResult { kind, result } => (
                format!("a {} step has no result `{}`", kind.spelling(), inert(result)),
                "worktree.add gives path, branch, short; summon and pane give pane; run gives the keys in its outputs".to_owned(),
            ),
            Self::PaneAsText { reference } => (
                format!("`{}` is a pane, not text", inert(reference)),
                "a run command reads it as AGENTLEMANCER_STEP_<ID>_PANE".to_owned(),
            ),
            Self::NotRepository { repo, why } => (
                format!(
                    "repo {} is not a git repository with a main checkout: {}",
                    inert(repo),
                    inert(why)
                ),
                "point repo at a repository's folder".to_owned(),
            ),
            Self::CommandNul => (
                "`command` holds a NUL character, which the login shell wrapper refuses".to_owned(),
                "put the command in a script and call the script".to_owned(),
            ),
            Self::BadChoice { n, fault } => (
                format!(
                    "choice {n} is {}",
                    match fault {
                        ChoiceFault::Empty => "empty",
                        ChoiceFault::TooLong => "longer than 256 characters",
                        ChoiceFault::Nul => "a NUL holder",
                    }
                ),
                "give it 1-256 characters".to_owned(),
            ),
            Self::DuplicateChoice(value) => (
                format!("\"{}\" is listed twice in choices", inert(value)),
                "list each value once".to_owned(),
            ),
            Self::BadAt(found) => (
                format!("`at` must be \"tab\", \"window\" or \"split\", not \"{}\"", inert(found)),
                "write at = \"tab\", \"window\" or \"split\"".to_owned(),
            ),
            Self::BadDirection(found) => (
                format!(
                    "`direction` must be \"right\", \"down\", \"left\" or \"up\", not \"{}\"",
                    inert(found)
                ),
                "write one of the four".to_owned(),
            ),
            Self::BadPercent(found) => (
                format!("`percent` must be from 10 to 90, not {found}"),
                "write a percent from 10 to 90, or leave it out for half".to_owned(),
            ),
            Self::NeedsSplit(field) => (
                format!("`{field}` needs at = \"split\""),
                format!("remove `{field}`, or write at = \"split\""),
            ),
            Self::TitleWithoutTab => (
                "`title` needs at = \"tab\" or \"window\"".to_owned(),
                "a split keeps its anchor's tab and a summon without at lands where Summon lands; remove title, or write at = \"tab\" or \"window\"".to_owned(),
            ),
            Self::BadAnchor { anchor, fault } => (
                format!(
                    "`anchor` \"{}\" {}",
                    inert(anchor),
                    match fault {
                        AnchorFault::NoStep => "names no step".to_owned(),
                        AnchorFault::ThisStep => "is this step".to_owned(),
                        AnchorFault::LaterStep => "is a later step".to_owned(),
                        AnchorFault::OpensNoPane(kind) => {
                            format!("is a {} step, which opens no pane", kind.spelling())
                        }
                    }
                ),
                "name an earlier summon or pane step by its id".to_owned(),
            ),
            Self::BadThen(found) => (
                format!("`then` must be \"close\", not \"{}\"", inert(found)),
                "write then = \"close\", or leave it out to keep the shell open".to_owned(),
            ),
            Self::FocusFalse => (
                "`focus` is false".to_owned(),
                "focus only claims: write focus = true, or remove it".to_owned(),
            ),
            Self::PromptRefused { harness, prompt, refusal, source } => {
                let harness = inert(harness);
                let (mut reason, remedy) = match refusal {
                    PromptRefusal::CommandName => (
                        format!(
                            "`prompt` \"{}\" is the name of a {harness} command, which {harness} would run instead of starting a session",
                            inert(prompt)
                        ),
                        "write more than that name, or remove prompt".to_owned(),
                    ),
                    PromptRefusal::SlashFirst => (
                        format!(
                            "`prompt` starts with \"/\", which {harness} leaves in its input box without sending it"
                        ),
                        "start the prompt with other text, or remove prompt".to_owned(),
                    ),
                };
                if let Some(source) = source {
                    reason.push_str(&source.suffix());
                }
                (reason, remedy)
            }
            Self::Value { field, problem, value, source } => {
                let name = field.word();
                let (mut reason, remedy) = match problem {
                    ValueProblem::TooLong => (
                        format!("`{name}` became longer than {FIELD_MAX_BYTES} bytes"),
                        "use a shorter value".to_owned(),
                    ),
                    ValueProblem::Nul => (
                        format!("`{name}` holds a NUL character"),
                        "remove it".to_owned(),
                    ),
                    ValueProblem::Empty => (format!("`{name}` is empty"), "give it a value".to_owned()),
                    ValueProblem::NotHarness => (
                        format!("\"{}\" is not a Harness", inert(value)),
                        "use claude, opencode or omp".to_owned(),
                    ),
                    ValueProblem::Tilde => (
                        format!("`{name}` begins with ~, which is not expanded"),
                        "write the absolute path".to_owned(),
                    ),
                    ValueProblem::Control => (
                        format!("`{name}` holds a control character"),
                        "remove it".to_owned(),
                    ),
                    ValueProblem::TitleLong => (
                        format!("`{name}` is longer than {TITLE_MAX_CHARS} characters"),
                        "shorten it".to_owned(),
                    ),
                };
                if let Some(source) = source {
                    reason.push_str(&source.suffix());
                }
                (reason, remedy)
            }
            Self::AbsentResult { field, reference, step } => (
                format!(
                    "`{field}` uses `{}`, which step {} did not produce",
                    inert(reference),
                    inert(step)
                ),
                format!(
                    "make step {} write {}",
                    inert(step),
                    inert(reference.trim_end_matches('}').rsplit('.').next().unwrap_or(""))
                ),
            ),
            Self::BadBranch { name, unavailable, source } => {
                let mut reason = match unavailable {
                    None => format!(
                        "the name \"{}\" is not a valid branch name (git check-ref-format refused it)",
                        inert(name)
                    ),
                    Some(why) => format!(
                        "the name \"{}\" could not be checked as a branch name: {}",
                        inert(name),
                        inert(why)
                    ),
                };
                if let Some(source) = source {
                    reason.push_str(&source.suffix());
                }
                (
                    reason,
                    if unavailable.is_some() {
                        "check that git runs, then try again".to_owned()
                    } else {
                        "use another name".to_owned()
                    },
                )
            }
            Self::EmptySlug { name, source } => {
                let mut reason = format!(
                    "the name \"{}\" leaves no folder name once slugged (letters, digits, \"-\", \"_\" and \".\" are kept)",
                    inert(name)
                );
                if let Some(source) = source {
                    reason.push_str(&source.suffix());
                }
                (
                    reason,
                    "use a name with a letter, digit, \"-\", \"_\" or \".\"".to_owned(),
                )
            }
            Self::KeyOutOfRange(value) => (
                format!("`key` {value} is not one of 1-9"),
                format!(
                    "use 1 to 9, or leave key out to {} it from S only",
                    match words {
                        Words::Necromancer => "cast",
                        Words::Plain => "send",
                    }
                ),
            ),
            Self::KeyClaimedTwice { key, others } => {
                let digit = key.digit();
                let neither = match words {
                    Words::Necromancer => "cast",
                    Words::Plain => "sent",
                };
                (
                    format!(
                        "key {digit} is also claimed by {}",
                        others.iter().map(|file| inert(file)).collect::<Vec<_>>().join(", ")
                    ),
                    format!("keep key = {digit} in one {spell} file; while two claim it, neither is {neither}"),
                )
            }
            Self::GlyphRefused { raw, refusal } => {
                let shown = inert(raw);
                let reason = match refusal {
                    GlyphRefusal::Empty => "glyph is empty".to_owned(),
                    GlyphRefusal::ZeroWidth => {
                        format!("glyph \"{shown}\" draws nothing (it has no width)")
                    }
                    GlyphRefusal::Control => {
                        format!("glyph \"{shown}\" holds a control character")
                    }
                    GlyphRefusal::Whitespace => format!("glyph \"{shown}\" is or holds whitespace"),
                    GlyphRefusal::Zwj => {
                        format!("glyph \"{shown}\" joins several emoji (a ZWJ sequence)")
                    }
                    GlyphRefusal::Flag => format!("glyph \"{shown}\" is a flag"),
                    GlyphRefusal::SkinTone => {
                        format!("glyph \"{shown}\" carries a skin-tone modifier")
                    }
                    GlyphRefusal::Several(count) => {
                        format!("glyph \"{shown}\" is {count} characters, not one")
                    }
                    GlyphRefusal::Wide(cells) => format!(
                        "glyph \"{shown}\" is {cells} cells wide, more than the slot's 2"
                    ),
                };
                (
                    reason,
                    "use one character of one or two cells, such as \u{1F525}, \u{2744} or \u{2388}; until then \u{2727} is drawn".to_owned(),
                )
            }
            Self::Empty { field } => (format!("`{field}` is empty"), "give it a value".to_owned()),
            Self::Nul { field } => (format!("`{field}` holds a NUL character"), "remove it".to_owned()),
            Self::Control { field } => (
                format!("`{field}` holds a control character"),
                "remove it".to_owned(),
            ),
        };
        (reason, remedy)
    }

    /// Whether the problem keeps the Spell from being cast: every one but F68, whose Spell is drawn
    /// with the fallback glyph and stays castable.
    #[must_use]
    pub fn fatal(&self) -> bool {
        match self {
            Self::GlyphRefused { .. } => false,
            Self::Unreadable { .. }
            | Self::TooLarge
            | Self::NotUtf8
            | Self::NotToml { .. }
            | Self::VersionMissing
            | Self::VersionUnsupported(..)
            | Self::UnknownField { .. }
            | Self::UnknownKind(..)
            | Self::Needs { .. }
            | Self::WrongType { .. }
            | Self::NoSteps
            | Self::TooMany { .. }
            | Self::TooLong { .. }
            | Self::BadId(..)
            | Self::DuplicateId { .. }
            | Self::EnvCollision { .. }
            | Self::LoneBrace { .. }
            | Self::NoSuchInput(..)
            | Self::NoSuchStep(..)
            | Self::StepOrder { .. }
            | Self::NoResult { .. }
            | Self::PaneAsText { .. }
            | Self::NotRepository { .. }
            | Self::CommandNul
            | Self::BadChoice { .. }
            | Self::DuplicateChoice(..)
            | Self::BadAt(..)
            | Self::BadDirection(..)
            | Self::BadPercent(..)
            | Self::NeedsSplit(..)
            | Self::TitleWithoutTab
            | Self::BadAnchor { .. }
            | Self::BadThen(..)
            | Self::FocusFalse
            | Self::PromptRefused { .. }
            | Self::Value { .. }
            | Self::AbsentResult { .. }
            | Self::BadBranch { .. }
            | Self::EmptySlug { .. }
            | Self::Empty { .. }
            | Self::Nul { .. }
            | Self::Control { .. }
            | Self::KeyOutOfRange(..)
            | Self::KeyClaimedTwice { .. } => true,
        }
    }

    /// The same problem tagged with the choices that made its value.
    #[must_use]
    pub fn with_source(mut self, new: FillingSource) -> Self {
        match &mut self {
            Self::Value { source, .. }
            | Self::BadBranch { source, .. }
            | Self::PromptRefused { source, .. }
            | Self::EmptySlug { source, .. } => *source = Some(new),
            Self::Unreadable { .. }
            | Self::TooLarge
            | Self::NotUtf8
            | Self::NotToml { .. }
            | Self::VersionMissing
            | Self::VersionUnsupported(_)
            | Self::UnknownField { .. }
            | Self::UnknownKind(_)
            | Self::Needs { .. }
            | Self::WrongType { .. }
            | Self::NoSteps
            | Self::TooMany { .. }
            | Self::TooLong { .. }
            | Self::BadId(_)
            | Self::DuplicateId { .. }
            | Self::EnvCollision { .. }
            | Self::LoneBrace { .. }
            | Self::NoSuchInput(_)
            | Self::NoSuchStep(_)
            | Self::StepOrder { .. }
            | Self::NoResult { .. }
            | Self::PaneAsText { .. }
            | Self::NotRepository { .. }
            | Self::CommandNul
            | Self::BadChoice { .. }
            | Self::DuplicateChoice(_)
            | Self::BadAt(_)
            | Self::BadDirection(_)
            | Self::BadPercent(_)
            | Self::NeedsSplit(_)
            | Self::TitleWithoutTab
            | Self::BadAnchor { .. }
            | Self::BadThen(_)
            | Self::FocusFalse
            | Self::AbsentResult { .. }
            | Self::Empty { .. }
            | Self::Nul { .. }
            | Self::KeyOutOfRange(_)
            | Self::KeyClaimedTwice { .. }
            | Self::GlyphRefused { .. }
            | Self::Control { .. } => {}
        }
        self
    }
}

/// One located problem the checker reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The line it is about, when it has one.
    pub line: Option<SourceLine>,
    /// What is wrong.
    pub problem: Problem,
}

impl Finding {
    /// A finding at `line`.
    #[must_use]
    pub fn at(line: SourceLine, problem: Problem) -> Self {
        Self {
            line: Some(line),
            problem,
        }
    }

    /// `<path>:<line>: <reason> — <remedy>` (or `<path>: …` with no line), every foreign part inert.
    #[must_use]
    pub fn render(&self, path: &str, words: Words) -> String {
        let (reason, remedy) = self.problem.reason_remedy(words);
        let at = self.location(path);
        format!("{at}: {reason} — {remedy}")
    }

    /// `<path>:<line>` (or `<path>`).
    #[must_use]
    pub fn location(&self, path: &str) -> String {
        match self.line {
            Some(line) => format!("{}:{}", inert(path), line.get()),
            None => inert(path),
        }
    }
}

/// Sorts findings into the order they are reported: by line, lineless first, stable.
pub fn sort_findings(findings: &mut [Finding]) {
    findings.sort_by_key(|finding| finding.line);
}

/// One Step's facts the reference check needs before its fields are read.
pub(super) struct StepScan<'a> {
    pub(super) index: usize,
    pub(super) table: &'a AuthoredTable,
    pub(super) id: Option<(StepId, SourceLine)>,
    pub(super) kind: Option<StepKind>,
    pub(super) outputs: Vec<ResultKey>,
}

impl StepScan<'_> {
    pub(super) fn publishes(&self, result: &str) -> bool {
        match self.kind {
            Some(StepKind::WorktreeAdd) => matches!(result, "path" | "branch" | "short"),
            Some(StepKind::Summon | StepKind::Pane) => result == "pane",
            Some(StepKind::Run) => self.outputs.iter().any(|key| key.as_str() == result),
            None => false,
        }
    }

    pub(super) fn results(&self) -> Vec<String> {
        match self.kind {
            Some(StepKind::WorktreeAdd) => vec!["path".into(), "branch".into(), "short".into()],
            Some(StepKind::Summon | StepKind::Pane) => vec!["pane".into()],
            Some(StepKind::Run) => self
                .outputs
                .iter()
                .map(|key| key.as_str().to_owned())
                .collect(),
            None => Vec::new(),
        }
    }
}

/// The checker's mutable state.
pub(super) struct Checker {
    pub(super) findings: Vec<Finding>,
    pub(super) input_ids: BTreeSet<String>,
    references: usize,
    references_flagged: bool,
}

impl Checker {
    /// A checker with nothing found.
    pub(super) fn new() -> Self {
        Self {
            findings: Vec::new(),
            input_ids: BTreeSet::new(),
            references: 0,
            references_flagged: false,
        }
    }

    pub(super) fn flag(&mut self, line: SourceLine, problem: Problem) {
        self.findings.push(Finding::at(line, problem));
    }

    /// A `string` value of `entry`, or a type finding.
    pub(super) fn string<'v>(
        &mut self,
        field: &str,
        entry: &'v Located<AuthoredValue>,
    ) -> Option<&'v str> {
        match &entry.value {
            AuthoredValue::String(text) => Some(text),
            AuthoredValue::Integer(_)
            | AuthoredValue::Boolean(_)
            | AuthoredValue::Array(_)
            | AuthoredValue::Table(_)
            | AuthoredValue::Other => {
                self.wrong(field, entry.line, Wanted::String);
                None
            }
        }
    }

    pub(super) fn wrong(&mut self, field: &str, line: SourceLine, wanted: Wanted) {
        self.flag(
            line,
            Problem::WrongType {
                field: field.to_owned(),
                wanted,
            },
        );
    }

    /// A 1-`max`-scalar text with no NUL or control character.
    pub(super) fn short_text(
        &mut self,
        field: &str,
        text: &str,
        line: SourceLine,
        max: usize,
        controls_allowed: bool,
    ) -> bool {
        if text.is_empty() {
            self.flag(
                line,
                Problem::Empty {
                    field: field.to_owned(),
                },
            );
            return false;
        }
        if text.chars().count() > max {
            self.flag(
                line,
                Problem::TooLong {
                    field: field.to_owned(),
                    max,
                    bytes: false,
                },
            );
            return false;
        }
        if text.contains('\0') {
            self.flag(
                line,
                Problem::Nul {
                    field: field.to_owned(),
                },
            );
            return false;
        }
        if !controls_allowed && text.chars().any(char::is_control) {
            self.flag(
                line,
                Problem::Control {
                    field: field.to_owned(),
                },
            );
            return false;
        }
        true
    }

    pub(super) fn id(
        &mut self,
        field: &'static str,
        entry: &Located<AuthoredValue>,
        seen: &mut Vec<(String, SourceLine)>,
    ) -> Option<String> {
        let text = self.string(field, entry)?;
        if !is_id(text) {
            self.flag(entry.line, Problem::BadId(text.to_owned()));
            return None;
        }
        if let Some((_, first)) = seen.iter().find(|(id, _)| id == text) {
            self.flag(
                entry.line,
                Problem::DuplicateId {
                    id: text.to_owned(),
                    first: *first,
                },
            );
            return None;
        }
        seen.push((text.to_owned(), entry.line));
        Some(text.to_owned())
    }

    /// Reads a ★ field's text as a template and checks its references from Step `current`.
    pub(super) fn template(
        &mut self,
        field: &str,
        entry: &Located<AuthoredValue>,
        current: usize,
        scans: &[StepScan<'_>],
    ) -> Option<Field> {
        let text = self.string(field, entry)?;
        if text.len() > FIELD_MAX_BYTES {
            self.flag(
                entry.line,
                Problem::TooLong {
                    field: field.to_owned(),
                    max: FIELD_MAX_BYTES,
                    bytes: true,
                },
            );
            return None;
        }
        let template = match Template::parse(text) {
            Ok(template) => template,
            Err(fault) => {
                self.flag(
                    entry.line,
                    Problem::LoneBrace {
                        field: field.to_owned(),
                        open: fault == TemplateFault::LoneOpen,
                    },
                );
                return None;
            }
        };
        let count = template.references().count();
        self.references += count;
        if count > REFERENCES_PER_FIELD {
            self.flag(
                entry.line,
                Problem::TooMany {
                    limit: Limit::FieldReferences,
                    max: REFERENCES_PER_FIELD,
                },
            );
            return None;
        }
        if self.references > REFERENCES_PER_FILE && !self.references_flagged {
            self.references_flagged = true;
            self.flag(
                entry.line,
                Problem::TooMany {
                    limit: Limit::FileReferences,
                    max: REFERENCES_PER_FILE,
                },
            );
        }
        let mut sound = true;
        for segment in template.references() {
            sound &= self.reference(segment, entry.line, current, scans);
        }
        sound.then_some(Field {
            template,
            line: entry.line,
        })
    }

    fn reference(
        &mut self,
        segment: &Segment,
        line: SourceLine,
        current: usize,
        scans: &[StepScan<'_>],
    ) -> bool {
        match segment {
            Segment::Literal(_) => true,
            Segment::Input(id) => {
                let known = self.input_ids.contains(id.as_str());
                if !known {
                    self.flag(line, Problem::NoSuchInput(format!("{{input.{id}}}")));
                }
                known
            }
            Segment::Result { step, result } => {
                let text = format!("{{steps.{step}.{result}}}");
                let Some(scan) = scans
                    .iter()
                    .find(|scan| scan.id.as_ref().is_some_and(|(id, _)| id == step))
                else {
                    self.flag(line, Problem::NoSuchStep(text));
                    return false;
                };
                if scan.index >= current {
                    let this_step = scan.index == current;
                    self.flag(
                        line,
                        Problem::StepOrder {
                            reference: text,
                            step: step.to_string(),
                            this_step,
                        },
                    );
                    return false;
                }
                let Some(kind) = scan.kind else {
                    return false;
                };
                if !scan.publishes(result.as_str()) {
                    self.flag(
                        line,
                        Problem::NoResult {
                            kind,
                            result: result.to_string(),
                        },
                    );
                    return false;
                }
                // The type follows the producing Step, never the key's spelling: a `run`'s own
                // declared output named `pane` is text; only a `summon` or `pane` Step's native
                // pane identity is refused in a text field.
                if matches!(kind, StepKind::Summon | StepKind::Pane) && result.as_str() == "pane" {
                    self.flag(line, Problem::PaneAsText { reference: text });
                    return false;
                }
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_judged_by_length_then_nul_then_emptiness_then_its_field_rule() {
        assert_eq!(value_problems(ValueField::Cwd, "/work"), None);
        assert_eq!(
            value_problems(ValueField::Cwd, &"x".repeat(FIELD_MAX_BYTES + 1)),
            Some(ValueProblem::TooLong)
        );
        assert_eq!(
            value_problems(ValueField::Name, "a\0b"),
            Some(ValueProblem::Nul)
        );
        assert_eq!(
            value_problems(ValueField::Name, ""),
            Some(ValueProblem::Empty)
        );
        assert_eq!(
            value_problems(ValueField::Harness, "vim"),
            Some(ValueProblem::NotHarness)
        );
        assert_eq!(value_problems(ValueField::Harness, "omp"), None);
        assert_eq!(
            value_problems(ValueField::Repo, "~/src"),
            Some(ValueProblem::Tilde)
        );
        // A name's syntax and slug are branch_problem's, after git has answered.
        assert_eq!(value_problems(ValueField::Name, "+"), None);
    }

    #[test]
    fn a_branch_name_is_judged_for_syntax_before_its_slug() {
        assert_eq!(branch_problem("feat/x", &BranchAnswer::Valid), None);
        assert!(matches!(
            branch_problem("+", &BranchAnswer::Valid),
            Some(Problem::EmptySlug { .. })
        ));
        assert!(matches!(
            branch_problem("+", &BranchAnswer::Invalid),
            Some(Problem::BadBranch {
                unavailable: None,
                ..
            })
        ));
        assert!(matches!(
            branch_problem("x", &BranchAnswer::Unavailable("no git".to_owned())),
            Some(Problem::BadBranch {
                unavailable: Some(_),
                ..
            })
        ));
    }

    #[test]
    fn a_finding_reads_in_both_presentations_with_its_place_and_the_choices_that_made_it() {
        let finding = Finding::at(
            SourceLine::new(11),
            Problem::Value {
                field: ValueField::Harness,
                problem: ValueProblem::NotHarness,
                value: "omx".to_owned(),
                source: Some(FillingSource {
                    picks: vec![(1, "a".to_owned()), (2, "b".to_owned())],
                    others: 2,
                }),
            },
        );
        assert_eq!(
            finding.render("x.toml", Words::Necromancer),
            "x.toml:11: \"omx\" is not a Harness (choice 1 of input a and choice 2 of input b and 2 other combinations) — use claude, opencode or omp"
        );
        let unknown = Finding::at(
            SourceLine::new(3),
            Problem::UnknownField {
                key: "bogus".to_owned(),
                place: Place::Spell,
                takes: SPELL_KEYS,
            },
        );
        assert!(
            unknown
                .render("x.toml", Words::Plain)
                .starts_with("x.toml:3: unknown field `bogus` in the script — ")
        );
        let focus = Finding::at(SourceLine::new(5), Problem::FocusFalse);
        assert_eq!(
            focus.render("f", Words::Plain),
            "f:5: `focus` is false — focus only claims: write focus = true, or remove it"
        );
        let lineless = Finding {
            line: None,
            problem: Problem::VersionMissing,
        };
        assert_eq!(
            lineless.render("f.toml", Words::Necromancer),
            "f.toml: version is missing — add version = 1 as the file's first line"
        );
    }

    #[test]
    fn findings_are_ordered_by_line_with_the_lineless_first() {
        let mut findings = vec![
            Finding::at(SourceLine::new(8), Problem::FocusFalse),
            Finding {
                line: None,
                problem: Problem::NoSteps,
            },
            Finding::at(SourceLine::new(3), Problem::FocusFalse),
        ];
        sort_findings(&mut findings);
        let lines: Vec<Option<usize>> = findings
            .iter()
            .map(|f| f.line.map(SourceLine::get))
            .collect();
        assert_eq!(lines, [None, Some(3), Some(8)]);
    }
}

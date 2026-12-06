//! What a Spell file declares (ADR-0057): ids, Step kinds, templates and the owned definition the
//! checker builds and the step engine runs. Pure.

use std::fmt;

use crate::ports::{PaneThen, SplitDirection, SplitPercent};

use super::SpellId;
use super::SpellName;
use super::document::{Located, SourceLine};

/// The most references one ★ field may hold.
pub const REFERENCES_PER_FIELD: usize = 16;
/// The most references one file may hold.
pub const REFERENCES_PER_FILE: usize = 64;
/// The most bytes a ★ field may hold, authored and after filling.
pub const FIELD_MAX_BYTES: usize = 4096;
/// The most bytes a `run` command may hold.
pub const COMMAND_MAX_BYTES: usize = 8192;

/// Whether `text` is an id: `^[a-z][a-z0-9_]{0,31}$`.
#[must_use]
pub fn is_id(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes.next().is_some_and(|first| first.is_ascii_lowercase())
        && text.len() <= 32
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// The id `text` spells, or `None` when it is not one (`^[a-z][a-z0-9_]{0,31}$`).
            #[must_use]
            pub fn parse(text: &str) -> Option<Self> {
                is_id(text).then(|| Self(text.to_owned()))
            }
            /// The id as written.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
            /// The environment spelling: the ASCII uppercase of the id.
            #[must_use]
            pub fn env_suffix(&self) -> String {
                self.0.to_ascii_uppercase()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

id_type!(
    /// An Input's id.
    InputId
);
id_type!(
    /// A Step's id.
    StepId
);
id_type!(
    /// A Result's key.
    ResultKey
);

/// The 1-based position of a Step in its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StepIndex(usize);

impl StepIndex {
    /// The Step at 1-based `position` (0 is clamped to 1).
    #[must_use]
    pub fn new(position: usize) -> Self {
        Self(position.max(1))
    }
    /// The 1-based position.
    #[must_use]
    pub fn get(self) -> usize {
        self.0
    }
}

/// The four Step kinds, spelled as the file spells them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StepKind {
    /// `worktree.add`.
    WorktreeAdd,
    /// `summon`.
    Summon,
    /// `pane`.
    Pane,
    /// `run`.
    Run,
}

impl StepKind {
    /// Every kind, in the order the diagnostics list them.
    pub const ALL: [Self; 4] = [Self::WorktreeAdd, Self::Summon, Self::Pane, Self::Run];

    /// The TOML spelling.
    #[must_use]
    pub const fn spelling(self) -> &'static str {
        match self {
            Self::WorktreeAdd => "worktree.add",
            Self::Summon => "summon",
            Self::Pane => "pane",
            Self::Run => "run",
        }
    }

    /// The kind `text` spells.
    #[must_use]
    pub fn from_spelling(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.spelling() == text)
    }
}

/// One piece of a ★ field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// Text kept as written (`{{` and `}}` already unescaped).
    Literal(String),
    /// `{input.<id>}`.
    Input(InputId),
    /// `{steps.<id>.<result>}`.
    Result {
        /// The earlier Step.
        step: StepId,
        /// Its Result.
        result: ResultKey,
    },
}

/// Why a ★ field's text is not a template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateFault {
    /// A `{` that opens no reference and is not `{{`.
    LoneOpen,
    /// A `}` that closes no reference and is not `}}`.
    LoneClose,
}

/// A ★ field's text: literal pieces and references (ADR-0057). Non-recursive: a filled-in value
/// is never scanned again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template(Vec<Segment>);

impl Template {
    /// Reads `text` as a template.
    ///
    /// # Errors
    ///
    /// A lone `{` or `}`.
    pub fn parse(text: &str) -> Result<Self, TemplateFault> {
        let mut segments = Vec::new();
        let mut literal = String::new();
        let mut chars = text.char_indices().peekable();
        while let Some((at, ch)) = chars.next() {
            match ch {
                '{' if chars.peek().is_some_and(|(_, next)| *next == '{') => {
                    chars.next();
                    literal.push('{');
                }
                '}' if chars.peek().is_some_and(|(_, next)| *next == '}') => {
                    chars.next();
                    literal.push('}');
                }
                '{' => {
                    let rest = &text[at + 1..];
                    let Some(end) = rest.find('}') else {
                        return Err(TemplateFault::LoneOpen);
                    };
                    let Some(segment) = reference(&rest[..end]) else {
                        return Err(TemplateFault::LoneOpen);
                    };
                    if !literal.is_empty() {
                        segments.push(Segment::Literal(std::mem::take(&mut literal)));
                    }
                    segments.push(segment);
                    // Skip the reference's body and its closing brace.
                    for _ in 0..rest[..=end].chars().count() {
                        chars.next();
                    }
                }
                '}' => return Err(TemplateFault::LoneClose),
                other => literal.push(other),
            }
        }
        if !literal.is_empty() {
            segments.push(Segment::Literal(literal));
        }
        Ok(Self(segments))
    }

    /// A template that is one literal.
    #[must_use]
    pub fn literal(text: &str) -> Self {
        Self(vec![Segment::Literal(text.to_owned())])
    }

    /// The pieces in order.
    #[must_use]
    pub fn segments(&self) -> &[Segment] {
        &self.0
    }

    /// The references, in order.
    pub fn references(&self) -> impl Iterator<Item = &Segment> {
        self.0
            .iter()
            .filter(|segment| !matches!(segment, Segment::Literal(_)))
    }

    /// Fills every reference through `lookup`.
    ///
    /// # Errors
    ///
    /// The first reference `lookup` knows no value for.
    pub fn fill(
        &self,
        mut lookup: impl FnMut(&Segment) -> Option<String>,
    ) -> Result<String, &Segment> {
        let mut out = String::new();
        for segment in &self.0 {
            match segment {
                Segment::Literal(text) => out.push_str(text),
                other => match lookup(other) {
                    Some(value) => out.push_str(&value),
                    None => return Err(other),
                },
            }
        }
        Ok(out)
    }
}

/// `input.<id>` or `steps.<id>.<result>`.
fn reference(body: &str) -> Option<Segment> {
    if let Some(id) = body.strip_prefix("input.") {
        return InputId::parse(id).map(Segment::Input);
    }
    let rest = body.strip_prefix("steps.")?;
    let (step, result) = rest.split_once('.')?;
    Some(Segment::Result {
        step: StepId::parse(step)?,
        result: ResultKey::parse(result)?,
    })
}

/// A ★ field: its template and the line it was written on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The text as a template.
    pub template: Template,
    /// The field's line (the line a finding about it names, at every gate).
    pub line: SourceLine,
}

/// What an Input asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputKind {
    /// One line of text.
    Text,
    /// A picker over these values, in order.
    Choices(Vec<String>),
}

/// One declared question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDeclaration {
    /// Its id.
    pub id: InputId,
    /// The label asked with (raw; drawn only inert).
    pub label: String,
    /// Text or choices.
    pub kind: InputKind,
    /// Where the `[[inputs]]` table starts.
    pub line: SourceLine,
    /// The line of its `choices` (the table's line for a text Input).
    pub choices_line: SourceLine,
}

/// Where a `summon` or `pane` Step opens (`at`, ADR-0057 slice 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepLayout {
    /// A new tab.
    Tab,
    /// A new window.
    Window,
    /// A split beside an earlier Step's pane.
    Split {
        /// The earlier `summon` or `pane` Step, by id (the line is where `anchor` was written).
        anchor: Located<StepId>,
        /// Which side of the anchor.
        direction: SplitDirection,
        /// The new pane's share, 10..=90; `None` is half.
        percent: Option<SplitPercent>,
    },
}

/// One Step's body, by kind. A Step whose required fields are missing is never modelled
/// ([`StepBody::NotRunnable`]): a definition holding one has a finding and is never castable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepBody {
    /// `worktree.add`.
    WorktreeAdd {
        /// The branch name.
        name: Field,
        /// A literal repository path.
        repo: Option<Located<String>>,
    },
    /// `run`.
    Run {
        /// zsh source, never filled in.
        command: Located<String>,
        /// The working folder.
        cwd: Option<Field>,
        /// The Result keys the command may write.
        outputs: Vec<ResultKey>,
    },
    /// `summon`.
    Summon {
        /// The Harness token.
        harness: Field,
        /// The agent's folder.
        cwd: Field,
        /// Where it opens; `None` lands as Summon lands.
        layout: Option<StepLayout>,
        /// An explicit tab or window title.
        title: Option<Field>,
        /// The agent's first message.
        prompt: Option<Field>,
        /// A Focus claim (`focus = true`).
        focus: bool,
    },
    /// `pane`.
    Pane {
        /// zsh source, never filled in.
        command: Located<String>,
        /// The working folder; the spells folder when absent.
        cwd: Option<Field>,
        /// Where it opens.
        layout: StepLayout,
        /// An explicit tab or window title.
        title: Option<Field>,
        /// What the pane does after its command.
        then: PaneThen,
        /// A Focus claim (`focus = true`).
        focus: bool,
    },
    /// A Step whose required fields are missing.
    NotRunnable(StepKind),
}

/// One Step of a Spell file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepDeclaration {
    /// Its 1-based position.
    pub index: StepIndex,
    /// Its id, when the file gave one.
    pub id: Option<StepId>,
    /// Where its `[[steps]]` table starts.
    pub line: SourceLine,
    /// What it does.
    pub body: StepBody,
}

impl StepDeclaration {
    /// Its kind.
    #[must_use]
    pub fn kind(&self) -> StepKind {
        match &self.body {
            StepBody::WorktreeAdd { .. } => StepKind::WorktreeAdd,
            StepBody::Run { .. } => StepKind::Run,
            StepBody::Summon { .. } => StepKind::Summon,
            StepBody::Pane { .. } => StepKind::Pane,
            StepBody::NotRunnable(kind) => *kind,
        }
    }
}

/// A Spell file's whole declaration, as the checker built it from one read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellDefinition {
    /// The file's identity.
    pub source: SpellId,
    /// The authored `name`.
    pub name: SpellName,
    /// `key`, with its line: an integer, validated 1–9 by the fixed gate (F66).
    pub key: Option<Located<i64>>,
    /// `glyph`, with its line; judged by the UI crate's glyph rule (F68).
    pub glyph: Option<Located<String>>,
    /// The Inputs, in file order.
    pub inputs: Vec<InputDeclaration>,
    /// The Steps, in file order.
    pub steps: Vec<StepDeclaration>,
}

impl SpellDefinition {
    /// The Input `id` names.
    #[must_use]
    pub fn input(&self, id: &InputId) -> Option<&InputDeclaration> {
        self.inputs.iter().find(|input| &input.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(text: &str) -> Template {
        match Template::parse(text) {
            Ok(template) => template,
            Err(fault) => panic!("{text:?}: {fault:?}"),
        }
    }

    #[test]
    fn an_id_is_a_lowercase_letter_then_lowercase_letters_digits_or_underscores_up_to_32() {
        for good in ["a", "a_9", "branch", &"a".repeat(32)] {
            assert!(is_id(good), "{good}");
        }
        for bad in ["", "A", "9a", "a-b", "a b", "ä", &"a".repeat(33)] {
            assert!(!is_id(bad), "{bad}");
        }
        assert_eq!(
            InputId::parse("ticket").map(|id| id.env_suffix()),
            Some("TICKET".to_owned())
        );
    }

    #[test]
    fn a_template_fills_references_once_and_keeps_doubled_braces_literal() {
        let source = template("fix-{input.ticket}-{{input.ticket}}-{steps.wt.path}/x}}");
        let filled = source.fill(|segment| match segment {
            Segment::Input(id) if id.as_str() == "ticket" => Some("{input.ticket}".to_owned()),
            Segment::Result { result, .. } if result.as_str() == "path" => Some("/w".to_owned()),
            _ => None,
        });
        // A value is never scanned again: the Answer's own braces stay as they came.
        assert_eq!(
            filled.as_deref(),
            Ok("fix-{input.ticket}-{input.ticket}-/w/x}")
        );
    }

    #[test]
    fn a_reference_without_a_value_is_returned_and_a_lone_brace_is_a_fault() {
        let missing = template("{steps.a.b}");
        assert!(matches!(
            missing.fill(|_| None),
            Err(Segment::Result { .. })
        ));
        assert_eq!(
            Template::parse("{input.branch"),
            Err(TemplateFault::LoneOpen)
        );
        assert_eq!(Template::parse("x}"), Err(TemplateFault::LoneClose));
        assert_eq!(
            Template::parse("{input.Branch}"),
            Err(TemplateFault::LoneOpen)
        );
        assert_eq!(Template::parse("{steps.a}"), Err(TemplateFault::LoneOpen));
    }
}

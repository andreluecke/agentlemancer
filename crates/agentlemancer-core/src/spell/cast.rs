//! What a cast of a Spell file freezes, how it can be refused, and the owned rows the doctor and the
//! Spellbook read (ADR-0057). Pure.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;

use super::catalog::{FALLBACK_GLYPH, FallbackWhy, GlyphSlot, KeyClaim, KeyRefusal, SpellKey};
use super::check::{Finding, Problem};
use super::definition::{SpellDefinition, StepBody, StepKind};
use super::document::SourceLine;
use super::{SpellContext, SpellName};
use crate::domain::InertText;
use crate::lexicon::{Term, Words};

/// What a project row is, as `n` reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectKind {
    /// A repository with a main checkout.
    Repository {
        /// The main checkout.
        main: PathBuf,
    },
    /// A plain folder.
    PlainFolder,
    /// The home folder.
    Home,
    /// Sessions with no folder.
    NoFolder,
    /// A bare repository with no main checkout.
    BareHub,
}

/// The project of the row selected when a cast began.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellProject {
    /// The Crypt's title.
    pub title: String,
    /// What it is.
    pub kind: ProjectKind,
    /// `⌂ main` or `ψ <short>` when the row has a worktree.
    pub worktree: Option<String>,
}

/// Everything a cast freezes at its initiation, from memory alone.
#[derive(Debug, Clone)]
pub struct CastContext {
    /// The selected row's project; `None` when no row is selected.
    pub project: Option<SpellProject>,
    /// The Spellbook's frozen Card context (the legacy environment).
    pub legacy: SpellContext,
    /// The environment snapshot every `run` child inherits.
    pub inherited: BTreeMap<OsString, OsString>,
    /// The spells folder.
    pub spells_dir: PathBuf,
}

impl CastContext {
    /// The main checkout a `worktree.add` without `repo` creates in, or why there is none.
    ///
    /// # Errors
    ///
    /// Why the selected row is no repository.
    pub fn main_checkout(&self) -> Result<&PathBuf, RepositoryWhy> {
        match &self.project {
            None => Err(RepositoryWhy::NoRow),
            Some(project) => match &project.kind {
                ProjectKind::Repository { main } => Ok(main),
                ProjectKind::PlainFolder => Err(RepositoryWhy::PlainFolder(project.title.clone())),
                ProjectKind::Home => Err(RepositoryWhy::Home),
                ProjectKind::NoFolder => Err(RepositoryWhy::NoFolder),
                ProjectKind::BareHub => Err(RepositoryWhy::BareHub(project.title.clone())),
            },
        }
    }
}

/// Why the selected row cannot hold a `worktree.add`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepositoryWhy {
    /// No row is selected.
    NoRow,
    /// A plain folder.
    PlainFolder(String),
    /// The home folder.
    Home,
    /// A row with no folder.
    NoFolder,
    /// A bare repository.
    BareHub(String),
}

/// The line of the first `worktree.add` without `repo`, when the context cannot hold it.
#[must_use]
pub fn context_refusal(
    definition: &SpellDefinition,
    context: &CastContext,
) -> Option<(SourceLine, RepositoryWhy)> {
    let why = context.main_checkout().err()?;
    definition.steps.iter().find_map(|step| match &step.body {
        StepBody::WorktreeAdd { name, repo: None } => Some((name.line, why.clone())),
        StepBody::WorktreeAdd { .. }
        | StepBody::Run { .. }
        | StepBody::Summon { .. }
        | StepBody::Pane { .. }
        | StepBody::NotRunnable(_) => None,
    })
}

/// What the file was found to have become (R9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangedWhat {
    /// Its bytes differ from the ones that were checked.
    Contents,
    /// It is no longer a regular, non-executable file.
    NoLongerSpellFile(String),
    /// It cannot be read now.
    Unreadable(String),
}

/// Why a cast did not start, or stopped before any effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CastRefusal {
    /// R2.
    Findings {
        /// The file name.
        file: String,
        /// Every finding, in line order.
        findings: Vec<Finding>,
    },
    /// R3.
    NeedsRepository {
        /// The authored name.
        name: SpellName,
        /// The `name` field's line.
        line: SourceLine,
        /// Why the row is no repository.
        why: RepositoryWhy,
    },
    /// R4.
    AnswerFindings {
        /// The authored name.
        name: SpellName,
        /// The file name.
        file: String,
        /// Every finding, in line order.
        findings: Vec<Finding>,
    },
    /// R6.
    NotCast(SpellName),
    /// R8.
    CheckEnded(SpellName),
    /// R9.
    Changed {
        /// The authored name.
        name: SpellName,
        /// The file name.
        file: String,
        /// What it became.
        what: ChangedWhat,
    },
    /// R10.
    StillChecking(String),
    /// R11.
    StepRefused {
        /// The authored name.
        name: SpellName,
        /// How many Steps the Spell has.
        of: usize,
        /// Step 1's kind.
        kind: StepKind,
        /// The refusal's own words (inert).
        reason: String,
    },
    /// R12: the digit's key is claimed by two or more Spell files; neither is cast.
    KeyClaimed {
        /// The digit.
        key: SpellKey,
        /// The claimants' file names (doctor-escaped), in raw path order.
        files: Vec<String>,
        /// Each claimant's own F67 finding, with its file name.
        findings: Vec<(String, Finding)>,
    },
}

fn spell_ref(name: &str, words: Words) -> String {
    format!(
        "{} '{}'",
        Term::Spell.display(words),
        InertText::from_untrusted(name).as_str()
    )
}

impl RepositoryWhy {
    fn words(&self, words: Words) -> String {
        match self {
            Self::NoRow => "no row is selected".to_owned(),
            Self::PlainFolder(title) => {
                format!(
                    "{} is a plain folder",
                    InertText::from_untrusted(title).as_str()
                )
            }
            Self::Home => match words {
                Words::Necromancer => "~ is not a repository".to_owned(),
                Words::Plain => "your home folder is not a repository".to_owned(),
            },
            Self::NoFolder => match words {
                Words::Necromancer => "(no folder) is not a repository".to_owned(),
                Words::Plain => "a row with no folder is not a repository".to_owned(),
            },
            Self::BareHub(title) => format!(
                "{} is a bare repository with no main checkout",
                InertText::from_untrusted(title).as_str()
            ),
        }
    }
}

impl CastRefusal {
    /// The refusal's first line (the Spellbook's heading, or the whole sentence for the others).
    #[must_use]
    pub fn heading(&self, words: Words) -> String {
        let (cannot, send) = match words {
            Words::Necromancer => ("cannot be cast", "cast"),
            Words::Plain => ("can't be sent", "send"),
        };
        match self {
            Self::Findings { file, .. } => format!("{} {cannot}:", spell_ref(file, words)),
            Self::NeedsRepository { name, line, why } => format!(
                "{} needs a {} that is a git repository for its worktree.add step (line {}): {} \
                 — select a repository's row and {send} it again, or give the step a repo",
                spell_ref(name.as_str(), words),
                Term::Crypt.display(words),
                line.get(),
                why.words(words)
            ),
            Self::AnswerFindings { name, .. } => {
                format!(
                    "{} {cannot} with these answers:",
                    spell_ref(name.as_str(), words)
                )
            }
            Self::NotCast(name) => format!(
                "{} was not {}",
                spell_ref(name.as_str(), words),
                match words {
                    Words::Necromancer => "cast",
                    Words::Plain => "sent",
                }
            ),
            Self::CheckEnded(name) => format!(
                "{} could not be checked: its check ended without an answer — nothing ran",
                spell_ref(name.as_str(), words)
            ),
            Self::Changed { name, .. } => format!(
                "{} changed while it was being answered — nothing ran; {send} it again to read \
                 the new file",
                spell_ref(name.as_str(), words)
            ),
            Self::StillChecking(file) => format!(
                "{} is still being checked — try again in a moment",
                spell_ref(file, words)
            ),
            Self::StepRefused {
                name,
                of,
                kind,
                reason,
            } => format!(
                "{} did not start: step 1/{of} ({}) was refused — {reason}",
                spell_ref(name.as_str(), words),
                kind.spelling()
            ),
            Self::KeyClaimed { key, files, .. } => KeyRefusal::Claimed {
                key: *key,
                files: files.clone(),
            }
            .full_in(words),
        }
    }

    /// The lines under the heading (findings, what changed).
    #[must_use]
    pub fn detail(&self, words: Words) -> Vec<String> {
        match self {
            Self::Findings { file, findings } | Self::AnswerFindings { file, findings, .. } => {
                findings
                    .iter()
                    .map(|finding| finding.render(file, words))
                    .collect()
            }
            Self::Changed { file, what, .. } => {
                let file = InertText::from_untrusted(file);
                let what = match what {
                    ChangedWhat::Contents => {
                        "its contents are not the ones that were checked".to_owned()
                    }
                    ChangedWhat::NoLongerSpellFile(why) => format!(
                        "is no longer a {} file ({})",
                        Term::Spell.display(words),
                        InertText::from_untrusted(why).as_str()
                    ),
                    ChangedWhat::Unreadable(os) => {
                        format!(
                            "cannot be read now: {}",
                            InertText::from_untrusted(os).as_str()
                        )
                    }
                };
                vec![format!("{}: {what}", file.as_str())]
            }
            Self::KeyClaimed { findings, .. } => findings
                .iter()
                .map(|(file, finding)| finding.render(file, words))
                .collect(),
            Self::NeedsRepository { .. }
            | Self::NotCast(_)
            | Self::CheckEnded(_)
            | Self::StillChecking(_)
            | Self::StepRefused { .. } => Vec::new(),
        }
    }

    /// The one-line flash.
    #[must_use]
    pub fn flash(&self, words: Words) -> String {
        match self {
            Self::Findings { file, findings } => {
                let first = findings.first().map_or_else(
                    || InertText::from_untrusted(file).as_str().to_owned(),
                    |first| first.location(file),
                );
                format!("{} {first} — S lists every problem", self.heading(words))
            }
            Self::AnswerFindings { .. } => {
                format!(
                    "{} — nothing ran",
                    self.heading(words).trim_end_matches(':')
                )
            }
            Self::NeedsRepository { .. }
            | Self::NotCast(_)
            | Self::CheckEnded(_)
            | Self::Changed { .. }
            | Self::StillChecking(_)
            | Self::KeyClaimed { .. }
            | Self::StepRefused { .. } => self.heading(words),
        }
    }

    /// The narrow-footer flash: [`Self::flash`] except R12, whose compact form drops the claimants'
    /// file names and the remedy, like N6's.
    #[must_use]
    pub fn flash_compact(&self, words: Words) -> String {
        match self {
            Self::KeyClaimed { key, files, .. } => KeyRefusal::Claimed {
                key: *key,
                files: files.clone(),
            }
            .compact_in(words),
            Self::Findings { .. }
            | Self::AnswerFindings { .. }
            | Self::NeedsRepository { .. }
            | Self::NotCast(_)
            | Self::CheckEnded(_)
            | Self::Changed { .. }
            | Self::StillChecking(_)
            | Self::StepRefused { .. } => self.flash(words),
        }
    }
}

/// An owned row of a checked Spell file: what doctor and the Spellbook read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellFileSummary {
    /// The file name (doctor-escaped).
    pub file: String,
    /// The authored name, when the file has a usable one.
    pub name: Option<SpellName>,
    /// How many Steps it declares.
    pub steps: usize,
    /// How many Inputs it declares.
    pub inputs: usize,
    /// Every finding, in line order; empty means castable.
    pub findings: Vec<Finding>,
    /// Its Key claim, as far as the file read.
    pub claim: KeyClaim,
    /// Its glyph, as the slot draws it.
    pub glyph: GlyphSlot,
}

impl SpellFileSummary {
    /// `key <d>`, `no key`, `key <d> (claimed twice)`, `key <n> (not 1-9)`, `key invalid`, `key unread`.
    fn key_words(&self) -> String {
        match self.claim {
            KeyClaim::NoKey => "no key".to_owned(),
            KeyClaim::Claims { key, .. } => {
                let twice = self
                    .findings
                    .iter()
                    .any(|finding| matches!(finding.problem, Problem::KeyClaimedTwice { .. }));
                if twice {
                    format!("key {} (claimed twice)", key.digit())
                } else {
                    format!("key {}", key.digit())
                }
            }
            KeyClaim::Invalid { value: Some(n) } => format!("key {n} (not 1-9)"),
            KeyClaim::Invalid { value: None } => "key invalid".to_owned(),
            KeyClaim::Unread => "key unread".to_owned(),
        }
    }

    /// `glyph <g>` or the fallback with its reason.
    fn glyph_words(&self) -> String {
        match &self.glyph {
            GlyphSlot::Own(glyph) => format!(
                "glyph {}",
                InertText::from_untrusted(glyph.as_str()).as_str()
            ),
            GlyphSlot::Fallback(FallbackWhy::NoneSet) => {
                format!("glyph {FALLBACK_GLYPH} (none set)")
            }
            GlyphSlot::Fallback(FallbackWhy::Refused(_)) => {
                format!("glyph {FALLBACK_GLYPH} (its own is refused)")
            }
            GlyphSlot::Fallback(FallbackWhy::Unread) => {
                format!("glyph {FALLBACK_GLYPH} (unread)")
            }
        }
    }

    /// Doctor's lines for this file (the row, then one line per finding).
    #[must_use]
    pub fn doctor_lines(&self, words: Words) -> Vec<String> {
        let spell = Term::Spell.display(words);
        let file = InertText::from_untrusted(&self.file);
        let file = file.as_str();
        let (key, glyph) = (self.key_words(), self.glyph_words());
        let count = self.findings.len();
        let problems = format!("{count} problem{}", if count == 1 { "" } else { "s" });
        let mut lines;
        if self.findings.iter().all(|finding| !finding.problem.fatal()) {
            let name = self.name.as_ref().map_or("", SpellName::as_str);
            let steps = format!(
                "{} step{}",
                self.steps,
                if self.steps == 1 { "" } else { "s" }
            );
            let verb = match words {
                Words::Necromancer => "takes",
                Words::Plain => "asks for",
            };
            let inputs = match self.inputs {
                0 => String::new(),
                1 => format!(", {verb} 1 input"),
                many => format!(", {verb} {many} inputs"),
            };
            let state = match words {
                Words::Necromancer => "castable",
                Words::Plain => "ready to send",
            };
            let tail = if count == 0 {
                String::new()
            } else {
                format!(" — {problems}")
            };
            lines = vec![format!(
                "{spell}: {file} ({name}) — {state}, {key}, {glyph}, {steps}{inputs}{tail}"
            )];
        } else {
            let state = match words {
                Words::Necromancer => "not castable",
                Words::Plain => "can't be sent",
            };
            let name = self
                .name
                .as_ref()
                .map_or_else(String::new, |name| format!(" ({})", name.as_str()));
            lines = vec![format!(
                "{spell}: {file}{name} — {state}: {problems}; {key}, {glyph}"
            )];
        }
        lines.extend(
            self.findings
                .iter()
                .map(|finding| format!("  {}", finding.render(file, words))),
        );
        lines
    }
}

/// What the checker read, for the definition gate: the file's bytes and whether the followed
/// metadata then showed a regular file with no executable bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinitionWitness {
    /// The bytes read (at most 65 536).
    pub bytes: Vec<u8>,
    /// A regular, non-executable file at that moment.
    pub regular_non_executable: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spell::check::Problem;

    fn name() -> SpellName {
        SpellName::from_authored("Deploy")
    }

    #[test]
    fn r12_flashes_a_compact_form_that_drops_the_files_and_the_remedy() {
        let key = SpellKey::new(3).unwrap_or_else(|| panic!("a key"));
        let r12 = CastRefusal::KeyClaimed {
            key,
            files: vec!["a.toml".to_owned(), "b.toml".to_owned()],
            findings: Vec::new(),
        };
        assert_eq!(
            r12.flash_compact(Words::Necromancer),
            "key 3 is claimed twice — neither is cast"
        );
        assert_eq!(
            r12.flash_compact(Words::Plain),
            "key 3 is claimed twice — neither is sent"
        );
        assert!(r12.flash(Words::Plain).contains("a.toml, b.toml"));
        let other = CastRefusal::NotCast(name());
        assert_eq!(other.flash_compact(Words::Plain), other.flash(Words::Plain));
    }

    #[test]
    fn a_refusal_reads_in_both_presentations() {
        let r3 = CastRefusal::NeedsRepository {
            name: name(),
            line: SourceLine::new(9),
            why: RepositoryWhy::Home,
        };
        assert_eq!(
            r3.heading(Words::Necromancer),
            "Spell 'Deploy' needs a Crypt that is a git repository for its worktree.add step (line 9): ~ is not a repository — select a repository's row and cast it again, or give the step a repo"
        );
        assert_eq!(
            r3.heading(Words::Plain),
            "script 'Deploy' needs a project that is a git repository for its worktree.add step (line 9): your home folder is not a repository — select a repository's row and send it again, or give the step a repo"
        );
        let findings = CastRefusal::Findings {
            file: "d.toml".to_owned(),
            findings: vec![Finding::at(SourceLine::new(7), Problem::FocusFalse)],
        };
        assert_eq!(
            findings.heading(Words::Plain),
            "script 'd.toml' can't be sent:"
        );
        assert_eq!(
            findings.flash(Words::Necromancer),
            "Spell 'd.toml' cannot be cast: d.toml:7 — S lists every problem"
        );
        assert_eq!(
            CastRefusal::NotCast(name()).heading(Words::Plain),
            "script 'Deploy' was not sent"
        );
        assert_eq!(
            CastRefusal::StillChecking("d.toml".to_owned()).heading(Words::Necromancer),
            "Spell 'd.toml' is still being checked — try again in a moment"
        );
        let r11 = CastRefusal::StepRefused {
            name: name(),
            of: 2,
            kind: StepKind::WorktreeAdd,
            reason: "occupied — nothing was created".to_owned(),
        };
        assert_eq!(
            r11.flash(Words::Necromancer),
            "Spell 'Deploy' did not start: step 1/2 (worktree.add) was refused — occupied — nothing was created"
        );
        let changed = CastRefusal::Changed {
            name: name(),
            file: "d.toml".to_owned(),
            what: ChangedWhat::Contents,
        };
        assert_eq!(
            changed.detail(Words::Necromancer),
            ["d.toml: its contents are not the ones that were checked"]
        );
    }

    #[test]
    fn doctor_rows_count_steps_and_inputs_and_list_each_finding() {
        let clean = SpellFileSummary {
            file: "ok.toml".to_owned(),
            name: Some(name()),
            steps: 1,
            inputs: 1,
            findings: Vec::new(),
            claim: KeyClaim::NoKey,
            glyph: GlyphSlot::Fallback(FallbackWhy::NoneSet),
        };
        assert_eq!(
            clean.doctor_lines(Words::Necromancer),
            [
                "Spell: ok.toml (Deploy) — castable, no key, glyph ✧ (none set), 1 step, takes 1 input"
            ]
        );
        assert_eq!(
            clean.doctor_lines(Words::Plain),
            [
                "script: ok.toml (Deploy) — ready to send, no key, glyph ✧ (none set), 1 step, asks for 1 input"
            ]
        );
        let broken = SpellFileSummary {
            findings: vec![
                Finding::at(SourceLine::new(2), Problem::FocusFalse),
                Finding::at(SourceLine::new(4), Problem::FocusFalse),
            ],
            claim: KeyClaim::Invalid { value: Some(10) },
            ..clean
        };
        let lines = broken.doctor_lines(Words::Plain);
        assert_eq!(
            lines[0],
            "script: ok.toml (Deploy) — can't be sent: 2 problems; key 10 (not 1-9), glyph ✧ (none set)"
        );
        assert!(lines[1].starts_with("  ok.toml:2: `focus` is false"));
        assert_eq!(lines.len(), 3);
    }
}

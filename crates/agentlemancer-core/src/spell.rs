//! Pure contracts for discovering, casting, and retaining output from user-owned Spells.
//!
//! Filesystem access and process ownership belong to `agentlemancer-system`; rendering belongs to
//! `agentlemancer-ui`. This module owns the facts passed between them and every bounded transformation
//! of another program's bytes.
//!
//! The Spell header and the context environment are `ADR-0045`'s one-way doors.

pub mod cast;
pub mod catalog;
pub mod check;
pub mod definition;
pub mod document;
pub mod fixed;
pub mod result_file;
pub mod steps;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::domain::{CardId, ChamberId, CryptId, InertText, scrub_title_text};
use crate::lexicon::{Term, Words};
use crate::plan::RepoRoot;

/// Maximum retained bytes for one scrubbed transcript line.
pub const LINE_CAP_BYTES: usize = 4 * 1024;
/// Maximum retained bytes for one scrubbed transcript.
pub const TRANSCRIPT_CAP_BYTES: usize = 64 * 1024;
/// Grace after a terminal event for both output pipes to reach EOF.
pub const DRAIN_GRACE_MILLIS: u64 = 2_000;

/// Stable identity of one Spell: its full raw filesystem path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpellId(PathBuf);

impl SpellId {
    /// Creates an identity without converting its platform bytes to text.
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }
    /// Returns the exact path used for revalidation and execution.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
    /// Returns the exact final path component.
    #[must_use]
    pub fn file_name(&self) -> Option<&OsStr> {
        self.0.file_name()
    }
}

/// Scrubbed, vocabulary-routed name safe to draw on every ordinary surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellName(String);

impl SpellName {
    /// Derives a safe label from a raw filename, including the all-stripped fallback.
    ///
    /// A non-UTF-8 name is presented by its scrubbed lossy rendering (D11 — a refusal names the
    /// file, never an escape and never an empty cell); a valid name that scrubs to nothing takes
    /// the one vocabulary-routed `(unnameable …)` fallback, because such an entry is still
    /// castable and its raw path stays its identity.
    #[must_use]
    pub fn from_file_name(name: &OsStr, words: Words) -> Self {
        let text = match name.to_str() {
            Some(text) => text.to_owned(),
            None => name.to_string_lossy().into_owned(),
        };
        let label = scrub_title_text(&text).unwrap_or_else(|| unnameable(words));
        Self(label)
    }
    /// The safe label of a Spell file's authored `name`: scrubbed like every ingress, and never empty.
    #[must_use]
    pub fn from_authored(name: &str) -> Self {
        Self(
            scrub_title_text(name)
                .unwrap_or_else(|| name.chars().filter(|ch| !ch.is_control()).collect()),
        )
    }
    /// The safe text to render.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One-line operating-system diagnostic made safe at its sole untrusted ingress.
///
/// Refusals and terminal outcomes carry this type rather than a raw [`String`], so every render
/// surface receives text that has already passed the central title-text scrub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticDetail(String);

impl DiagnosticDetail {
    /// Scrubs one untrusted operating-system diagnostic before it enters a renderable domain fact.
    #[must_use]
    pub fn from_untrusted(detail: &str) -> Self {
        Self(scrub_title_text(detail).unwrap_or_default())
    }

    /// Returns the centrally scrubbed diagnostic.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Safe renderable presentation of one spells-directory path.
///
/// Every spells-directory path enters the renderable domain through [`Self::from_untrusted`].
/// Filesystem code keeps the raw [`PathBuf`] before this boundary; the Spellbook, refusal prose,
/// and doctor receive only centrally scrubbed text through [`Self::as_str`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellFolder(String);

impl SpellFolder {
    /// Scrubs a path's lossy presentation once at the untrusted ingress.
    #[must_use]
    pub fn from_untrusted(path: &Path) -> Self {
        Self(scrub_title_text(&path.to_string_lossy()).unwrap_or_default())
    }

    /// Returns the centrally scrubbed path presentation.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The one vocabulary-routed label for a name that scrubs to nothing (D11).
fn unnameable(words: Words) -> String {
    format!("(unnameable {})", Term::Spell.display(words))
}

/// Why a Spellbook or one of its entries cannot be cast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpellRefusal {
    /// The spells directory exists but cannot be listed.
    SpellbookUnreadable {
        /// Folder that could not be read, minted with safe presentation text.
        folder: SpellFolder,
        /// Operating-system finding, scrubbed before rendering.
        detail: DiagnosticDetail,
    },
    /// An entry could be named but not inspected.
    EntryUninspectable {
        /// Exact entry identity.
        spell: SpellId,
        /// Safe entry label.
        name: SpellName,
    },
    /// The entry is not a regular executable file after following symlinks.
    NotRegularFile {
        /// Exact entry identity.
        spell: SpellId,
        /// Safe entry label.
        name: SpellName,
    },
    /// The regular file lacks an executable bit.
    NotExecutable {
        /// Exact entry identity.
        spell: SpellId,
        /// Safe entry label.
        name: SpellName,
    },
    /// The path cannot be represented in the login-shell command.
    NonUtf8Path {
        /// Exact entry identity.
        spell: SpellId,
        /// Safe entry label.
        name: SpellName,
    },
    /// The snapshotted entry changed or vanished before spawn.
    ChangedBeforeSpawn {
        /// Exact entry identity.
        spell: SpellId,
        /// Safe entry label.
        name: SpellName,
    },
    /// Login-shell composition refused a path word (a NUL; a single quote is escaped).
    UnquotablePath {
        /// Exact entry identity.
        spell: SpellId,
        /// Safe entry label.
        name: SpellName,
    },
    /// Fresh boundary entropy could not be read, so no child was spawned.
    EntropyUnavailable {
        /// Exact entry identity.
        spell: SpellId,
        /// Safe entry label.
        name: SpellName,
    },
    /// The operating system refused to create the child.
    SpawnFailed {
        /// Exact entry identity.
        spell: SpellId,
        /// Safe entry label.
        name: SpellName,
        /// Operating-system finding, scrubbed before rendering.
        detail: DiagnosticDetail,
    },
    /// Another Spell is already in flight.
    AlreadyRunning {
        /// Safe name of the unaffected in-flight Spell.
        running: SpellName,
    },
    /// `q` cannot quit while a Spell is running; `esc` is the cancellation gesture.
    QuitWhileRunning {
        /// Safe name of the unaffected in-flight Spell.
        running: SpellName,
    },
    /// The Spell's `# agentlemancer:` header cannot be used (`ADR-0045`), so whether it wants input is
    /// unknown and it is not cast.
    BadHeader {
        /// Exact entry identity.
        spell: SpellId,
        /// Safe entry label.
        name: SpellName,
        /// What is wrong with the header.
        problem: HeaderProblem,
    },
}

/// Filesystem fact about one named directory entry, gathered without interpreting its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellEntryKind {
    /// Metadata could not be obtained after following symlinks.
    Uninspectable,
    /// Metadata identifies something other than a regular file.
    NotRegular,
    /// A regular file without any executable bit.
    NotExecutable,
    /// A regular file carrying at least one executable bit.
    Executable,
}

/// Classifies one raw directory entry into the row the Spellbook must preserve.
///
/// This is the portable seam for names a supported filesystem can enumerate but the current
/// host cannot create in a test fixture. It performs no filesystem access.
///
/// The row is refused ([`SpellEntry::refusal`] is a [`SpellRefusal::NonUtf8Path`]) when its name
/// is not valid UTF-8, because such a path cannot be a `login_shell` argv word (D11). Otherwise
/// castability is exactly "a regular file carrying an executable bit after following symlinks",
/// and every other kind keeps its own visually distinct, typed, non-castable row.
#[must_use]
pub fn classify_entry(
    folder: &Path,
    file_name: OsString,
    kind: SpellEntryKind,
    header: &HeaderReading,
    words: Words,
) -> SpellEntry {
    let utf8 = file_name.to_str().is_some();
    let name = SpellName::from_file_name(&file_name, words);
    let id = SpellId::new(folder.join(file_name));
    let (mut castable, mut refusal) = if utf8 {
        row_refusal(kind, &id, &name)
    } else {
        (
            false,
            Some(SpellRefusal::NonUtf8Path {
                spell: id.clone(),
                name: name.clone(),
            }),
        )
    };
    let mut parsed = SpellHeader::NoInput;
    if castable {
        match read_header(header) {
            Ok(read) => parsed = read,
            Err(problem) => {
                castable = false;
                refusal = Some(SpellRefusal::BadHeader {
                    spell: id.clone(),
                    name: name.clone(),
                    problem,
                });
            }
        }
    }
    if utf8
        && kind == SpellEntryKind::NotExecutable
        && id
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(is_spell_file_name)
    {
        castable = true;
        refusal = None;
        parsed = SpellHeader::File;
    }
    SpellEntry {
        id,
        name,
        castable,
        refusal,
        header: parsed,
    }
}

/// Whether a file name ends with the exact bytes `.toml` and has at least one byte before them.
#[must_use]
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "the suffix is exactly lowercase `.toml` (ADR-0057): `x.TOML` stays a refused row"
)]
pub fn is_spell_file_name(name: &str) -> bool {
    name.len() > ".toml".len() && name.ends_with(".toml")
}

/// The typed refusal (or its absence) for a valid-UTF-8 row of each filesystem kind.
fn row_refusal(
    kind: SpellEntryKind,
    id: &SpellId,
    name: &SpellName,
) -> (bool, Option<SpellRefusal>) {
    match kind {
        SpellEntryKind::Executable => (true, None),
        SpellEntryKind::NotExecutable => (
            false,
            Some(SpellRefusal::NotExecutable {
                spell: id.clone(),
                name: name.clone(),
            }),
        ),
        SpellEntryKind::NotRegular => (
            false,
            Some(SpellRefusal::NotRegularFile {
                spell: id.clone(),
                name: name.clone(),
            }),
        ),
        SpellEntryKind::Uninspectable => (
            false,
            Some(SpellRefusal::EntryUninspectable {
                spell: id.clone(),
                name: name.clone(),
            }),
        ),
    }
}

/// The two prose forms a refusal can take (ADR-0007's footer budgeting).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// The remedy-bearing sentence.
    Full,
    /// The narrow-footer sentence.
    Compact,
}

impl SpellRefusal {
    /// Full remedy-bearing prose in the configured vocabulary.
    #[must_use]
    pub fn full_in(&self, words: Words) -> String {
        render_refusal(self, Form::Full, words)
    }
    /// Narrow-footer prose in the configured vocabulary.
    #[must_use]
    pub fn compact_in(&self, words: Words) -> String {
        render_refusal(self, Form::Compact, words)
    }

    /// Full refusal prose with only its leading Spell identity replaced by a doctor escape.
    ///
    /// Ordinary surfaces keep the centrally scrubbed [`SpellName`]. Doctor must instead expose
    /// the injective raw-filename escape, including for non-UTF-8 names. Matching only the exact
    /// generated prefix prevents identity text repeated inside a diagnostic from being changed.
    #[must_use]
    pub fn full_for_doctor_in(&self, identity: &str, words: Words) -> String {
        let prose = self.full_in(words);
        let Some(name) = refusal_name(self) else {
            return prose;
        };
        let prefix = spell_ref(name, words);
        let Some(remainder) = prose.strip_prefix(&prefix) else {
            return prose;
        };
        format!("{} '{identity}'{remainder}", Term::Spell.display(words))
    }
}

fn refusal_name(refusal: &SpellRefusal) -> Option<&SpellName> {
    match refusal {
        SpellRefusal::SpellbookUnreadable { .. } => None,
        SpellRefusal::EntryUninspectable { name, .. }
        | SpellRefusal::NotRegularFile { name, .. }
        | SpellRefusal::NotExecutable { name, .. }
        | SpellRefusal::NonUtf8Path { name, .. }
        | SpellRefusal::ChangedBeforeSpawn { name, .. }
        | SpellRefusal::UnquotablePath { name, .. }
        | SpellRefusal::EntropyUnavailable { name, .. }
        | SpellRefusal::BadHeader { name, .. }
        | SpellRefusal::SpawnFailed { name, .. } => Some(name),
        SpellRefusal::AlreadyRunning { running } | SpellRefusal::QuitWhileRunning { running } => {
            Some(running)
        }
    }
}

/// Dispatch only — one free function per variant, each written whole per `(words, form)`.
fn render_refusal(refusal: &SpellRefusal, form: Form, words: Words) -> String {
    match refusal {
        SpellRefusal::SpellbookUnreadable { folder, detail } => {
            spellbook_unreadable(folder, detail.as_str(), form, words)
        }
        SpellRefusal::EntryUninspectable { name, .. } => entry_uninspectable(name, form, words),
        SpellRefusal::NotRegularFile { name, .. } => not_regular_file(name, form, words),
        SpellRefusal::NotExecutable { name, .. } => not_executable(name, form, words),
        SpellRefusal::NonUtf8Path { name, .. } => non_utf8_path(name, form, words),
        SpellRefusal::ChangedBeforeSpawn { name, .. } => changed_before_spawn(name, form, words),
        SpellRefusal::UnquotablePath { name, .. } => unquotable_path(name, form, words),
        SpellRefusal::EntropyUnavailable { name, .. } => entropy_unavailable(name, form, words),
        SpellRefusal::SpawnFailed { name, detail, .. } => {
            spawn_failed(name, detail.as_str(), words)
        }
        SpellRefusal::AlreadyRunning { running } => already_running(running, form, words),
        SpellRefusal::QuitWhileRunning { running } => quit_while_running(running, form, words),
        SpellRefusal::BadHeader { name, problem, .. } => bad_header(name, problem, form, words),
    }
}

/// The safe, vocabulary-routed reference naming what would have been cast (D1 — a refusal names
/// what it refuses; the domain noun never reads as the wrong verb in either column).
fn spell_ref(name: &SpellName, words: Words) -> String {
    format!("{} '{}'", Term::Spell.display(words), name.as_str())
}

/// [`SpellRefusal::SpellbookUnreadable`] — the directory itself is the refused thing.
fn spellbook_unreadable(folder: &SpellFolder, detail: &str, form: Form, words: Words) -> String {
    let overlay = Term::Spellbook.display(words);
    let folder = folder.as_str();
    match form {
        Form::Full => format!("{overlay} could not be read at {folder}: {detail}"),
        Form::Compact => format!("{overlay} unreadable at {folder}: {detail}"),
    }
}

/// [`SpellRefusal::EntryUninspectable`] — a name, but no metadata answer.
fn entry_uninspectable(name: &SpellName, form: Form, words: Words) -> String {
    let reference = spell_ref(name, words);
    match form {
        Form::Full => {
            format!("{reference} could not be inspected — its file metadata is unavailable")
        }
        Form::Compact => format!("{reference} could not be inspected"),
    }
}

/// [`SpellRefusal::NotRegularFile`] — followed metadata is not a regular file (a directory, a
/// symlink to one, a broken link).
fn not_regular_file(name: &SpellName, form: Form, words: Words) -> String {
    let reference = spell_ref(name, words);
    match form {
        Form::Full => format!("{reference} is not a regular file after following symlinks"),
        Form::Compact => format!("{reference} is not a regular file"),
    }
}

/// [`SpellRefusal::NotExecutable`] — the remedy is the one D11 names.
fn not_executable(name: &SpellName, form: Form, words: Words) -> String {
    let reference = spell_ref(name, words);
    match form {
        Form::Full => format!("{reference} is not executable — make it so with `chmod +x`"),
        Form::Compact => format!("{reference} is not executable; run `chmod +x`"),
    }
}

/// [`SpellRefusal::NonUtf8Path`] — never an escape, never a silent skip.
fn non_utf8_path(name: &SpellName, form: Form, words: Words) -> String {
    let reference = spell_ref(name, words);
    match form {
        Form::Full => format!(
            "{reference} has a filename that is not valid UTF-8, so it cannot be started through the login shell"
        ),
        Form::Compact => format!("{reference} is not valid UTF-8 and cannot be started"),
    }
}

/// [`SpellRefusal::ChangedBeforeSpawn`] — D11's revalidation refused, with the reopening remedy.
fn changed_before_spawn(name: &SpellName, form: Form, words: Words) -> String {
    let reference = spell_ref(name, words);
    let overlay = Term::Spellbook.display(words);
    match form {
        Form::Full => format!(
            "{reference} changed or vanished before it could start — reopen the {overlay} to re-list it"
        ),
        Form::Compact => format!("{reference} changed before it could start; reopen the {overlay}"),
    }
}

/// [`SpellRefusal::UnquotablePath`] — a NUL in the path, the one byte the login shell cannot be
/// given (a single quote is escaped, ADR-0010's 2026-11-12 amendment).
fn unquotable_path(name: &SpellName, form: Form, words: Words) -> String {
    let reference = spell_ref(name, words);
    match form {
        Form::Full => {
            format!("{reference} has a path the login shell cannot be given: it holds a NUL byte")
        }
        Form::Compact => format!("{reference} — its path holds a NUL byte"),
    }
}

/// [`SpellRefusal::EntropyUnavailable`] — D17's failing-closed boundary: a forgeable boundary is
/// worse than a Spell that did not run.
fn entropy_unavailable(name: &SpellName, form: Form, words: Words) -> String {
    let reference = spell_ref(name, words);
    match form {
        Form::Full => {
            format!("{reference} could not start: fresh random boundary bytes were unavailable")
        }
        Form::Compact => format!("{reference} could not start: no random boundary bytes"),
    }
}

/// [`SpellRefusal::SpawnFailed`] — the operating system refused the child, in its own words.
///
/// The refusal has nothing to shed between the full and compact tiers (ADR-0007), so both forms
/// render the same words — the honest answer rather than an invented abbreviation.
fn spawn_failed(name: &SpellName, detail: &str, words: Words) -> String {
    let reference = spell_ref(name, words);
    format!("{reference} could not start: {detail}")
}

/// [`SpellRefusal::AlreadyRunning`] — one at a time, never queued (D5).
fn already_running(running: &SpellName, form: Form, words: Words) -> String {
    let reference = spell_ref(running, words);
    match form {
        // The domain noun stays in the sentence whole rather than pinned to the reference,
        // because "one Spell at a time" vs "one script at a time" is a vocabulary distinction a
        // user reads as prose (D15).
        Form::Full => format!(
            "{reference} is already running — only one {} runs at a time",
            Term::Spell.display(words)
        ),
        Form::Compact => format!("{reference} is already running"),
    }
}

/// [`SpellRefusal::QuitWhileRunning`] — `q` is refused; `esc` is named as the way out (D5).
fn quit_while_running(running: &SpellName, form: Form, words: Words) -> String {
    let reference = spell_ref(running, words);
    match form {
        Form::Full => format!("{reference} is running — press `esc` to cancel it before quitting"),
        Form::Compact => format!("{reference} is running — press `esc` first, not `q`"),
    }
}

/// One entry in a directory snapshot, preserving raw identity even when labels collide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellEntry {
    /// Exact raw-path identity.
    pub id: SpellId,
    /// Safe ordinary-surface label.
    pub name: SpellName,
    /// Whether Enter may proceed to immediate revalidation.
    pub castable: bool,
    /// Typed reason when the row is not castable.
    pub refusal: Option<SpellRefusal>,
    /// What the Spell's header says: [`SpellHeader::NoInput`] for every row that is not castable.
    pub header: SpellHeader,
}

impl SpellEntry {
    /// Re-runs the D11 castability gates against fresh filesystem facts, immediately before spawn.
    ///
    /// `fresh_kind` is what a fresh followed-metadata read reports right now; `fresh_name_is_utf8`
    /// is whether the entry's raw name still decodes as UTF-8 (the gate that decides whether it
    /// can be a `login_shell` argv word). The snapshotted row was castable when it was drawn; any
    /// deviation now is a refusal — including a header that no longer reads as it did.
    ///
    /// # Errors
    ///
    /// [`SpellRefusal::NonUtf8Path`] when the name is no longer valid UTF-8, or
    /// [`SpellRefusal::ChangedBeforeSpawn`] when the entry no longer reads as a regular executable
    /// file (including having vanished) or its header reads differently or not at all. No process
    /// is spawned by a refused revalidation.
    pub fn revalidate(
        &self,
        fresh_kind: SpellEntryKind,
        fresh_name_is_utf8: bool,
        fresh_header: &HeaderReading,
    ) -> Result<(), SpellRefusal> {
        if !fresh_name_is_utf8 {
            return Err(SpellRefusal::NonUtf8Path {
                spell: self.id.clone(),
                name: self.name.clone(),
            });
        }
        if self.header == SpellHeader::File {
            return if fresh_kind == SpellEntryKind::NotExecutable {
                Ok(())
            } else {
                Err(SpellRefusal::ChangedBeforeSpawn {
                    spell: self.id.clone(),
                    name: self.name.clone(),
                })
            };
        }
        if fresh_kind != SpellEntryKind::Executable {
            return Err(SpellRefusal::ChangedBeforeSpawn {
                spell: self.id.clone(),
                name: self.name.clone(),
            });
        }
        if read_header(fresh_header).as_ref() != Ok(&self.header) {
            return Err(SpellRefusal::ChangedBeforeSpawn {
                spell: self.id.clone(),
                name: self.name.clone(),
            });
        }
        Ok(())
    }
}

/// Bytes read for a Spell's header (`ADR-0045`, the one-way door of its spelling).
pub const HEADER_READ_BYTES: usize = 4096;
/// Lines of the read window that are examined for a header.
pub const HEADER_LINES: usize = 16;
/// The most Unicode scalar values a header's label may hold.
pub const LABEL_MAX_CHARS: usize = 64;
/// The most Unicode scalar values a typed line may hold.
pub const INPUT_MAX_CHARS: usize = 1024;
/// The bytes a header line begins with, at column 0.
pub const HEADER_PREFIX: &str = "# agentlemancer:";
/// The longest piece of a malformed header line a diagnostic carries, in characters.
const MALFORMED_TEXT_CHARS: usize = 120;

/// A Spell's input label, raw (foreign); drawn only as [`SpellLabel::inert`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellLabel(String);

impl SpellLabel {
    /// The label as the Spell's file spells it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The label as it may be drawn: control and bidi characters encoded.
    #[must_use]
    pub fn inert(&self) -> InertText {
        InertText::from_untrusted(&self.0)
    }
}

/// What a Spell's header says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpellHeader {
    /// No header: the Spell casts in one key and is given no input.
    NoInput,
    /// `# agentlemancer: input "<label>"`: the Spellbook asks for a line first.
    Input(SpellLabel),
    /// A Spell file (`<name>.toml`, not executable): it has no header; the cast reads and checks it
    /// (ADR-0057), so nothing about its inputs is known until then.
    File,
}

/// What discovery could read of a Spell's head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderReading {
    /// Not read: the row is not castable for another reason.
    NotRead,
    /// At most [`HEADER_READ_BYTES`] bytes of the file; `whole`: the file ended within them.
    Bytes {
        /// The bytes read.
        bytes: Vec<u8>,
        /// Whether the file ended inside the window.
        whole: bool,
    },
    /// The read failed.
    Unreadable(DiagnosticDetail),
}

/// Why a header cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderProblem {
    /// The file's head could not be read.
    Unreadable {
        /// The operating system's finding, scrubbed.
        found: DiagnosticDetail,
    },
    /// A header line is not UTF-8.
    NotUtf8 {
        /// Its line number, from 1.
        line: usize,
    },
    /// A header line is not `# agentlemancer: input "<label>"`.
    Malformed {
        /// Its line number, from 1.
        line: usize,
        /// Its first 120 characters, raw (inert when drawn).
        text: String,
    },
    /// The label is empty.
    EmptyLabel {
        /// Its line number, from 1.
        line: usize,
    },
    /// The label is longer than [`LABEL_MAX_CHARS`].
    LabelTooLong {
        /// Its line number, from 1.
        line: usize,
        /// How many characters it has.
        chars: usize,
    },
    /// Two header lines.
    Repeated {
        /// The first one's line number.
        first: usize,
        /// The second one's line number.
        second: usize,
    },
    /// A header candidate the read window ended inside: it begins `# agentlemancer:` or a prefix of it.
    Truncated {
        /// Its line number, from 1.
        line: usize,
    },
}

impl HeaderProblem {
    /// Its words, every foreign part inert.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Self::Unreadable { found } => {
                format!("its header could not be read: {}", found.as_str())
            }
            Self::NotUtf8 { line } => {
                format!("line {line}, its agentlemancer header, is not UTF-8")
            }
            Self::Malformed { line, text } => format!(
                "line {line} is not `# agentlemancer: input \"<label>\"`: {}",
                InertText::from_untrusted(text).as_str()
            ),
            Self::EmptyLabel { line } => format!("line {line}'s input label is empty"),
            Self::LabelTooLong { line, chars } => format!(
                "line {line}'s input label is {chars} characters long, more than {LABEL_MAX_CHARS}"
            ),
            Self::Repeated { first, second } => {
                format!("lines {first} and {second} are both agentlemancer headers")
            }
            Self::Truncated { line } => format!(
                "line {line}, an agentlemancer header, is cut off by the {HEADER_READ_BYTES}-byte read limit"
            ),
        }
    }
}

/// One line of the read window and whether its newline (or the file's end) was read.
struct WindowLine<'a> {
    bytes: &'a [u8],
    complete: bool,
}

/// The lines of a read window, at most [`HEADER_LINES`]. The piece after a final `\n` is no line.
fn window_lines(bytes: &[u8], whole: bool) -> Vec<WindowLine<'_>> {
    let window = &bytes[..bytes.len().min(HEADER_READ_BYTES)];
    let mut lines = Vec::new();
    let mut start = 0;
    for (at, byte) in window.iter().enumerate() {
        if lines.len() == HEADER_LINES {
            return lines;
        }
        if *byte == b'\n' {
            lines.push(WindowLine {
                bytes: &window[start..at],
                complete: true,
            });
            start = at + 1;
        }
    }
    if start < window.len() && lines.len() < HEADER_LINES {
        lines.push(WindowLine {
            bytes: &window[start..],
            complete: whole,
        });
    }
    lines
}

/// Reads the header from `reading`.
///
/// The first [`HEADER_LINES`] lines of the first [`HEADER_READ_BYTES`] bytes are examined. A
/// complete line beginning `# agentlemancer:` at column 0 is a header line (two are
/// [`HeaderProblem::Repeated`]); a cut line (the window ended inside it) beginning so, or
/// beginning a proper prefix of it, is a header that cannot be read, never "no header".
///
/// # Errors
///
/// [`HeaderProblem`] for every case the format calls a diagnostic; with several problems, the
/// first in line order.
pub fn read_header(reading: &HeaderReading) -> Result<SpellHeader, HeaderProblem> {
    let (bytes, whole) = match reading {
        HeaderReading::NotRead => return Ok(SpellHeader::NoInput),
        HeaderReading::Unreadable(found) => {
            return Err(HeaderProblem::Unreadable {
                found: found.clone(),
            });
        }
        HeaderReading::Bytes { bytes, whole } => (bytes.as_slice(), *whole),
    };
    let mut first: Option<(usize, SpellLabel)> = None;
    let mut cut = None;
    for (index, line) in window_lines(bytes, whole).iter().enumerate() {
        let number = index + 1;
        if line.complete {
            if !line.bytes.starts_with(HEADER_PREFIX.as_bytes()) {
                continue;
            }
            let label = parse_header_line(number, line.bytes)?;
            if let Some((earlier, _)) = &first {
                return Err(HeaderProblem::Repeated {
                    first: *earlier,
                    second: number,
                });
            }
            first = Some((number, label));
        } else if line.bytes.starts_with(HEADER_PREFIX.as_bytes())
            || HEADER_PREFIX.as_bytes().starts_with(line.bytes)
        {
            cut = Some(number);
        }
    }
    if let Some(line) = cut {
        return Err(HeaderProblem::Truncated { line });
    }
    Ok(first.map_or(SpellHeader::NoInput, |(_, label)| SpellHeader::Input(label)))
}

/// One complete header line's label, or what is wrong with it.
fn parse_header_line(number: usize, raw: &[u8]) -> Result<SpellLabel, HeaderProblem> {
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    let Ok(text) = std::str::from_utf8(raw) else {
        return Err(HeaderProblem::NotUtf8 { line: number });
    };
    let malformed = || HeaderProblem::Malformed {
        line: number,
        text: text.chars().take(MALFORMED_TEXT_CHARS).collect(),
    };
    let Some(rest) = text
        .strip_prefix(HEADER_PREFIX)
        .and_then(|rest| rest.strip_prefix(" input \""))
    else {
        return Err(malformed());
    };
    let Some((label, after)) = rest.split_once('"') else {
        return Err(malformed());
    };
    if !after.chars().all(|ch| ch == ' ' || ch == '\t') {
        return Err(malformed());
    }
    let chars = label.chars().count();
    if chars == 0 {
        return Err(HeaderProblem::EmptyLabel { line: number });
    }
    if chars > LABEL_MAX_CHARS {
        return Err(HeaderProblem::LabelTooLong {
            line: number,
            chars,
        });
    }
    Ok(SpellLabel(label.to_owned()))
}

/// A line typed for a Spell, validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellInput(String);

/// Why a typed line cannot be given to a Spell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputProblem {
    /// No characters.
    Empty,
    /// More than [`INPUT_MAX_CHARS`] characters.
    TooLong,
    /// It holds a NUL, which an environment value cannot.
    Nul,
}

impl SpellInput {
    /// Validates the typed line: 1 to [`INPUT_MAX_CHARS`] characters, no NUL.
    ///
    /// # Errors
    ///
    /// [`InputProblem`] for an empty, over-long or NUL-holding line.
    pub fn new(line: String) -> Result<Self, InputProblem> {
        if line.is_empty() {
            return Err(InputProblem::Empty);
        }
        if line.contains('\0') {
            return Err(InputProblem::Nul);
        }
        if line.chars().count() > INPUT_MAX_CHARS {
            return Err(InputProblem::TooLong);
        }
        Ok(Self(line))
    }

    /// The exact line typed.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// [`SpellRefusal::BadHeader`] — the header is a diagnostic; nothing is cast.
fn bad_header(name: &SpellName, problem: &HeaderProblem, form: Form, words: Words) -> String {
    let reference = spell_ref(name, words);
    let problem = problem.words();
    match form {
        Form::Full => format!(
            "{reference} cannot start: {problem} — fix its agentlemancer header and reopen the {}",
            Term::Spellbook.display(words)
        ),
        Form::Compact => format!("{reference}: unusable agentlemancer header — {problem}"),
    }
}

/// The three honest outcomes of listing the spells directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpellbookSnapshot {
    /// The folder does not exist; Summon is still available and there are no user Spells.
    Absent {
        /// Missing folder that was inspected, minted with safe presentation text.
        folder: SpellFolder,
    },
    /// Entries were read and sorted by raw filename bytes.
    Present {
        /// Folder that was listed, minted with safe presentation text.
        folder: SpellFolder,
        /// Flat entries in raw-byte order.
        entries: Vec<SpellEntry>,
    },
    /// The folder exists but cannot be read.
    Refused(SpellRefusal),
}

/// Card-derived facts frozen when the Spellbook opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedSpellContext {
    /// Selected Card identity; its Harness and Session cannot disagree.
    pub card: CardId,
    /// Last recorded Session folder, if any.
    pub folder: Option<PathBuf>,
    /// Crypt identity, absent for the no-folder Crypt.
    pub crypt: Option<CryptId>,
    /// Worktree toplevel identity, if chambered.
    pub chamber: Option<ChamberId>,
    /// Three-state repository observation.
    pub repo_root: Option<RepoRoot>,
}

/// Card-derived facts frozen when the Spellbook opens.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SpellContext {
    /// One coherent selected Card snapshot, or no selected Card.
    pub selected: Option<SelectedSpellContext>,
}

/// Closed environment edit: eight context names removed, the known facts and the typed line
/// optionally inserted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellEnvironment {
    /// Names to remove from the inherited environment before insertion.
    pub remove: Vec<&'static str>,
    /// Exact values to insert.
    pub set: BTreeMap<&'static str, OsString>,
}

const SESSION_ID: &str = "AGENTLEMANCER_SESSION_ID";
const HARNESS: &str = "AGENTLEMANCER_HARNESS";
const FOLDER: &str = "AGENTLEMANCER_FOLDER";
const CRYPT: &str = "AGENTLEMANCER_CRYPT";
const CHAMBER: &str = "AGENTLEMANCER_CHAMBER";
const REPO_ROOT: &str = "AGENTLEMANCER_REPO_ROOT";
const PANE: &str = "AGENTLEMANCER_PANE";
const INPUT: &str = "AGENTLEMANCER_INPUT";

/// The eight names a context edit always removes — the six facts, the typed input and every
/// reserved-but-exported context name (D8). A closed set, never a wildcard.
const CONTEXT_NAMES: [&str; 8] = [
    SESSION_ID, HARNESS, FOLDER, CRYPT, CHAMBER, REPO_ROOT, PANE, INPUT,
];

/// Builds the permanent environment contract from one frozen selection snapshot.
///
/// The closed removal set is always present; the six Card-derived facts are inserted only when
/// known, with D8's exact values. `AGENTLEMANCER_REPO_ROOT` is absent for both
/// [`RepoRoot::NotARepository`] and [`RepoRoot::Unknown`] — absence is the only honest way to say
/// "unknown" (D12), never the empty string. Operational names (`AGENTLEMANCER_CONFIG_DIR`,
/// `AGENTLEMANCER_DATA_DIR`) are never touched. `AGENTLEMANCER_INPUT` is set only from `input` —
/// the line typed into the Spellbook's field — and is removed from the inherited environment
/// whatever agentlemancer's own environment holds (`ADR-0045`).
#[must_use]
pub fn environment(context: &SpellContext, input: Option<&SpellInput>) -> SpellEnvironment {
    let mut set = BTreeMap::new();
    if let Some(selected) = &context.selected {
        set.insert(SESSION_ID, OsString::from(selected.card.session.as_str()));
        set.insert(HARNESS, OsString::from(selected.card.harness.wire_name()));
        if let Some(folder) = &selected.folder {
            set.insert(FOLDER, folder.as_os_str().to_owned());
        }
        if let Some(crypt) = &selected.crypt {
            set.insert(CRYPT, crypt.as_path().as_os_str().to_owned());
        }
        if let Some(chamber) = &selected.chamber {
            set.insert(CHAMBER, chamber.as_path().as_os_str().to_owned());
        }
        if let Some(RepoRoot::Root(root)) = &selected.repo_root {
            set.insert(REPO_ROOT, root.as_os_str().to_owned());
        }
    }
    if let Some(input) = input {
        set.insert(INPUT, OsString::from(input.as_str()));
    }
    SpellEnvironment {
        remove: CONTEXT_NAMES.to_vec(),
        set,
    }
}

/// Which captured stream produced a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellStream {
    /// Child standard output.
    Stdout,
    /// Child standard error.
    Stderr,
}
/// Honest attribution for captured bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellAttribution {
    /// Bytes observed before this stream's boundary.
    LoginShellDiagnostics,
    /// Bytes observed after this stream's boundary.
    Spell,
    /// A line agentlemancer itself wrote about a Step (ADR-0057 T1–T7); drawn without a stream prefix.
    Step,
}

/// One safe retained line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptLine {
    /// Producing stream.
    pub stream: SpellStream,
    /// Attribution established by that stream's own boundary.
    pub attribution: SpellAttribution,
    /// Scrubbed text, capped on a character boundary.
    pub text: String,
    /// Whether a line cap or missing newline made this visibly incomplete.
    pub incomplete: bool,
}

/// Why the direct child reached a terminal state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalCause {
    /// Cancellation was initiated by `esc`.
    Cancelled,
    /// agentlemancer shutdown was initiated by `ctrl+c`.
    Shutdown,
    /// Exact ordinary exit code.
    Exit(i32),
    /// Exact terminating signal.
    Signal(i32),
    /// Process observation or reaping failed after a child had been spawned.
    ProcessFailure {
        /// Operation that could not be completed.
        operation: String,
        /// Scrubbed operating-system finding.
        detail: DiagnosticDetail,
    },
}
/// Whether both stream boundaries arrived by terminal completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupClassification {
    /// Both stream boundaries arrived.
    Started,
    /// One or both stream boundaries did not arrive.
    NeverStarted,
}
/// Whether both streams reached EOF inside the post-terminal grace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputCompleteness {
    /// Both pipes reached EOF within the grace.
    Complete,
    /// At least one pipe did not reach EOF within the grace.
    VisiblyIncomplete,
}

/// Composite result retaining all independent facts from one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellOutcome {
    /// Terminal cause, with cancellation/shutdown precedence fixed at initiation.
    pub terminal: TerminalCause,
    /// Both-boundaries classification.
    pub startup: StartupClassification,
    /// Pipe-drain completeness.
    pub output: OutputCompleteness,
}

impl SpellOutcome {
    /// Full outcome prose in the configured vocabulary.
    #[must_use]
    pub fn full_in(&self, name: &SpellName, words: Words) -> String {
        compose_outcome(self, name, words, true)
    }
    /// Narrow-footer outcome prose in the configured vocabulary.
    #[must_use]
    pub fn compact_in(&self, name: &SpellName, words: Words) -> String {
        compose_outcome(self, name, words, false)
    }
}

/// One composite status line naming what ran (D1) and every independent fact that happened (D17's
/// product, not a winner). The terminal, startup and output clauses are operational labels —
/// exempt from translation, byte-identical in both columns — while the identity routes the domain
/// noun through [`Term::Spell`]; joining three self-contained clauses with separators cannot make
/// either vocabulary read ungrammatically, which is the property `ADR-0015`'s grammar rule guards.
fn compose_outcome(outcome: &SpellOutcome, name: &SpellName, words: Words, full: bool) -> String {
    let identity = spell_ref(name, words);
    let terminal = terminal_clause(&outcome.terminal);
    let startup = startup_clause(outcome.startup);
    let output = output_clause(outcome.output);
    if full {
        format!("{identity}: {terminal}; {startup}; {output}")
    } else {
        format!("{identity}: {terminal}, {startup}, {output}")
    }
}

/// [`TerminalCause`] as prose — operational, identical in both vocabularies.
fn terminal_clause(cause: &TerminalCause) -> String {
    match cause {
        TerminalCause::Cancelled => "cancelled".to_owned(),
        TerminalCause::Shutdown => "shutdown".to_owned(),
        TerminalCause::Exit(0) => "finished: done (exit 0)".to_owned(),
        TerminalCause::Exit(code) => format!("exited with status {code}"),
        TerminalCause::Signal(signal) => format!("killed by signal {signal}"),
        TerminalCause::ProcessFailure { operation, detail } => {
            format!("process {operation} failed: {}", detail.as_str())
        }
    }
}

/// [`StartupClassification`] as prose — operational, identical in both vocabularies.
fn startup_clause(startup: StartupClassification) -> &'static str {
    match startup {
        StartupClassification::Started => "started",
        StartupClassification::NeverStarted => "never started",
    }
}

/// [`OutputCompleteness`] as prose — operational, identical in both vocabularies.
fn output_clause(output: OutputCompleteness) -> &'static str {
    match output {
        OutputCompleteness::Complete => "output complete",
        OutputCompleteness::VisiblyIncomplete => "output incomplete",
    }
}

/// Bounded transcript owned by one successful OS spawn generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    generation: u64,
    lines: Vec<TranscriptLine>,
    retained_bytes: usize,
    dropped_lines: usize,
}

impl Transcript {
    /// Starts an empty committed transcript for `generation`.
    #[must_use]
    pub fn new(generation: u64) -> Self {
        Self {
            generation,
            lines: Vec::new(),
            retained_bytes: 0,
            dropped_lines: 0,
        }
    }
    /// Accepts decoded content only when the writer belongs to this generation.
    ///
    /// The retained representation is measured post-scrub: each line costs its UTF-8 bytes plus
    /// one framing byte, and old head lines are dropped — never silently, [`Self::dropped_lines`]
    /// counts them — until the newest output fits [`TRANSCRIPT_CAP_BYTES`].
    pub fn push(&mut self, generation: u64, line: TranscriptLine) {
        if generation != self.generation {
            return;
        }
        let cost = line.text.len().saturating_add(1);
        while !self.lines.is_empty()
            && self.retained_bytes.saturating_add(cost) > TRANSCRIPT_CAP_BYTES
        {
            let removed = self.lines.remove(0);
            self.retained_bytes = self
                .retained_bytes
                .saturating_sub(removed.text.len().saturating_add(1));
            self.dropped_lines += 1;
        }
        self.retained_bytes = self.retained_bytes.saturating_add(cost);
        self.lines.push(line);
    }
    /// Records complete lines dropped by the bounded process-reader transport.
    pub fn record_dropped_lines(&mut self, generation: u64, count: usize) {
        if generation == self.generation {
            self.dropped_lines = self.dropped_lines.saturating_add(count);
        }
    }
    /// Retained newest lines in reader-observed merge order.
    #[must_use]
    pub fn lines(&self) -> &[TranscriptLine] {
        &self.lines
    }
    /// Retained post-scrub storage, always bounded by [`TRANSCRIPT_CAP_BYTES`].
    ///
    /// Each line costs its UTF-8 bytes plus one framing byte, so blank lines cannot create an
    /// unbounded vector while reporting zero retained bytes.
    #[must_use]
    pub const fn retained_bytes(&self) -> usize {
        self.retained_bytes
    }
    /// Number of complete head lines discarded to retain the newest output.
    #[must_use]
    pub const fn dropped_lines(&self) -> usize {
        self.dropped_lines
    }
}

/// One-at-a-time run ownership and replacement semantics, independent of process mechanics.
#[derive(Debug)]
pub struct SpellHistory {
    /// The reserved-or-committed run in flight, with its generation and safe name; `None` when
    /// nothing holds the one-at-a-time slot.
    current: Option<(u64, SpellName)>,
    /// Retained transcript of the latest committed generation.
    transcript: Option<Transcript>,
    /// Safe identity of the latest committed generation, retained beside its transcript.
    latest_name: Option<SpellName>,
    /// Most recently completed typed outcome of an executable Spell.
    outcome: Option<SpellOutcome>,
    /// The account of the latest Spell file's cast; exactly one of this and `outcome` is `Some`
    /// for the latest committed cast.
    steps: Option<steps::StepsRecord>,
    /// Next generation to mint.
    next_generation: u64,
}

/// Opaque generation reserved before process spawn without replacing retained history yet.
#[derive(Debug, PartialEq, Eq)]
pub struct SpellReservation {
    generation: u64,
    name: SpellName,
}

/// Opaque witness that the operating system created the child for one reserved generation.
///
/// Unlike [`SpellReservation`], this remains valid after the spawn commit and is therefore the
/// token the shell keeps beside the running process until terminal completion.
#[derive(Debug, PartialEq, Eq)]
pub struct CommittedSpell {
    generation: u64,
}

impl CommittedSpell {
    /// Generation attached to this run's readers and transcript.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }
}

impl SpellReservation {
    /// Generation attached to every reader owned by the prospective run.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }
}

impl SpellHistory {
    /// Creates empty process-lifetime history.
    #[must_use]
    pub fn new() -> Self {
        Self {
            current: None,
            transcript: None,
            latest_name: None,
            outcome: None,
            steps: None,
            next_generation: 1,
        }
    }

    /// Reserves one generation before spawn while preserving the completed transcript.
    ///
    /// # Errors
    ///
    /// [`SpellRefusal::AlreadyRunning`] naming the unaffected current run (D5 — one at a time,
    /// never queued).
    pub fn reserve(&mut self, name: SpellName) -> Result<SpellReservation, SpellRefusal> {
        if let Some((_, running)) = &self.current {
            return Err(SpellRefusal::AlreadyRunning {
                running: running.clone(),
            });
        }
        let generation = self.next_generation;
        self.next_generation += 1;
        self.current = Some((generation, name.clone()));
        Ok(SpellReservation { generation, name })
    }

    /// Commits replacement history after and only after the operating system created a child.
    ///
    /// This is the only moment the retained transcript is replaced (D18): the fresh generation
    /// starts empty, and whatever completed run came before it is discarded.
    #[must_use]
    pub fn commit_spawn(&mut self, reservation: SpellReservation) -> CommittedSpell {
        self.transcript = Some(Transcript::new(reservation.generation));
        self.latest_name = Some(reservation.name.clone());
        self.current = Some((reservation.generation, reservation.name));
        self.steps = None;
        CommittedSpell {
            generation: reservation.generation,
        }
    }

    /// Names the reserved cast after the Spell file's authored `name`, once the checker has read it.
    pub fn name_reserved(&mut self, reservation: &mut SpellReservation, name: SpellName) {
        if let Some((current, held)) = &mut self.current
            && *current == reservation.generation
        {
            *held = name.clone();
        }
        reservation.name = name;
    }

    /// Commits replacement history for a Spell file at its first attempted effect (D18): the
    /// transcript starts empty and the account replaces the previous cast's, executable or not.
    #[must_use]
    pub fn commit_steps(
        &mut self,
        reservation: SpellReservation,
        record: steps::StepsRecord,
    ) -> CommittedSpell {
        let committed = self.commit_spawn(reservation);
        self.outcome = None;
        self.steps = Some(record);
        committed
    }

    /// Replaces the committed account with its latest state.
    pub fn update_steps(&mut self, generation: u64, record: steps::StepsRecord) {
        if self
            .transcript
            .as_ref()
            .is_some_and(|t| t.generation == generation)
        {
            self.steps = Some(record);
        }
    }

    /// Releases the slot of a settled Spell file's cast, keeping its final account.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "the by-value token marks the cast as spent, like `completed`"
    )]
    pub fn settled(&mut self, run: CommittedSpell, record: steps::StepsRecord) {
        let CommittedSpell { generation } = run;
        if let Some((current, _)) = &self.current
            && *current == generation
        {
            self.current = None;
        }
        self.update_steps(generation, record);
    }

    /// The account of the latest Spell file's cast.
    #[must_use]
    pub fn steps(&self) -> Option<&steps::StepsRecord> {
        self.steps.as_ref()
    }

    /// Releases a no-child reservation without changing the retained completed run.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "taking the token by value spends it, so a released reservation cannot be used again (ADR-0023)"
    )]
    pub fn abort_spawn(&mut self, reservation: SpellReservation) {
        let SpellReservation { generation, .. } = reservation;
        if let Some((current, _)) = &self.current
            && *current == generation
        {
            self.current = None;
        }
    }

    /// Records terminal outcome while retaining its transcript until another spawn commits.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "taking the token by value spends it, so a completed run cannot be completed twice (ADR-0023)"
    )]
    pub fn completed(&mut self, run: CommittedSpell, outcome: SpellOutcome) {
        let CommittedSpell { generation } = run;
        if let Some((current, _)) = &self.current
            && *current == generation
        {
            self.current = None;
        }
        self.outcome = Some(outcome);
    }

    /// Current in-flight safe name, if any.
    #[must_use]
    pub fn running(&self) -> Option<&SpellName> {
        self.current.as_ref().map(|(_, name)| name)
    }

    /// Current or most recently completed committed transcript.
    #[must_use]
    pub fn transcript(&self) -> Option<&Transcript> {
        self.transcript.as_ref()
    }
    /// Safe name paired with [`Self::transcript`] for the latest spawned run.
    ///
    /// It survives terminal completion and no-child refusals exactly as long as that transcript,
    /// so reopening the Spellbook can title completed output without rediscovering filesystem
    /// identity.
    #[must_use]
    pub fn transcript_name(&self) -> Option<&SpellName> {
        self.latest_name.as_ref()
    }

    /// Mutable transcript only for the current generation; old readers receive no target.
    pub fn transcript_for(&mut self, generation: u64) -> Option<&mut Transcript> {
        self.transcript
            .as_mut()
            .filter(|transcript| transcript.generation == generation)
    }

    /// Most recently completed typed outcome.
    #[must_use]
    pub fn outcome(&self) -> Option<&SpellOutcome> {
        self.outcome.as_ref()
    }
}

impl Default for SpellHistory {
    fn default() -> Self {
        Self::new()
    }
}

/// Per-stream incremental decoder and boundary classifier.
#[derive(Debug)]
pub struct StreamDecoder {
    stream: SpellStream,
    boundary: String,
    /// Post-decode, post-scrub current line in fixed-capacity storage.
    partial: [u8; LINE_CAP_BYTES],
    partial_len: usize,
    /// At most one incomplete UTF-8 scalar carried across operating-system reads.
    utf8_remainder: [u8; 3],
    utf8_remainder_len: u8,
    /// Whether input beyond the line cap has been discarded from this line.
    partial_truncated: bool,
    /// Bytes still matching the private boundary at the start of this line.
    boundary_matched_bytes: usize,
    /// Whether this line can still be the exact private boundary.
    boundary_possible: bool,
    /// Whether this stream has consumed its exact private boundary.
    saw_boundary: bool,
}

/// Borrowed view of the decoder's complete output-derived retained state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamDecoderRetention<'a> {
    /// Occupied bytes in the fixed 4 KiB post-decode, post-scrub line store.
    pub partial: &'a [u8],
    /// Occupied bytes in the fixed three-byte cross-read UTF-8 remainder store.
    pub utf8_remainder: &'a [u8],
}

impl StreamDecoder {
    /// Creates a decoder for one exact boundary line.
    #[must_use]
    pub fn new(stream: SpellStream, boundary: String) -> Self {
        Self {
            stream,
            boundary,
            partial: [0; LINE_CAP_BYTES],
            partial_len: 0,
            utf8_remainder: [0; 3],
            utf8_remainder_len: 0,
            partial_truncated: false,
            boundary_matched_bytes: 0,
            boundary_possible: true,
            saw_boundary: false,
        }
    }
    /// Decodes one arbitrary read chunk without treating its end as a character boundary.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<TranscriptLine> {
        let remainder_len = usize::from(self.utf8_remainder_len);
        let mut input = Vec::with_capacity(remainder_len.saturating_add(bytes.len()));
        input.extend_from_slice(&self.utf8_remainder[..remainder_len]);
        input.extend_from_slice(bytes);
        self.utf8_remainder_len = 0;

        let mut lines = Vec::new();
        let mut accept = |decoder: &mut Self, ch: char| {
            if ch == '\n' {
                let is_boundary = !decoder.saw_boundary
                    && decoder.boundary_possible
                    && decoder.boundary_matched_bytes == decoder.boundary.len();
                if is_boundary {
                    decoder.saw_boundary = true;
                } else {
                    let attribution = if decoder.saw_boundary {
                        SpellAttribution::Spell
                    } else {
                        SpellAttribution::LoginShellDiagnostics
                    };
                    lines.push(TranscriptLine {
                        stream: decoder.stream,
                        attribution,
                        text: String::from_utf8_lossy(&decoder.partial[..decoder.partial_len])
                            .into_owned(),
                        incomplete: decoder.partial_truncated,
                    });
                }
                decoder.partial_len = 0;
                decoder.partial_truncated = false;
                decoder.boundary_matched_bytes = 0;
                decoder.boundary_possible = true;
                return;
            }

            if decoder.saw_boundary {
                // After the boundary this flag records whether an unterminated line has bytes.
                decoder.boundary_possible = false;
            } else if decoder.boundary_possible {
                let mut encoded = [0_u8; 4];
                let encoded = ch.encode_utf8(&mut encoded).as_bytes();
                let start = decoder.boundary_matched_bytes;
                let end = start.saturating_add(encoded.len());
                if decoder.boundary.as_bytes().get(start..end) == Some(encoded) {
                    decoder.boundary_matched_bytes = end;
                } else {
                    decoder.boundary_possible = false;
                }
            }

            if !crate::domain::is_title_text(ch) || decoder.partial_truncated {
                return;
            }
            let mut encoded = [0_u8; 4];
            let encoded = ch.encode_utf8(&mut encoded).as_bytes();
            if encoded.len() <= LINE_CAP_BYTES.saturating_sub(decoder.partial_len) {
                let end = decoder.partial_len + encoded.len();
                decoder.partial[decoder.partial_len..end].copy_from_slice(encoded);
                decoder.partial_len = end;
            } else {
                decoder.partial_truncated = true;
            }
        };

        let mut offset = 0;
        while offset < input.len() {
            match std::str::from_utf8(&input[offset..]) {
                Ok(valid) => {
                    for ch in valid.chars() {
                        accept(self, ch);
                    }
                    offset = input.len();
                }
                Err(error) => {
                    let valid_end = offset.saturating_add(error.valid_up_to());
                    if let Ok(valid) = std::str::from_utf8(&input[offset..valid_end]) {
                        for ch in valid.chars() {
                            accept(self, ch);
                        }
                    }
                    if let Some(invalid_len) = error.error_len() {
                        accept(self, '\u{fffd}');
                        offset = valid_end.saturating_add(invalid_len);
                    } else {
                        let remainder = &input[valid_end..];
                        self.utf8_remainder[..remainder.len()].copy_from_slice(remainder);
                        self.utf8_remainder_len = u8::try_from(remainder.len()).unwrap_or(u8::MAX);
                        offset = input.len();
                    }
                }
            }
        }
        lines
    }
    /// Borrows every output-derived byte retained between reads without draining it.
    ///
    /// The returned slices point directly into the decoder's fixed stores; they are not projected
    /// counts or copies. Process plumbing can therefore witness the physical bound without
    /// duplicating UTF-8, scrubbing, or line-cap policy.
    #[must_use]
    pub fn retained_state(&self) -> StreamDecoderRetention<'_> {
        StreamDecoderRetention {
            partial: &self.partial[..self.partial_len],
            utf8_remainder: &self.utf8_remainder[..usize::from(self.utf8_remainder_len)],
        }
    }
    /// Flushes malformed remainders and an unterminated final fragment at EOF.
    #[must_use]
    pub fn finish(mut self) -> Vec<TranscriptLine> {
        if self.utf8_remainder_len != 0 {
            self.utf8_remainder_len = 0;
            self.boundary_possible = false;
            let replacement = '\u{fffd}';
            let mut encoded = [0_u8; 4];
            let encoded = replacement.encode_utf8(&mut encoded).as_bytes();
            if !self.partial_truncated
                && encoded.len() <= LINE_CAP_BYTES.saturating_sub(self.partial_len)
            {
                let end = self.partial_len + encoded.len();
                self.partial[self.partial_len..end].copy_from_slice(encoded);
                self.partial_len = end;
            } else {
                self.partial_truncated = true;
            }
        }

        let has_fragment = self.partial_len != 0
            || self.partial_truncated
            || self.boundary_matched_bytes != 0
            || !self.boundary_possible;
        if !has_fragment {
            return Vec::new();
        }
        let attribution = if self.saw_boundary {
            SpellAttribution::Spell
        } else {
            SpellAttribution::LoginShellDiagnostics
        };
        vec![TranscriptLine {
            stream: self.stream,
            attribution,
            text: String::from_utf8_lossy(&self.partial[..self.partial_len]).into_owned(),
            incomplete: true,
        }]
    }
    /// Whether this stream consumed its boundary.
    #[must_use]
    pub fn boundary_seen(&self) -> bool {
        self.saw_boundary
    }
}

/// Finalizes startup classification from both stream decoders and an independent terminal fact.
///
/// Both per-stream boundaries are required at terminal completion (D17/D18): if either is absent
/// the run reads *the spell never started*, with the terminal cause retained inside the same
/// outcome — never two outcomes racing.
#[must_use]
pub fn complete_outcome(
    terminal: TerminalCause,
    output: OutputCompleteness,
    stdout_boundary_seen: bool,
    stderr_boundary_seen: bool,
) -> SpellOutcome {
    let startup = if stdout_boundary_seen && stderr_boundary_seen {
        StartupClassification::Started
    } else {
        StartupClassification::NeverStarted
    };
    SpellOutcome {
        terminal,
        startup,
        output,
    }
}

/// ASCII, identity-preserving doctor spelling of a raw Unix filename.
///
/// The alphabet D11 fixes: printable ASCII verbatim, every other byte as lowercase `\xNN`, and
/// backslash itself written `\x5c` — the one exception that makes the encoding injective (A37), so
/// a raw byte and the literal characters of its escape can never render identically.
#[must_use]
pub fn doctor_escape(name: &OsStr) -> String {
    let mut out = String::new();
    for byte in name.as_encoded_bytes() {
        match byte {
            b'\\' => out.push_str("\\x5c"),
            0x20..=0x7e => out.push(char::from(*byte)),
            _ => {
                let _ = write!(out, "\\x{byte:02x}");
            }
        }
    }
    out
}

#[cfg(test)]
mod header_tests {
    use super::*;

    fn reading(text: &str) -> HeaderReading {
        let bytes = text.as_bytes().to_vec();
        let whole = bytes.len() <= HEADER_READ_BYTES;
        let bytes = bytes[..bytes.len().min(HEADER_READ_BYTES)].to_vec();
        HeaderReading::Bytes { bytes, whole }
    }

    fn label(text: &str) -> Result<Option<String>, HeaderProblem> {
        read_header(&reading(text)).map(|header| match header {
            SpellHeader::NoInput | SpellHeader::File => None,
            SpellHeader::Input(label) => Some(label.as_str().to_owned()),
        })
    }

    #[test]
    fn the_input_keeps_the_exact_line_including_trailing_whitespace() {
        let line = "Ticket \t".to_owned();
        let input = SpellInput::new(line.clone()).unwrap_or_else(|problem| panic!("{problem:?}"));
        assert_eq!(input.as_str(), line);
    }

    #[test]
    fn a_header_is_the_prefix_at_column_zero() {
        assert_eq!(
            label("#!/bin/sh\n# agentlemancer: input \"Ticket\"\n"),
            Ok(Some("Ticket".to_owned()))
        );
        assert!(matches!(
            label("# agentlemancer: input Ticket\n"),
            Err(HeaderProblem::Malformed { line: 1, .. })
        ));
        assert_eq!(label("#!/bin/sh\necho hi\n"), Ok(None));
        assert_eq!(
            label("#!/bin/sh\n  # agentlemancer: input \"x\"\n"),
            Ok(None)
        );
        assert_eq!(label("#!/bin/sh\n#agentlemancer: input \"x\"\n"), Ok(None));
        assert_eq!(
            label("# agentlemancer: input \"Ticket\" \t\n"),
            Ok(Some("Ticket".to_owned()))
        );
        assert_eq!(
            label("# agentlemancer: input \"Ticket\"\r\n"),
            Ok(Some("Ticket".to_owned()))
        );
        for malformed in [
            "# agentlemancer: input Ticket\n",
            "# agentlemancer: inputs \"T\"\n",
            "# agentlemancer:  input \"T\"\n",
            "# agentlemancer: input \"T\" x\n",
            "# agentlemancer: input \"T\n",
            "# agentlemancer:\n",
        ] {
            assert!(
                matches!(
                    label(malformed),
                    Err(HeaderProblem::Malformed { line: 1, .. })
                ),
                "{malformed:?}"
            );
        }
    }

    #[test]
    fn the_label_is_one_to_sixty_four_characters() {
        assert_eq!(
            label("# agentlemancer: input \"\"\n"),
            Err(HeaderProblem::EmptyLabel { line: 1 })
        );
        let longest = "é".repeat(LABEL_MAX_CHARS);
        assert_eq!(
            label(&format!("# agentlemancer: input \"{longest}\"\n")),
            Ok(Some(longest))
        );
        assert_eq!(
            label(&format!("# agentlemancer: input \"{}\"\n", "x".repeat(65))),
            Err(HeaderProblem::LabelTooLong { line: 1, chars: 65 })
        );
    }

    #[test]
    fn two_headers_a_non_utf8_header_and_the_first_problem_in_line_order() {
        assert_eq!(
            label("#!/bin/sh\n# agentlemancer: input \"A\"\n# agentlemancer: input \"B\"\n"),
            Err(HeaderProblem::Repeated {
                first: 2,
                second: 3
            })
        );
        let bytes = b"# agentlemancer: input \"\xff\"\n".to_vec();
        assert_eq!(
            read_header(&HeaderReading::Bytes { bytes, whole: true }),
            Err(HeaderProblem::NotUtf8 { line: 1 })
        );
        assert!(matches!(
            label(
                "# agentlemancer: nope\n# agentlemancer: input \"B\"\n# agentlemancer: input \"\"\n"
            ),
            Err(HeaderProblem::Malformed { line: 1, .. })
        ));
    }

    #[test]
    fn only_the_first_sixteen_lines_are_examined() {
        let mut text = String::new();
        for _ in 0..15 {
            text.push_str("# filler\n");
        }
        let sixteenth = format!("{text}# agentlemancer: input \"Sixteen\"\n");
        assert_eq!(label(&sixteenth), Ok(Some("Sixteen".to_owned())));
        let seventeenth = format!("{text}# filler\n# agentlemancer: input \"Late\"\n");
        assert_eq!(label(&seventeenth), Ok(None));
    }

    #[test]
    fn a_header_cut_by_the_window_is_a_problem_never_no_header() {
        let long = format!(
            "#!/bin/sh\n# agentlemancer: input \"{}\"\n",
            "z".repeat(5000)
        );
        assert_eq!(label(&long), Err(HeaderProblem::Truncated { line: 2 }));
        let after_valid = format!(
            "#!/bin/sh\n# agentlemancer: input \"A\"\n# agentlemancer: input \"{}\"",
            "y".repeat(5000)
        );
        assert_eq!(
            label(&after_valid),
            Err(HeaderProblem::Truncated { line: 3 })
        );
        // A cut line that could never be a header is an ordinary line.
        let code = format!("#!/bin/sh\necho {}", "a".repeat(5000));
        assert_eq!(label(&code), Ok(None));
        let comment = format!("#!/bin/sh\n#{}", "=".repeat(5000));
        assert_eq!(label(&comment), Ok(None));
    }

    /// `#!/bin/sh\n`, a comment line whose `\n` is byte `10 + filler`, then `tail`.
    fn padded(filler: usize, tail: &str) -> String {
        format!("#!/bin/sh\n#{}\n{tail}", "=".repeat(filler - 1))
    }

    #[test]
    fn the_window_edge_is_exactly_byte_4096() {
        let header = "# agentlemancer: input \"Edge\"\n";
        // The header's own newline is byte 4095 (the window's last): complete.
        let ok = padded(4085 - header.len(), header);
        assert_eq!(ok.len(), HEADER_READ_BYTES);
        assert_eq!(
            label(&format!("{ok}echo more\n")),
            Ok(Some("Edge".to_owned()))
        );
        // One byte later its newline is byte 4096: cut.
        let cut = padded(4086 - header.len(), header);
        assert_eq!(
            label(&format!("{cut}echo more\n")),
            Err(HeaderProblem::Truncated { line: 3 })
        );
        // A whole file of exactly 4096 bytes whose last line is the header, with no newline.
        let bare = "# agentlemancer: input \"Edge\"";
        let exact = padded(4085 - bare.len(), bare);
        assert_eq!(exact.len(), HEADER_READ_BYTES);
        assert_eq!(label(&exact), Ok(Some("Edge".to_owned())));
        // A header beginning at byte 4096 is never read.
        let outside = padded(4085, header);
        assert_eq!(label(&outside), Ok(None));
        // A prefix of the header's start at the window's end is a header cut.
        let prefix = padded(4077, "# agentlemancer: input \"Late\"\n");
        assert_eq!(label(&prefix), Err(HeaderProblem::Truncated { line: 3 }));
    }

    #[test]
    fn not_read_and_unreadable_heads() {
        assert_eq!(
            read_header(&HeaderReading::NotRead),
            Ok(SpellHeader::NoInput)
        );
        let found = DiagnosticDetail::from_untrusted("denied");
        assert_eq!(
            read_header(&HeaderReading::Unreadable(found.clone())),
            Err(HeaderProblem::Unreadable { found })
        );
    }

    #[test]
    fn a_problem_is_worded_with_its_foreign_text_inert() {
        let words = label("# agentlemancer: input \u{1b}[31m\u{202e}\n")
            .err()
            .map(|problem| problem.words());
        let Some(words) = words else {
            panic!("a malformed header is a problem");
        };
        assert!(words.contains("<U+001B>[31m<U+202E>"), "{words}");
        assert!(!words.contains('\u{1b}') && !words.contains('\u{202e}'));
    }

    #[test]
    fn a_typed_line_is_one_to_a_thousand_and_twenty_four_characters_without_nul() {
        assert_eq!(SpellInput::new(String::new()), Err(InputProblem::Empty));
        assert_eq!(SpellInput::new("a\0b".to_owned()), Err(InputProblem::Nul));
        assert_eq!(
            SpellInput::new("é".repeat(INPUT_MAX_CHARS + 1)),
            Err(InputProblem::TooLong)
        );
        let exact = "é".repeat(INPUT_MAX_CHARS);
        assert_eq!(
            SpellInput::new(exact.clone())
                .as_ref()
                .map(SpellInput::as_str),
            Ok(exact.as_str())
        );
    }

    #[test]
    fn the_environment_sets_input_only_from_the_field_and_always_removes_it() {
        let context = SpellContext::default();
        let bare = environment(&context, None);
        assert_eq!(bare.remove.len(), 8);
        assert!(bare.remove.contains(&"AGENTLEMANCER_INPUT"));
        assert!(!bare.set.contains_key("AGENTLEMANCER_INPUT"));
        let Ok(input) = SpellInput::new("T-1".to_owned()) else {
            panic!("a line is valid");
        };
        let with = environment(&context, Some(&input));
        assert!(with.remove.contains(&"AGENTLEMANCER_INPUT"));
        assert_eq!(
            with.set.get("AGENTLEMANCER_INPUT").map(OsString::as_os_str),
            Some(OsStr::new("T-1"))
        );
    }

    #[test]
    fn classify_and_revalidate_gate_on_the_header() {
        let folder = Path::new("/spells");
        let bad = reading("# agentlemancer: input Ticket\n");
        let entry = classify_entry(
            folder,
            OsString::from("t"),
            SpellEntryKind::Executable,
            &bad,
            Words::Necromancer,
        );
        assert!(!entry.castable);
        assert!(matches!(
            entry.refusal,
            Some(SpellRefusal::BadHeader { .. })
        ));
        let ok = reading("# agentlemancer: input \"Ticket\"\n");
        let entry = classify_entry(
            folder,
            OsString::from("t"),
            SpellEntryKind::Executable,
            &ok,
            Words::Necromancer,
        );
        assert!(entry.castable);
        assert!(matches!(entry.header, SpellHeader::Input(_)));
        assert!(
            entry
                .revalidate(SpellEntryKind::Executable, true, &ok)
                .is_ok()
        );
        for changed in [
            reading("echo\n"),
            reading("# agentlemancer: input \"Other\"\n"),
            bad,
            HeaderReading::Unreadable(DiagnosticDetail::from_untrusted("gone")),
        ] {
            assert!(
                matches!(
                    entry.revalidate(SpellEntryKind::Executable, true, &changed),
                    Err(SpellRefusal::ChangedBeforeSpawn { .. })
                ),
                "{changed:?}"
            );
        }
        // A header-less row is refused when it gains one.
        let plain = classify_entry(
            folder,
            OsString::from("p"),
            SpellEntryKind::Executable,
            &reading("echo\n"),
            Words::Plain,
        );
        assert_eq!(plain.header, SpellHeader::NoInput);
        assert!(
            plain
                .revalidate(SpellEntryKind::Executable, true, &ok)
                .is_err()
        );
    }
}

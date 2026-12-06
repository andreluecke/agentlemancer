//! The Spell catalog (ADR-0058): one observation of the spells folder with every Spell
//! file's key claim, glyph and findings; the Spellbook, the key map and every initiation read it.
//! Pure: the scan that fills it is the shell's.

use std::collections::BTreeMap;

use super::check::{Finding, Problem};
use super::definition::StepKind;
use super::document::SourceLine;
use super::{SpellEntry, SpellId, SpellName, SpellRefusal, SpellbookSnapshot};
use crate::lexicon::{Term, Words};
use crate::tick_schedule::ElapsedMillis;

/// A Spell key: the digit 1–9 a Spell file claims with `key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpellKey(u8);

impl SpellKey {
    /// The key for an authored integer, `Some` only for 1–9.
    #[must_use]
    pub fn new(value: i64) -> Option<Self> {
        u8::try_from(value)
            .ok()
            .filter(|digit| (1..=9).contains(digit))
            .map(Self)
    }

    /// The key a typed character names, `Some` only for `'1'`–`'9'`.
    #[must_use]
    pub fn from_char(ch: char) -> Option<Self> {
        ch.to_digit(10)
            .filter(|_| ch.is_ascii_digit())
            .and_then(|digit| Self::new(i64::from(digit)))
    }

    /// The digit as a number.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }

    /// The digit as a character.
    #[must_use]
    pub const fn digit(self) -> char {
        (b'0' + self.0) as char
    }
}

/// How many terminal cells a judged glyph occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlyphCells {
    /// One cell: the slot writes a space after it.
    One,
    /// Two cells.
    Two,
}

/// An authored glyph that passed the judge: its normalized text and its width.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellGlyph {
    text: String,
    cells: GlyphCells,
}

impl SpellGlyph {
    /// Built only by `agentlemancer_ui::judge_glyph` (and that crate's tests).
    #[must_use]
    pub fn judged(text: String, cells: GlyphCells) -> Self {
        Self { text, cells }
    }

    /// The normalized glyph (U+FE0E and U+FE0F removed).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Its width.
    #[must_use]
    pub const fn cells(&self) -> GlyphCells {
        self.cells
    }
}

/// Why a `glyph` is refused (F68).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlyphRefusal {
    /// The empty string.
    Empty,
    /// Nothing but variation selectors, or a character that draws nothing.
    ZeroWidth,
    /// A control character.
    Control,
    /// Whitespace.
    Whitespace,
    /// A zero width joiner sequence.
    Zwj,
    /// A flag (regional indicators or tags).
    Flag,
    /// A skin-tone modifier.
    SkinTone,
    /// This many user-perceived characters, not one.
    Several(usize),
    /// This many cells, more than the slot's two.
    Wide(usize),
}

/// The glyph drawn when a Spell file has none or its own is refused: U+2727.
pub const FALLBACK_GLYPH: char = '\u{2727}';

/// Why the fallback is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackWhy {
    /// The file sets no `glyph`.
    NoneSet,
    /// Its own was refused.
    Refused(GlyphRefusal),
    /// The file did not read (or `glyph` is not a string).
    Unread,
}

/// What a Spell file's Glyph slot holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlyphSlot {
    /// The file's own glyph.
    Own(SpellGlyph),
    /// ✧, and why.
    Fallback(FallbackWhy),
}

/// A Spell file's key and glyph as the slot draws them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellMark {
    /// Its Spell key, when it claims a valid one.
    pub key: Option<SpellKey>,
    /// Its glyph.
    pub glyph: GlyphSlot,
}

/// One file's Key claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyClaim {
    /// The file has no `key`.
    NoKey,
    /// A valid `key` at `line`.
    Claims {
        /// The digit.
        key: SpellKey,
        /// The `key` line.
        line: SourceLine,
    },
    /// `key` is present but not 1–9 (F66) or not an integer (`value` is `None`).
    Invalid {
        /// The integer, when it was one.
        value: Option<i64>,
    },
    /// The file did not read: not UTF-8, unreadable, too large, TOML that does not parse.
    Unread,
}

/// One Spell file of the folder as the scan read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogFile {
    /// The entry's raw identity.
    pub id: SpellId,
    /// The file name, doctor-escaped.
    pub file: String,
    /// The authored name when the file read.
    pub name: Option<SpellName>,
    /// Its Key claim.
    pub claim: KeyClaim,
    /// Its glyph.
    pub glyph: GlyphSlot,
    /// How many Inputs it declares.
    pub inputs: usize,
    /// The pure gates' findings (the fixed gate, F68, and F67 once assembled), in line order.
    pub findings: Vec<Finding>,
}

impl CatalogFile {
    /// Whether any finding keeps the file from being cast.
    #[must_use]
    pub fn fatal(&self) -> bool {
        self.findings.iter().any(|finding| finding.problem.fatal())
    }

    /// The finding that says its key is claimed twice, when it is.
    #[must_use]
    pub fn claimed_twice(&self) -> Option<(SpellKey, &[String])> {
        self.findings
            .iter()
            .find_map(|finding| match &finding.problem {
                Problem::KeyClaimedTwice { key, others } => Some((*key, others.as_slice())),
                Problem::Unreadable { .. }
                | Problem::TooLarge
                | Problem::NotUtf8
                | Problem::NotToml { .. }
                | Problem::VersionMissing
                | Problem::VersionUnsupported(..)
                | Problem::UnknownField { .. }
                | Problem::UnknownKind(..)
                | Problem::Needs { .. }
                | Problem::WrongType { .. }
                | Problem::NoSteps
                | Problem::TooMany { .. }
                | Problem::TooLong { .. }
                | Problem::BadId(..)
                | Problem::DuplicateId { .. }
                | Problem::EnvCollision { .. }
                | Problem::LoneBrace { .. }
                | Problem::NoSuchInput(..)
                | Problem::NoSuchStep(..)
                | Problem::StepOrder { .. }
                | Problem::NoResult { .. }
                | Problem::PaneAsText { .. }
                | Problem::NotRepository { .. }
                | Problem::CommandNul
                | Problem::BadChoice { .. }
                | Problem::DuplicateChoice(..)
                | Problem::BadAt(..)
                | Problem::BadDirection(..)
                | Problem::BadPercent(..)
                | Problem::NeedsSplit(..)
                | Problem::TitleWithoutTab
                | Problem::BadAnchor { .. }
                | Problem::BadThen(..)
                | Problem::FocusFalse
                | Problem::PromptRefused { .. }
                | Problem::Value { .. }
                | Problem::AbsentResult { .. }
                | Problem::BadBranch { .. }
                | Problem::EmptySlug { .. }
                | Problem::Empty { .. }
                | Problem::Nul { .. }
                | Problem::Control { .. }
                | Problem::KeyOutOfRange(..)
                | Problem::GlyphRefused { .. } => None,
            })
    }

    /// The mark the slot draws.
    #[must_use]
    pub fn mark(&self) -> SpellMark {
        SpellMark {
            key: match self.claim {
                KeyClaim::Claims { key, .. } => Some(key),
                KeyClaim::NoKey | KeyClaim::Invalid { .. } | KeyClaim::Unread => None,
            },
            glyph: self.glyph.clone(),
        }
    }
}

/// The content revision of one Spell file as a scan read it (ADR-0058, D-17): FNV-1a 64 over the
/// bytes scanned, one byte for whether the file was regular and non-executable, and — when the read
/// failed — the Debug text of the problem. An edit of anything a cast would notice changes it; a touched
/// modification time or a newer scan generation does not. The slot of the Spell bar keeps this hash,
/// never the bytes. (Algorithm of `agentlemancer-agents`' `ledger_jsonl::fnv1a`, written once more
/// here: core cannot depend on that crate.)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpellRevision(u64);

impl SpellRevision {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    /// The revision of a file whose scan held `bytes`, `regular_non_executable`, and — when it did not
    /// read — the Debug text of its `problem`.
    #[must_use]
    pub fn of(bytes: &[u8], regular_non_executable: bool, problem: Option<&str>) -> Self {
        let mut hash = Self::OFFSET;
        let mut feed = |byte: u8| {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(Self::PRIME);
        };
        bytes.iter().copied().for_each(&mut feed);
        feed(u8::from(regular_non_executable));
        if let Some(problem) = problem {
            problem.bytes().for_each(&mut feed);
        }
        Self(hash)
    }
}

/// What a scan's one read of a Spell file says beyond its [`CatalogFile`] record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileDetail {
    /// The file's Step kinds in order; empty when it did not read.
    pub steps: Vec<StepKind>,
    /// The file's content revision.
    pub revision: SpellRevision,
}

/// A scan's ordinal; a newer one replaces an older one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct CatalogGeneration(u64);

impl CatalogGeneration {
    /// The generation before any scan.
    pub const ZERO: Self = Self(0);

    /// The generation of the `counter`th scan (one-based; 0 is [`Self::ZERO`]).
    #[must_use]
    pub const fn from_counter(counter: u64) -> Self {
        Self(counter)
    }

    /// The generation after this one.
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0 + 1)
    }

    /// The counter.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// What the catalog says of one digit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyBinding {
    /// No file claims it.
    Unbound,
    /// Exactly one does.
    One(SpellId),
    /// Two or more do (raw path order).
    Claimed(Vec<SpellId>),
}

/// How the scan found the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderObservation {
    /// Listed.
    Listed,
    /// Not there: the successful observation of no files.
    Absent,
    /// It could not be listed: an observation that says nothing about any file.
    Unreadable(SpellRefusal),
}

/// What a digit's press resolves to against a fresh catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyResolution {
    /// One file claims it.
    Cast(SpellId),
    /// Two or more claim it.
    Claimed(Vec<SpellId>),
    /// Nothing claims it now, but this file was bound to it and is broken.
    Broken(SpellId),
    /// Nothing claims it; `unread` files did not read.
    Unbound {
        /// Spell files whose claim is `Unread`.
        unread: usize,
    },
    /// The folder could not be listed.
    FolderUnreadable(SpellRefusal),
}

/// The observed list of Spells with their keys, glyphs, names and findings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellCatalog {
    /// Which scan made it.
    pub generation: CatalogGeneration,
    /// The listing (executables, refusals and Spell files alike).
    pub snapshot: SpellbookSnapshot,
    /// Every Spell file the scan read.
    pub files: BTreeMap<SpellId, CatalogFile>,
    /// What the scan's one read of each file says beyond its record: its Step kinds and content
    /// revision. A file with no entry reads as no Steps and the default revision.
    pub details: BTreeMap<SpellId, FileDetail>,
}

impl SpellCatalog {
    /// Assembles a catalog from a listing and its read Spell files: adds F67 to every claimant of a
    /// digit claimed twice and sorts each file's findings.
    #[must_use]
    pub fn assemble(
        generation: CatalogGeneration,
        snapshot: SpellbookSnapshot,
        files: Vec<CatalogFile>,
    ) -> Self {
        let mut files: BTreeMap<SpellId, CatalogFile> = files
            .into_iter()
            .map(|file| (file.id.clone(), file))
            .collect();
        let mut claimants: BTreeMap<SpellKey, Vec<SpellId>> = BTreeMap::new();
        for file in files.values() {
            if let KeyClaim::Claims { key, .. } = file.claim {
                claimants.entry(key).or_default().push(file.id.clone());
            }
        }
        for (key, ids) in claimants.iter().filter(|(_, ids)| ids.len() > 1) {
            for id in ids {
                let others: Vec<String> = ids
                    .iter()
                    .filter(|other| *other != id)
                    .filter_map(|other| files.get(other).map(|file| file.file.clone()))
                    .collect();
                if let Some(file) = files.get_mut(id)
                    && let KeyClaim::Claims { line, .. } = file.claim
                {
                    file.findings.push(Finding::at(
                        line,
                        Problem::KeyClaimedTwice { key: *key, others },
                    ));
                }
            }
        }
        for file in files.values_mut() {
            super::check::sort_findings(&mut file.findings);
        }
        Self {
            generation,
            snapshot,
            files,
            details: BTreeMap::new(),
        }
    }

    /// This catalog with the scan's per-file details (Step kinds and content revision).
    #[must_use]
    pub fn with_details(mut self, details: BTreeMap<SpellId, FileDetail>) -> Self {
        self.details = details;
        self
    }

    /// The Step kinds of `id`'s file in order; empty when the file did not read or has no detail.
    #[must_use]
    pub fn steps_of(&self, id: &SpellId) -> &[StepKind] {
        self.details.get(id).map_or(&[], |detail| &detail.steps)
    }

    /// The content revision of `id`'s file; the default when it has no detail.
    #[must_use]
    pub fn revision_of(&self, id: &SpellId) -> SpellRevision {
        self.details
            .get(id)
            .map_or_else(SpellRevision::default, |detail| detail.revision)
    }

    /// The listing's verdict on the folder.
    #[must_use]
    pub fn folder(&self) -> FolderObservation {
        match &self.snapshot {
            SpellbookSnapshot::Present { .. } => FolderObservation::Listed,
            SpellbookSnapshot::Absent { .. } => FolderObservation::Absent,
            SpellbookSnapshot::Refused(refusal) => FolderObservation::Unreadable(refusal.clone()),
        }
    }

    /// What the catalog says of `key`.
    #[must_use]
    pub fn binding(&self, key: SpellKey) -> KeyBinding {
        let mut ids: Vec<SpellId> = self
            .files
            .values()
            .filter(|file| matches!(file.claim, KeyClaim::Claims { key: claimed, .. } if claimed == key))
            .map(|file| file.id.clone())
            .collect();
        match ids.len() {
            0 => KeyBinding::Unbound,
            1 => ids.pop().map_or(KeyBinding::Unbound, KeyBinding::One),
            _ => KeyBinding::Claimed(ids),
        }
    }

    /// Every digit with at least one claim, in digit order.
    #[must_use]
    pub fn bound_keys(&self) -> Vec<(SpellKey, KeyBinding)> {
        (1..=9_i64)
            .filter_map(SpellKey::new)
            .filter_map(|key| match self.binding(key) {
                KeyBinding::Unbound => None,
                bound @ (KeyBinding::One(_) | KeyBinding::Claimed(_)) => Some((key, bound)),
            })
            .collect()
    }

    /// The file names of every other entry that claims `key`, in raw path order — what a draft
    /// outside the folder (or an entry judged alone) is compared against. `except` is the one entry
    /// that is the file itself.
    #[must_use]
    pub fn other_claimants(&self, key: SpellKey, except: Option<&SpellId>) -> Vec<String> {
        self.files
            .values()
            .filter(|file| Some(&file.id) != except)
            .filter(|file| matches!(file.claim, KeyClaim::Claims { key: claimed, .. } if claimed == key))
            .map(|file| file.file.clone())
            .collect()
    }

    /// The entries in the Spellbook's order (G16, ADR-0058): Spell files that claim a key in
    /// digit order (ties in raw path order), then every other entry in raw path order.
    #[must_use]
    pub fn ordered(&self) -> Vec<SpellId> {
        let SpellbookSnapshot::Present { entries, .. } = &self.snapshot else {
            return Vec::new();
        };
        let mut keyed: Vec<(SpellKey, &SpellId)> = Vec::new();
        let mut rest: Vec<&SpellId> = Vec::new();
        for entry in entries {
            match self.files.get(&entry.id).map(|file| file.claim) {
                Some(KeyClaim::Claims { key, .. }) => keyed.push((key, &entry.id)),
                Some(KeyClaim::NoKey | KeyClaim::Invalid { .. } | KeyClaim::Unread) | None => {
                    rest.push(&entry.id);
                }
            }
        }
        keyed.sort();
        keyed
            .into_iter()
            .map(|(_, id)| id.clone())
            .chain(rest.into_iter().cloned())
            .collect()
    }

    /// The entry the listing holds for `id`.
    #[must_use]
    pub fn entry(&self, id: &SpellId) -> Option<&SpellEntry> {
        match &self.snapshot {
            SpellbookSnapshot::Present { entries, .. } => {
                entries.iter().find(|entry| &entry.id == id)
            }
            SpellbookSnapshot::Absent { .. } | SpellbookSnapshot::Refused(_) => None,
        }
    }

    /// The mark of a Spell file, `None` for anything else.
    #[must_use]
    pub fn mark(&self, id: &SpellId) -> Option<SpellMark> {
        self.files.get(id).map(CatalogFile::mark)
    }
}

/// What the operator last saw bound — kept only to say which file a press meant (G21), never to cast.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BindingMemory(BTreeMap<SpellKey, SpellId>);

impl BindingMemory {
    /// Folds an installed catalog in: an unreadable folder changes nothing, an absent one forgets
    /// everything, a listed one is ruled per digit (ADR-0058).
    pub fn observe(&mut self, installed: &SpellCatalog) {
        match installed.folder() {
            FolderObservation::Unreadable(_) => {}
            FolderObservation::Absent => self.0.clear(),
            FolderObservation::Listed => {
                for key in (1..=9_i64).filter_map(SpellKey::new) {
                    match installed.binding(key) {
                        KeyBinding::One(id) => {
                            self.0.insert(key, id);
                        }
                        KeyBinding::Claimed(_) => {
                            self.0.remove(&key);
                        }
                        KeyBinding::Unbound => {
                            let keep = self.0.get(&key).is_some_and(|id| {
                                installed.files.get(id).is_some_and(|file| {
                                    matches!(
                                        file.claim,
                                        KeyClaim::Unread | KeyClaim::Invalid { .. }
                                    )
                                })
                            });
                            if !keep {
                                self.0.remove(&key);
                            }
                        }
                    }
                }
            }
        }
    }

    /// The file `key` was last seen bound to.
    #[must_use]
    pub fn meant(&self, key: SpellKey) -> Option<&SpellId> {
        self.0.get(&key)
    }
}

/// What a press of `key` means against a fresh scan and the operator's memory (ADR-0058).
#[must_use]
pub fn resolve_key(fresh: &SpellCatalog, memory: &BindingMemory, key: SpellKey) -> KeyResolution {
    if let FolderObservation::Unreadable(refusal) = fresh.folder() {
        return KeyResolution::FolderUnreadable(refusal);
    }
    match fresh.binding(key) {
        KeyBinding::One(id) => KeyResolution::Cast(id),
        KeyBinding::Claimed(ids) => KeyResolution::Claimed(ids),
        KeyBinding::Unbound => {
            if let Some(id) = memory.meant(key)
                && fresh.files.get(id).is_some_and(|file| {
                    matches!(file.claim, KeyClaim::Unread | KeyClaim::Invalid { .. })
                })
            {
                return KeyResolution::Broken(id.clone());
            }
            let unread = fresh
                .files
                .values()
                .filter(|file| file.claim == KeyClaim::Unread)
                .count();
            KeyResolution::Unbound { unread }
        }
    }
}

/// A refusal that is about a digit or the input path rather than about one Spell (N6, R12, N7).
///
/// Kept beside [`SpellRefusal`] rather than inside it: none of these names a Spell entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyRefusal {
    /// A digit no Spell file claims (N6).
    Unbound {
        /// The digit.
        key: SpellKey,
        /// Spell files that did not read, so might have claimed it.
        unread: usize,
    },
    /// A digit two or more Spell files claim (R12): neither is cast.
    Claimed {
        /// The digit.
        key: SpellKey,
        /// The claimants' file names (inert), in raw path order.
        files: Vec<String>,
    },
    /// An executable's `enter` while its repository is still being read (N7).
    RepositoryPending,
}

impl KeyRefusal {
    /// The full, remedy-bearing sentence in the configured vocabulary.
    #[must_use]
    pub fn full_in(&self, words: Words) -> String {
        self.words(true, words)
    }

    /// The narrow-footer sentence in the configured vocabulary.
    #[must_use]
    pub fn compact_in(&self, words: Words) -> String {
        self.words(false, words)
    }

    fn words(&self, full: bool, words: Words) -> String {
        let spell = Term::Spell.display(words);
        let neither = match words {
            Words::Necromancer => "cast",
            Words::Plain => "sent",
        };
        match self {
            Self::Unbound { key, unread } => {
                let digit = key.digit();
                if !full {
                    return format!("no {spell} has key {digit}");
                }
                let tail = match unread {
                    0 => String::new(),
                    1 => {
                        format!("; 1 {spell} file could not be read — gentle spell check says why")
                    }
                    many => format!(
                        "; {many} {spell} files could not be read — gentle spell check says why"
                    ),
                };
                format!(
                    "no {spell} has key {digit} — S lists the {spell}s; key = {digit} in a {spell} file binds it{tail}"
                )
            }
            Self::Claimed { key, files } => {
                let digit = key.digit();
                if full {
                    format!(
                        "key {digit} is claimed by {} — neither is {neither}; keep key = {digit} in one {spell} file",
                        files.join(", ")
                    )
                } else {
                    format!("key {digit} is claimed twice — neither is {neither}")
                }
            }
            Self::RepositoryPending => {
                "still reading the repository of the selection — press enter again".to_owned()
            }
        }
    }
}

/// The catalog's refresh cadence while the Spellbook or `?` is open.
pub const CATALOG_REFRESH_MILLIS: u64 = 2_000;

/// Which surface wants the catalog observed (ADR-0058's slice-4 amendment): nothing,
/// the Spell bar alone (a view of the keyed slots), or a surface that shows every file — the Spellbook
/// or `?`. The order is the order of what they need: a rise to [`Self::Full`] is an opening.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CatalogDemand {
    /// No surface draws the catalog: nothing is scanned.
    None,
    /// Only the Spell bar can be drawn.
    Bar,
    /// The Spellbook or the key map is open.
    Full,
}

/// Whether a refresh scan is due: only while a surface draws the catalog, and then once at the
/// first request and every [`CATALOG_REFRESH_MILLIS`] after the last.
#[must_use]
pub fn refresh_due(last: Option<ElapsedMillis>, now: ElapsedMillis, demand: CatalogDemand) -> bool {
    if demand == CatalogDemand::None {
        return false;
    }
    match last {
        None => true,
        Some(last) => now.as_u64().saturating_sub(last.as_u64()) >= CATALOG_REFRESH_MILLIS,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::spell::{SpellFolder, SpellHeader};

    fn id(name: &str) -> SpellId {
        SpellId::new(PathBuf::from("/spells").join(name))
    }

    fn file(name: &str, claim: KeyClaim) -> CatalogFile {
        CatalogFile {
            id: id(name),
            file: name.to_owned(),
            name: None,
            claim,
            glyph: GlyphSlot::Fallback(FallbackWhy::NoneSet),
            inputs: 0,
            findings: Vec::new(),
        }
    }

    fn claims(digit: i64, line: usize) -> KeyClaim {
        KeyClaim::Claims {
            key: SpellKey::new(digit).unwrap_or_else(|| panic!("a key")),
            line: SourceLine::new(line),
        }
    }

    fn entry(name: &str) -> SpellEntry {
        SpellEntry {
            id: id(name),
            name: SpellName::from_authored(name),
            castable: true,
            refusal: None,
            header: SpellHeader::File,
        }
    }

    fn catalog(files: Vec<CatalogFile>) -> SpellCatalog {
        let entries = files.iter().map(|file| entry(&file.file)).collect();
        SpellCatalog::assemble(
            CatalogGeneration::ZERO.next(),
            SpellbookSnapshot::Present {
                folder: SpellFolder::from_untrusted(std::path::Path::new("/spells")),
                entries,
            },
            files,
        )
    }

    fn key(digit: i64) -> SpellKey {
        SpellKey::new(digit).unwrap_or_else(|| panic!("a key"))
    }

    #[test]
    fn a_key_is_one_to_nine_and_a_digit_character() {
        assert!(SpellKey::new(0).is_none() && SpellKey::new(10).is_none());
        assert!(SpellKey::new(-1).is_none());
        assert_eq!(SpellKey::new(9).map(SpellKey::get), Some(9));
        assert_eq!(SpellKey::from_char('7').map(SpellKey::digit), Some('7'));
        assert!(SpellKey::from_char('0').is_none() && SpellKey::from_char('x').is_none());
        assert!(SpellKey::from_char('٣').is_none(), "only ASCII digits");
    }

    #[test]
    fn a_key_claimed_twice_refuses_both_files_and_names_the_others() {
        let catalog = catalog(vec![
            file("a.toml", claims(3, 3)),
            file("b.toml", claims(3, 4)),
            file("c.toml", claims(4, 3)),
        ]);
        assert_eq!(
            catalog.binding(key(3)),
            KeyBinding::Claimed(vec![id("a.toml"), id("b.toml")])
        );
        assert_eq!(catalog.binding(key(4)), KeyBinding::One(id("c.toml")));
        let a = &catalog.files[&id("a.toml")];
        assert!(a.fatal());
        assert_eq!(
            a.claimed_twice().map(|(k, o)| (k.get(), o.to_vec())),
            Some((3, vec!["b.toml".to_owned()]))
        );
        assert_eq!(
            a.findings[0].line.map(SourceLine::get),
            Some(3),
            "at its own key line"
        );
        assert!(!catalog.files[&id("c.toml")].fatal());
    }

    #[test]
    fn the_order_is_keyed_files_by_digit_then_everything_else_by_name() {
        let catalog = catalog(vec![
            file("a.toml", KeyClaim::NoKey),
            file("b.toml", claims(2, 3)),
            file("c.toml", claims(1, 3)),
            file("d.toml", KeyClaim::Unread),
        ]);
        assert_eq!(
            catalog.ordered(),
            vec![id("c.toml"), id("b.toml"), id("a.toml"), id("d.toml")]
        );
    }

    #[test]
    fn an_unreadable_folder_is_never_unbound_and_memory_ignores_it() {
        let mut memory = BindingMemory::default();
        memory.observe(&catalog(vec![file("a.toml", claims(1, 3))]));
        assert_eq!(memory.meant(key(1)), Some(&id("a.toml")));
        let refusal = SpellRefusal::SpellbookUnreadable {
            folder: SpellFolder::from_untrusted(std::path::Path::new("/spells")),
            detail: crate::spell::DiagnosticDetail::from_untrusted("denied"),
        };
        let unreadable = SpellCatalog::assemble(
            CatalogGeneration::ZERO.next().next(),
            SpellbookSnapshot::Refused(refusal.clone()),
            Vec::new(),
        );
        memory.observe(&unreadable);
        assert_eq!(memory.meant(key(1)), Some(&id("a.toml")), "kept");
        assert_eq!(
            resolve_key(&unreadable, &memory, key(1)),
            KeyResolution::FolderUnreadable(refusal)
        );
        let absent = SpellCatalog::assemble(
            CatalogGeneration::ZERO.next().next().next(),
            SpellbookSnapshot::Absent {
                folder: SpellFolder::from_untrusted(std::path::Path::new("/spells")),
            },
            Vec::new(),
        );
        memory.observe(&absent);
        assert_eq!(memory.meant(key(1)), None, "an observed absence forgets");
        assert_eq!(
            resolve_key(&absent, &memory, key(1)),
            KeyResolution::Unbound { unread: 0 }
        );
    }

    #[test]
    fn a_broken_file_is_attributed_through_memory_until_it_reads_or_goes() {
        let mut memory = BindingMemory::default();
        memory.observe(&catalog(vec![file("a.toml", claims(2, 3))]));
        let broken = catalog(vec![file("a.toml", KeyClaim::Unread)]);
        memory.observe(&broken);
        for _ in 0..3 {
            assert_eq!(
                resolve_key(&broken, &memory, key(2)),
                KeyResolution::Broken(id("a.toml")),
                "a press does not consume the memory"
            );
        }
        assert_eq!(
            resolve_key(&broken, &memory, key(5)),
            KeyResolution::Unbound { unread: 1 }
        );
        memory.observe(&catalog(vec![file("a.toml", KeyClaim::NoKey)]));
        assert_eq!(memory.meant(key(2)), None, "it reads again, claiming none");
        let mut memory = BindingMemory::default();
        memory.observe(&catalog(vec![file("a.toml", claims(2, 3))]));
        memory.observe(&catalog(vec![file("a.toml", KeyClaim::Unread)]));
        memory.observe(&catalog(vec![]));
        assert_eq!(memory.meant(key(2)), None, "the file is gone");
    }

    #[test]
    fn an_invalid_key_is_attributed_through_memory_like_an_unread_file() {
        for claim in [
            KeyClaim::Invalid { value: Some(12) },
            KeyClaim::Invalid { value: None },
        ] {
            let mut memory = BindingMemory::default();
            memory.observe(&catalog(vec![file("a.toml", claims(2, 3))]));
            let broken = catalog(vec![file("a.toml", claim)]);
            memory.observe(&broken);
            assert_eq!(memory.meant(key(2)), Some(&id("a.toml")), "{claim:?}");
            assert_eq!(
                resolve_key(&broken, &memory, key(2)),
                KeyResolution::Broken(id("a.toml")),
                "{claim:?}"
            );
        }
    }

    #[test]
    fn a_claim_made_twice_forgets_the_digit_until_one_claimant_is_left() {
        let mut memory = BindingMemory::default();
        memory.observe(&catalog(vec![file("a.toml", claims(3, 3))]));
        memory.observe(&catalog(vec![
            file("a.toml", claims(3, 3)),
            file("b.toml", claims(3, 3)),
        ]));
        assert_eq!(memory.meant(key(3)), None);
        memory.observe(&catalog(vec![file("b.toml", claims(3, 3))]));
        assert_eq!(memory.meant(key(3)), Some(&id("b.toml")));
    }

    #[test]
    fn the_refresh_is_due_only_while_a_surface_wants_the_catalog_and_every_two_seconds() {
        let at = ElapsedMillis::new;
        for wanted in [CatalogDemand::Bar, CatalogDemand::Full] {
            assert!(refresh_due(None, at(0), wanted));
            assert!(!refresh_due(Some(at(1_000)), at(2_999), wanted));
            assert!(refresh_due(Some(at(1_000)), at(3_000), wanted));
        }
        assert!(!refresh_due(None, at(0), CatalogDemand::None));
        assert!(!refresh_due(
            Some(at(1_000)),
            at(9_000),
            CatalogDemand::None
        ));
        assert!(
            CatalogDemand::None < CatalogDemand::Bar && CatalogDemand::Bar < CatalogDemand::Full
        );
    }

    #[test]
    fn every_input_of_a_revision_changes_it_and_equal_inputs_agree() {
        let base = SpellRevision::of(b"name = \"a\"", true, None);
        assert_eq!(base, SpellRevision::of(b"name = \"a\"", true, None));
        assert_ne!(base, SpellRevision::of(b"name = \"b\"", true, None));
        assert_ne!(base, SpellRevision::of(b"name = \"a\"", false, None));
        assert_ne!(
            base,
            SpellRevision::of(b"name = \"a\"", true, Some("NoSteps"))
        );
        assert_ne!(
            SpellRevision::of(b"x", true, Some("A")),
            SpellRevision::of(b"x", true, Some("B"))
        );
        assert_ne!(SpellRevision::of(b"", true, None), SpellRevision::default());
    }

    #[test]
    fn other_claimants_exclude_only_the_named_entry() {
        let catalog = catalog(vec![
            file("a.toml", claims(3, 3)),
            file("b.toml", claims(3, 3)),
        ]);
        assert_eq!(
            catalog.other_claimants(key(3), Some(&id("a.toml"))),
            vec!["b.toml".to_owned()]
        );
        assert_eq!(
            catalog.other_claimants(key(3), None),
            vec!["a.toml".to_owned(), "b.toml".to_owned()]
        );
    }
}

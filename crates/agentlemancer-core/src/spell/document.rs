//! The located tree a Spell file's TOML is read into (ADR-0057): every key and value carries the
//! 1-based source line it was written on, so every finding names its actual line (G6, Q13). Pure:
//! the binary crate's TOML boundary builds it, core only reads it.

use std::num::NonZeroU32;

/// A 1-based line of a Spell file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceLine(NonZeroU32);

impl SourceLine {
    /// The line `number` (0 is clamped to line 1: a line is never absent from a located value).
    #[must_use]
    pub fn new(number: usize) -> Self {
        let clamped = u32::try_from(number.max(1)).unwrap_or(u32::MAX);
        Self(NonZeroU32::new(clamped).unwrap_or(NonZeroU32::MIN))
    }

    /// The 1-based number.
    #[must_use]
    pub fn get(self) -> usize {
        self.0.get() as usize
    }
}

/// A value and the line it was written on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located<T> {
    /// The value.
    pub value: T,
    /// Where it was written.
    pub line: SourceLine,
}

impl<T> Located<T> {
    /// A located value.
    #[must_use]
    pub fn new(value: T, line: SourceLine) -> Self {
        Self { value, line }
    }
}

/// One TOML value, as the file wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthoredValue {
    /// A string.
    String(String),
    /// An integer.
    Integer(i64),
    /// `true` or `false`.
    Boolean(bool),
    /// An array.
    Array(Vec<Located<AuthoredValue>>),
    /// A table (inline, dotted or `[[array]]` element).
    Table(AuthoredTable),
    /// A float or a date-time: a TOML type no Spell field takes.
    Other,
}

/// One TOML table in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthoredTable {
    /// The line the table starts on (a `[[steps]]` element's header line).
    pub line: SourceLine,
    /// Keys and values in the order the file wrote them.
    pub entries: Vec<(Located<String>, Located<AuthoredValue>)>,
}

impl AuthoredTable {
    /// The value written under `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Located<AuthoredValue>> {
        self.entries
            .iter()
            .find(|(name, _)| name.value == key)
            .map(|(_, value)| value)
    }
}

/// What the TOML boundary made of the file's bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentReading {
    /// A document.
    Parsed(AuthoredTable),
    /// TOML refused it (syntax or a duplicate key), at `line` when TOML named one.
    Unparsable {
        /// The line TOML's span started on.
        line: Option<SourceLine>,
        /// TOML's own words (foreign: inert where drawn).
        message: String,
        /// TOML refused a repeated key rather than a syntax error.
        duplicate: bool,
    },
}

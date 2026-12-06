//! `$AGENTLEMANCER_OUTPUT`'s grammar (ADR-0057): the one way a `run` Step publishes Results.
//! Pure: the system adapter reads the bytes, this module reads them as `key=value` lines.

use super::definition::ResultKey;
use crate::domain::InertText;

/// The most bytes a result file may hold.
pub const RESULT_FILE_MAX_BYTES: usize = 65_536;
/// The most bytes one Result's value may hold.
pub const RESULT_VALUE_MAX_BYTES: usize = 4096;

/// Why a result file did not publish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResultProblem {
    /// F43: the private folder or the file could not be created.
    CreateFailed(String),
    /// F44: deleted, replaced by a link, or not the recorded regular file.
    Replaced,
    /// F45: another open or read error.
    Unreadable(String),
    /// F46: larger than [`RESULT_FILE_MAX_BYTES`].
    TooLarge,
    /// F47: not UTF-8, first invalid byte on this 1-based line.
    NotUtf8 {
        /// The line.
        line: usize,
    },
    /// F48: a key that is no id.
    InvalidKey {
        /// The line.
        line: usize,
        /// The key as written.
        key: String,
    },
    /// F49: a CR or NUL in a value.
    ControlInValue {
        /// The line.
        line: usize,
    },
    /// F50: a value over [`RESULT_VALUE_MAX_BYTES`].
    ValueTooLong {
        /// The key.
        key: String,
    },
    /// F51: a key the Step did not declare in `outputs`.
    NotDeclared {
        /// The line.
        line: usize,
        /// The key.
        key: String,
    },
    /// F52: a key written twice.
    Twice {
        /// The key.
        key: String,
        /// Its first line.
        first: usize,
        /// Its second line.
        second: usize,
    },
    /// F53: a non-empty line with no `=`.
    NotKeyValue {
        /// The line.
        line: usize,
    },
}

impl ResultProblem {
    /// The failure's words (every foreign part inert).
    #[must_use]
    pub fn words(&self) -> String {
        let inert = |text: &str| InertText::from_untrusted(text).as_str().to_owned();
        match self {
            Self::CreateFailed(os) => format!("could not create its result file: {}", inert(os)),
            Self::Replaced => "its result file was replaced or is not a regular file".to_owned(),
            Self::Unreadable(os) => format!("its result file could not be read: {}", inert(os)),
            Self::TooLarge => {
                format!("its result file is larger than {RESULT_FILE_MAX_BYTES} bytes")
            }
            Self::NotUtf8 { line } => format!("its result file is not valid UTF-8 (line {line})"),
            Self::InvalidKey { line, key } => {
                format!(
                    "its result file's line {line} has an invalid key \"{}\"",
                    inert(key)
                )
            }
            Self::ControlInValue { line } => {
                format!("its result file's line {line} holds a carriage return or NUL in its value")
            }
            Self::ValueTooLong { key } => format!(
                "its result file's value for {} is longer than {RESULT_VALUE_MAX_BYTES} bytes",
                inert(key)
            ),
            Self::NotDeclared { line, key } => format!(
                "its result file's line {line} names {}, which is not in outputs",
                inert(key)
            ),
            Self::Twice { key, first, second } => format!(
                "its result file names {} twice (lines {first} and {second})",
                inert(key)
            ),
            Self::NotKeyValue { line } => {
                format!("its result file's line {line} is not key=value")
            }
        }
    }
}

/// Reads a result file's bytes as the Step's Results.
///
/// # Errors
///
/// The first line that breaks the grammar.
pub fn parse(
    bytes: &[u8],
    outputs: &[ResultKey],
) -> Result<Vec<(ResultKey, String)>, ResultProblem> {
    if bytes.len() > RESULT_FILE_MAX_BYTES {
        return Err(ResultProblem::TooLarge);
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            let line = bytes[..error.valid_up_to()]
                .split(|byte| *byte == b'\n')
                .count();
            return Err(ResultProblem::NotUtf8 { line });
        }
    };
    let mut found: Vec<(ResultKey, String, usize)> = Vec::new();
    for (at, raw) in text.split_inclusive('\n').enumerate() {
        let line = at + 1;
        // One CR is removed only when it sits immediately before a real LF terminator; a
        // bare CR (final or alone) stays and is malformed (F49 / F53).
        let content = match raw.strip_suffix('\n') {
            Some(body) => body.strip_suffix('\r').unwrap_or(body),
            None => raw,
        };
        if content.is_empty() {
            continue;
        }
        let Some((key, value)) = content.split_once('=') else {
            return Err(ResultProblem::NotKeyValue { line });
        };
        let Some(parsed) = ResultKey::parse(key) else {
            return Err(ResultProblem::InvalidKey {
                line,
                key: key.to_owned(),
            });
        };
        if value.contains(['\r', '\0']) {
            return Err(ResultProblem::ControlInValue { line });
        }
        if value.len() > RESULT_VALUE_MAX_BYTES {
            return Err(ResultProblem::ValueTooLong {
                key: key.to_owned(),
            });
        }
        if !outputs.contains(&parsed) {
            return Err(ResultProblem::NotDeclared {
                line,
                key: key.to_owned(),
            });
        }
        if let Some((_, _, first)) = found.iter().find(|(seen, _, _)| *seen == parsed) {
            return Err(ResultProblem::Twice {
                key: key.to_owned(),
                first: *first,
                second: line,
            });
        }
        found.push((parsed, value.to_owned(), line));
    }
    Ok(found
        .into_iter()
        .map(|(key, value, _)| (key, value))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(names: &[&str]) -> Vec<ResultKey> {
        names
            .iter()
            .filter_map(|name| ResultKey::parse(name))
            .collect()
    }

    #[test]
    fn values_keep_every_byte_after_the_first_equals_sign() {
        let read = parse(b"a=x=y= z \nb=\r\n\nc=1", &keys(&["a", "b", "c"]));
        assert_eq!(
            read,
            Ok(vec![
                (
                    ResultKey::parse("a").unwrap_or_else(|| unreachable!()),
                    "x=y= z ".to_owned()
                ),
                (
                    ResultKey::parse("b").unwrap_or_else(|| unreachable!()),
                    String::new()
                ),
                (
                    ResultKey::parse("c").unwrap_or_else(|| unreachable!()),
                    "1".to_owned()
                ),
            ])
        );
    }

    #[test]
    fn each_breach_of_the_grammar_names_its_line_and_publishes_nothing() {
        let declared = keys(&["a"]);
        let cases: [(&[u8], ResultProblem); 10] = [
            (b"a=1\nnonsense\n", ResultProblem::NotKeyValue { line: 2 }),
            (
                b" a=1\n",
                ResultProblem::InvalidKey {
                    line: 1,
                    key: " a".to_owned(),
                },
            ),
            (b"a=1\rx\n", ResultProblem::ControlInValue { line: 1 }),
            (b"a=1\r", ResultProblem::ControlInValue { line: 1 }),
            (b"a=1\n\r", ResultProblem::NotKeyValue { line: 2 }),
            (
                b"a=1\nz=2\n",
                ResultProblem::NotDeclared {
                    line: 2,
                    key: "z".to_owned(),
                },
            ),
            (
                b"a=1\na=2\n",
                ResultProblem::Twice {
                    key: "a".to_owned(),
                    first: 1,
                    second: 2,
                },
            ),
            (b"a=1\n\xff", ResultProblem::NotUtf8 { line: 2 }),
            (b"a=\0\n", ResultProblem::ControlInValue { line: 1 }),
            (
                &b"a="
                    .iter()
                    .copied()
                    .chain(std::iter::repeat_n(b'x', RESULT_VALUE_MAX_BYTES + 1))
                    .collect::<Vec<u8>>(),
                ResultProblem::ValueTooLong {
                    key: "a".to_owned(),
                },
            ),
        ];
        for (bytes, problem) in cases {
            assert_eq!(parse(bytes, &declared), Err(problem), "{bytes:?}");
        }
        assert_eq!(
            parse(&vec![b'a'; RESULT_FILE_MAX_BYTES + 1], &declared),
            Err(ResultProblem::TooLarge)
        );
    }
}

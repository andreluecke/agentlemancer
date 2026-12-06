//! The one TOML boundary of the Spell file (ADR-0057): the file's text becomes a located tree
//! ([`DocumentReading`]) in which every key, value and table carries the 1-based line it was
//! written on. Core reads that tree and never sees `toml` or `serde`.

use agentlemancer_core::spell::document::{
    AuthoredTable, AuthoredValue, DocumentReading, Located, SourceLine,
};
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use toml::Spanned;

/// A TOML value with the spans of everything inside it.
enum Raw {
    String(String),
    Integer(i64),
    Boolean(bool),
    Array(Vec<Spanned<Raw>>),
    Table(Vec<(String, Spanned<Raw>)>),
    Other,
}

impl<'de> Deserialize<'de> for Raw {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(RawVisitor)
    }
}

struct RawVisitor;

impl<'de> Visitor<'de> for RawVisitor {
    type Value = Raw;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a TOML value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Raw, E> {
        Ok(Raw::Boolean(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Raw, E> {
        Ok(Raw::Integer(value))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Raw, E> {
        Ok(i64::try_from(value).map_or(Raw::Other, Raw::Integer))
    }

    fn visit_f64<E>(self, _value: f64) -> Result<Raw, E> {
        Ok(Raw::Other)
    }

    fn visit_str<E>(self, value: &str) -> Result<Raw, E> {
        Ok(Raw::String(value.to_owned()))
    }

    fn visit_string<E>(self, value: String) -> Result<Raw, E> {
        Ok(Raw::String(value))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Raw, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element::<Spanned<Raw>>()? {
            items.push(item);
        }
        Ok(Raw::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Raw, A::Error> {
        let mut entries = Vec::new();
        while let Some((key, value)) = map.next_entry::<String, Spanned<Raw>>()? {
            entries.push((key, value));
        }
        // A date-time arrives as a one-entry map under a private key.
        if entries
            .first()
            .is_some_and(|(key, _)| key.starts_with("$__toml_private"))
        {
            return Ok(Raw::Other);
        }
        Ok(Raw::Table(entries))
    }
}

/// The 1-based line of byte `offset` in `text`.
fn line_at(text: &str, offset: usize) -> SourceLine {
    let end = offset.min(text.len());
    SourceLine::new(text.as_bytes()[..end].split(|byte| *byte == b'\n').count())
}

/// The line of the `[[…]]` header of the table whose first key is on `key_line`: the nearest
/// header above it with only blank lines and comments between; the key's own line when the table
/// is inline (no header).
fn header_line(text: &str, key_line: SourceLine) -> SourceLine {
    let rows: Vec<&str> = text.lines().collect();
    let mut at = key_line.get().min(rows.len());
    while at > 1 {
        let above = rows[at - 2].trim();
        if above.starts_with('[') {
            return SourceLine::new(at - 1);
        }
        if above.is_empty() || above.starts_with('#') {
            at -= 1;
            continue;
        }
        break;
    }
    key_line
}

fn convert(text: &str, node: &Spanned<Raw>, in_array: bool) -> Located<AuthoredValue> {
    let line = line_at(text, node.span().start);
    let value = match node.get_ref() {
        Raw::String(value) => AuthoredValue::String(value.clone()),
        Raw::Integer(value) => AuthoredValue::Integer(*value),
        Raw::Boolean(value) => AuthoredValue::Boolean(*value),
        Raw::Array(items) => {
            AuthoredValue::Array(items.iter().map(|item| convert(text, item, true)).collect())
        }
        Raw::Table(entries) => {
            let table_line = match entries.first() {
                Some((_, first)) if in_array => {
                    header_line(text, line_at(text, first.span().start))
                }
                Some(_) | None => line,
            };
            return Located::new(
                AuthoredValue::Table(table(text, entries, table_line)),
                table_line,
            );
        }
        Raw::Other => AuthoredValue::Other,
    };
    Located::new(value, line)
}

fn table(text: &str, entries: &[(String, Spanned<Raw>)], line: SourceLine) -> AuthoredTable {
    AuthoredTable {
        line,
        entries: entries
            .iter()
            .map(|(key, value)| {
                let value = convert(text, value, false);
                (Located::new(key.clone(), value.line), value)
            })
            .collect(),
    }
}

/// Reads `text` as a Spell file's TOML.
pub(crate) fn read_document(text: &str) -> DocumentReading {
    match toml::from_str::<Raw>(text) {
        Ok(Raw::Table(entries)) => {
            DocumentReading::Parsed(table(text, &entries, SourceLine::new(1)))
        }
        Ok(Raw::String(_) | Raw::Integer(_) | Raw::Boolean(_) | Raw::Array(_) | Raw::Other) => {
            DocumentReading::Unparsable {
                line: None,
                message: "the document is not a table".to_owned(),
                duplicate: false,
            }
        }
        Err(error) => DocumentReading::Unparsable {
            line: error.span().map(|span| line_at(text, span.start)),
            message: error.message().to_owned(),
            duplicate: error.message().contains("duplicate key"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> AuthoredTable {
        match read_document(text) {
            DocumentReading::Parsed(table) => table,
            DocumentReading::Unparsable { message, .. } => panic!("unparsable: {message}"),
        }
    }

    #[test]
    fn every_key_and_value_carries_the_line_it_was_written_on() {
        let table = parsed(
            "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"run\"\n# c\ncommand = \"c\"\n\n[[steps]]\nkind = \"pane\"\n",
        );
        assert_eq!(table.get("version").map(|v| v.line.get()), Some(1));
        let Some(steps) = table.get("steps") else {
            panic!("steps")
        };
        let AuthoredValue::Array(items) = &steps.value else {
            panic!("array")
        };
        let lines: Vec<usize> = items.iter().map(|item| item.line.get()).collect();
        assert_eq!(lines, [4, 9], "a table's line is its [[steps]] header");
        let AuthoredValue::Table(first) = &items[0].value else {
            panic!("table")
        };
        assert_eq!(first.get("command").map(|v| v.line.get()), Some(7));
        assert_eq!(first.entries[0].0.line.get(), 5);
    }

    #[test]
    fn duplicate_keys_and_syntax_errors_name_their_line() {
        let DocumentReading::Unparsable {
            line, duplicate, ..
        } = read_document("a = 1\nb = 2\na = 3\n")
        else {
            panic!("duplicate")
        };
        assert_eq!((line.map(SourceLine::get), duplicate), (Some(3), true));
        let DocumentReading::Unparsable {
            line, duplicate, ..
        } = read_document("version = 1\nname = \"X\"\nsteps = [\n")
        else {
            panic!("syntax")
        };
        assert_eq!((line.map(SourceLine::get), duplicate), (Some(4), false));
    }

    #[test]
    fn a_float_is_kept_as_other_and_a_date_time_is_refused_at_its_line() {
        let table = parsed("a = 1.5\nc = true\n");
        assert!(matches!(table.entries[0].1.value, AuthoredValue::Other));
        assert!(matches!(
            table.entries[1].1.value,
            AuthoredValue::Boolean(true)
        ));
        let DocumentReading::Unparsable { line, .. } = read_document("a = 1\nb = 1979-05-27\n")
        else {
            panic!("a date-time is no value of a Spell file")
        };
        assert_eq!(line.map(SourceLine::get), Some(2));
    }
}

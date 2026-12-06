//! The tests-only presentation's injection: composing `[theme] mode` into a test's own
//! `config.toml` text (P7, ADR-0051).
//!
//! This crate has no TOML parser and gets none, so the text is read the way a TOML parser reads its
//! *line structure* — enough to tell a header from a key and neither from the continuation of a
//! multi-line string or array — and nothing else. Whatever the scanner cannot read (an unterminated
//! string or bracket, a key line without `=`, an invalid header) is the text of a test that
//! exercises the parser itself: it is returned verbatim, and the test owns what it wrote.

use crate::Presentation;

/// What one logical line of a TOML text is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    /// `[a.b]`: the table path `a.b`.
    Header,
    /// `[[a.b]]`: an array of tables.
    HeaderArray,
    /// `a.b = value`, inside the table `table`.
    Key,
}

/// One header or key of the text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// The zero-based line it starts on.
    line: usize,
    /// Header, array header or key.
    kind: Kind,
    /// The table a key sits in (empty: the root); a header's own path.
    table: Vec<String>,
    /// A key's dotted path inside its table (escapes of a `"basic"` component decoded); empty for a
    /// header.
    path: Vec<String>,
    /// The byte offset in its line of the text after a key's `=`; 0 for a header.
    value_at: usize,
}

/// What a value leaves open at the end of a line: the text of a multi-line string, or brackets.
#[derive(Debug, Default)]
struct Open {
    /// The delimiter of the multi-line string the value is inside (`"""` or `'''`).
    string: Option<&'static str>,
    /// Unclosed `[` and `{` of the value.
    depth: usize,
}

/// A `"basic"` key component's text with its TOML escapes decoded (`\b \t \n \f \r \e \" \\ \xHH
/// \uHHHH \UHHHHHHHH`); `None` for an escape TOML does not have or a code point that is no `char`.
fn decode_basic(inner: &str) -> Option<String> {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let digits = |chars: &mut std::str::Chars<'_>, count: usize| {
            let mut code = 0u32;
            for _ in 0..count {
                code = code
                    .checked_mul(16)?
                    .checked_add(chars.next()?.to_digit(16)?)?;
            }
            char::from_u32(code)
        };
        out.push(match chars.next()? {
            'b' => '\u{8}',
            't' => '\t',
            'n' => '\n',
            'f' => '\u{c}',
            'r' => '\r',
            'e' => '\u{1b}',
            '"' => '"',
            '\\' => '\\',
            'x' => digits(&mut chars, 2)?,
            'u' => digits(&mut chars, 4)?,
            'U' => digits(&mut chars, 8)?,
            _ => return None,
        });
    }
    Some(out)
}

/// `text`'s leading dotted key path (bare, `"basic"` or `'literal'` components, whitespace free
/// around the dots) and what follows it; `None` when it does not start with one.
fn key_path(text: &str) -> Option<(Vec<String>, &str)> {
    let mut path = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        let component = if let Some(inner) = rest.strip_prefix('"') {
            let mut end = None;
            let mut escaped = false;
            for (at, ch) in inner.char_indices() {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    end = Some(at);
                    break;
                }
            }
            let end = end?;
            let name = decode_basic(&inner[..end])?;
            rest = &inner[end + 1..];
            name
        } else if let Some(inner) = rest.strip_prefix('\'') {
            let end = inner.find('\'')?;
            let name = inner[..end].to_owned();
            rest = &inner[end + 1..];
            name
        } else {
            let end = rest
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'))
                .unwrap_or(rest.len());
            if end == 0 {
                return None;
            }
            let name = rest[..end].to_owned();
            rest = &rest[end..];
            name
        };
        path.push(component);
        let after = rest.trim_start();
        if let Some(next) = after.strip_prefix('.') {
            rest = next;
        } else {
            return Some((path, after));
        }
    }
}

/// The byte offset just after the closing `delimiter` (`"""` or `'''`) of a multi-line string whose
/// text is `text`; `None` when it does not close in `text`. A basic string's `\` escapes the next
/// byte (so `\"""` does not close), and a run of up to five quotes ends with the closer, the
/// extra one or two quotes being content.
fn close_multiline(text: &str, delimiter: &str) -> Option<usize> {
    let quote = *delimiter.as_bytes().first()?;
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'\\' && quote == b'"' {
            at += 2;
        } else if bytes[at] == quote {
            let run = bytes[at..].iter().take_while(|&&b| b == quote).count();
            if run >= 3 {
                return Some(at + run.min(5));
            }
            at += run;
        } else {
            at += 1;
        }
    }
    None
}

/// `text` (a value, or the rest of a line inside one) read up to its end or its comment, added to
/// `open`; `None` for a string that does not close on its line or a bracket closed too often.
fn read_value(text: &str, open: &mut Open) -> Option<()> {
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        match ch {
            '#' => return Some(()),
            '"' | '\'' => {
                let delimiter = if ch == '"' { "\"\"\"" } else { "'''" };
                if let Some(after) = rest.strip_prefix(delimiter) {
                    if let Some(end) = close_multiline(after, delimiter) {
                        rest = &after[end..];
                    } else {
                        open.string = Some(delimiter);
                        return Some(());
                    }
                } else {
                    let inner = &rest[1..];
                    let mut end = None;
                    let mut escaped = false;
                    for (at, c) in inner.char_indices() {
                        if escaped {
                            escaped = false;
                        } else if c == '\\' && ch == '"' {
                            escaped = true;
                        } else if c == ch {
                            end = Some(at);
                            break;
                        }
                    }
                    rest = &inner[end? + 1..];
                }
            }
            '[' | '{' => {
                open.depth += 1;
                rest = &rest[1..];
            }
            ']' | '}' => {
                open.depth = open.depth.checked_sub(1)?;
                rest = &rest[1..];
            }
            other => rest = &rest[other.len_utf8()..],
        }
    }
    Some(())
}

/// The headers and keys of `toml`, in order; `None` when its line structure cannot be read.
fn scan(toml: &str) -> Option<Vec<Entry>> {
    let mut entries = Vec::new();
    let mut table: Vec<String> = Vec::new();
    let mut open = Open::default();
    for (line, raw) in toml.lines().enumerate() {
        if let Some(delimiter) = open.string {
            // Inside a multi-line string: only its closing delimiter matters.
            if let Some(end) = close_multiline(raw, delimiter) {
                open.string = None;
                read_value(&raw[end..], &mut open)?;
            }
            continue;
        }
        if open.depth > 0 {
            read_value(raw, &mut open)?;
            continue;
        }
        let text = raw.trim_start();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        if let Some(inner) = text.strip_prefix('[') {
            let (kind, inner, close) = match inner.strip_prefix('[') {
                Some(inner) => (Kind::HeaderArray, inner, "]]"),
                None => (Kind::Header, inner, "]"),
            };
            let (path, after) = key_path(inner)?;
            let after = after.strip_prefix(close)?.trim_start();
            if !(after.is_empty() || after.starts_with('#')) {
                return None;
            }
            table.clone_from(&path);
            entries.push(Entry {
                line,
                kind,
                table: path,
                path: Vec::new(),
                value_at: 0,
            });
        } else {
            let (path, after) = key_path(text)?;
            let value = after.strip_prefix('=')?;
            read_value(value, &mut open)?;
            entries.push(Entry {
                line,
                kind: Kind::Key,
                table: table.clone(),
                path,
                value_at: raw.len() - value.len(),
            });
        }
    }
    (open.string.is_none() && open.depth == 0).then_some(entries)
}

/// `text` — a quoted string starting at its first character — read up to just after its closing
/// quote; `None` when it does not close on the line.
fn skip_string(text: &str) -> Option<&str> {
    let quote = text.chars().next()?;
    let triple = if quote == '"' { "\"\"\"" } else { "'''" };
    if let Some(after) = text.strip_prefix(triple) {
        return close_multiline(after, triple).map(|end| &after[end..]);
    }
    let inner = &text[1..];
    let mut escaped = false;
    for (at, ch) in inner.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' && quote == '"' {
            escaped = true;
        } else if ch == quote {
            return Some(&inner[at + 1..]);
        }
    }
    None
}

/// `text` (an inline table's value) read up to the `,` or `}` that ends it, left unread; `None`
/// when the line ends first.
fn skip_inline_value(text: &str) -> Option<&str> {
    let mut rest = text.trim_start();
    let mut depth = 0usize;
    loop {
        let ch = rest.chars().next()?;
        match ch {
            '"' | '\'' => rest = skip_string(rest)?,
            '[' | '{' => {
                depth += 1;
                rest = &rest[1..];
            }
            ']' | '}' if depth > 0 => {
                depth -= 1;
                rest = &rest[1..];
            }
            '}' | ',' => return Some(rest),
            '#' => return None,
            other => rest = &rest[other.len_utf8()..],
        }
    }
}

/// Whether the body of a one-line inline table (the text after its `{`) has a top-level `mode`
/// key, decoded; `None` when the table does not close on the line or is not readable.
fn inline_has_mode(body: &str) -> Option<bool> {
    let mut rest = body;
    loop {
        rest = rest.trim_start();
        if rest.starts_with('}') {
            return Some(false);
        }
        let (path, after) = key_path(rest)?;
        let after = after.strip_prefix('=')?;
        if path.first().is_some_and(|key| key == "mode") {
            return Some(true);
        }
        rest = skip_inline_value(after)?.trim_start();
        if let Some(next) = rest.strip_prefix(',') {
            rest = next;
        } else if !rest.starts_with('}') {
            return None;
        }
    }
}

/// `toml` with `mode = "<key>"` made the first key of the one-line inline table that `entry`'s
/// value is; `None` when the value is not such a table, spells a `mode` itself, or is not readable.
fn inject_inline(toml: &str, entry: &Entry, key: &str) -> Option<String> {
    let lines: Vec<&str> = toml.lines().collect();
    let raw = *lines.get(entry.line)?;
    let value = raw.get(entry.value_at..)?.trim_start();
    let brace = raw.len() - value.len();
    let body = value.strip_prefix('{')?;
    if inline_has_mode(body)? {
        return None;
    }
    let separator = if body.trim_start().starts_with('}') {
        ""
    } else if body.starts_with(char::is_whitespace) {
        ","
    } else {
        ", "
    };
    let at = brace + 1;
    let mut out = String::with_capacity(toml.len() + key.len() + 16);
    for (index, line) in lines.iter().enumerate() {
        if index == entry.line {
            out.push_str(&line[..at]);
            out.push_str("mode = \"");
            out.push_str(key);
            out.push('"');
            out.push_str(separator);
            out.push_str(&line[at..]);
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    Some(out)
}

/// `toml` with the theme mode of `presentation` composed in, every other setting kept.
/// Verbatim when `presentation` is `None`, when the text spells the mode itself (a `mode` key of
/// the `[theme]` table, `theme.mode`, `mode` in an inline `theme = { … }`) or the theme as a
/// non-table (`theme = "…"`, `[[theme]]`), when it mixes root-level `theme.…` keys or an inline
/// `theme` with a `[theme]` header (invalid TOML), and when its line structure cannot be read (a
/// test of the parser). Key components are compared decoded (`["th\u0065me"]` is `[theme]`).
/// Otherwise:
///
/// - a `[theme]` header — any spelling of it: `[ theme ]`, `["theme"]`, a trailing comment — gets
///   `mode = "<p>"` on the line after it;
/// - root-level dotted `theme.…` keys get `theme.mode = "<p>"` at the end of the root section (right
///   before the first header, or at the end of the text);
/// - a root `theme = { … }` on one line gets `mode = "<p>"` as its first key (`{}` becomes
///   `{mode = "<p>"}`); an inline table spread over several lines is not read and stays verbatim;
/// - a text with none of these (no theme, or only `[theme.…]` sub-tables) gets `[theme]` and the key
///   appended.
#[must_use]
pub fn inject_presentation(toml: &str, presentation: Option<Presentation>) -> String {
    let verbatim = || toml.to_owned();
    let Some(presentation) = presentation else {
        return verbatim();
    };
    let Some(entries) = scan(toml) else {
        return verbatim();
    };
    let is_theme = |name: Option<&String>| name.is_some_and(|name| name == "theme");
    let mut header = None;
    let mut root_dotted = false;
    let mut inline = None;
    for entry in &entries {
        match entry.kind {
            Kind::HeaderArray => {
                if is_theme(entry.table.first()) {
                    return verbatim();
                }
            }
            Kind::Header => {
                if entry.table == ["theme"] && header.is_none() {
                    header = Some(entry.line);
                }
            }
            Kind::Key => {
                if entry.table == ["theme"] && entry.path.first().is_some_and(|key| key == "mode") {
                    return verbatim();
                }
                if entry.table.is_empty() && is_theme(entry.path.first()) {
                    match entry.path.get(1) {
                        None => inline = Some(entry),
                        Some(key) if key == "mode" => return verbatim(),
                        Some(_) => root_dotted = true,
                    }
                }
            }
        }
    }
    if ((root_dotted || inline.is_some()) && header.is_some()) || (root_dotted && inline.is_some())
    {
        return verbatim();
    }
    if let Some(entry) = inline {
        return inject_inline(toml, entry, presentation.key()).unwrap_or_else(verbatim);
    }
    let lines: Vec<&str> = toml.lines().collect();
    let key = presentation.key();
    let (at, text) = if let Some(at) = header {
        (at + 1, format!("mode = \"{key}\""))
    } else if root_dotted {
        let first_header = entries
            .iter()
            .find(|entry| entry.kind != Kind::Key)
            .map_or(lines.len(), |entry| entry.line);
        (first_header, format!("theme.mode = \"{key}\""))
    } else {
        let mut out = toml.to_owned();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("\n[theme]\nmode = \"");
        out.push_str(key);
        out.push_str("\"\n");
        return out;
    };
    let mut out = String::with_capacity(toml.len() + text.len() + 2);
    for (index, raw) in lines.iter().enumerate() {
        if index == at {
            out.push_str(&text);
            out.push('\n');
        }
        out.push_str(raw);
        out.push('\n');
    }
    if at >= lines.len() {
        out.push_str(&text);
        out.push('\n');
    }
    out
}

/// The tests-only presentation's injection (P7, ADR-0051).
#[cfg(test)]
mod tests {
    use super::{Presentation, inject_presentation};

    const PLAIN: Option<Presentation> = Some(Presentation::Plain);

    #[test]
    fn unset_leaves_every_config_as_written() {
        for toml in [
            "",
            "[list]\ndead = \"hidden\"\n",
            "[theme]\nname = \"votive\"\n",
        ] {
            assert_eq!(inject_presentation(toml, None), toml);
        }
    }

    #[test]
    fn a_config_without_a_theme_table_gains_one_and_keeps_every_other_table() {
        assert_eq!(
            inject_presentation("", PLAIN),
            "\n[theme]\nmode = \"plain\"\n"
        );
        assert_eq!(
            inject_presentation("[list]\ndead = \"hidden\"", PLAIN),
            "[list]\ndead = \"hidden\"\n\n[theme]\nmode = \"plain\"\n"
        );
        assert_eq!(
            inject_presentation(
                "[theme.harnesses.cc]\nclass = \"x\"\n",
                Some(Presentation::Immersive)
            ),
            "[theme.harnesses.cc]\nclass = \"x\"\n\n[theme]\nmode = \"immersive\"\n"
        );
    }

    #[test]
    fn a_theme_table_gains_the_mode_right_after_its_header_however_the_header_is_spelled() {
        for header in [
            "[theme]",
            "[theme] # existing palette",
            "  [ theme ]",
            "[\"theme\"]",
            "['theme']   # quoted",
        ] {
            assert_eq!(
                inject_presentation(
                    &format!("{header}\nname = \"votive\"\n[list]\ndead = \"hidden\"\n"),
                    PLAIN
                ),
                format!(
                    "{header}\nmode = \"plain\"\nname = \"votive\"\n[list]\ndead = \"hidden\"\n"
                ),
                "{header:?}"
            );
        }
    }

    #[test]
    fn root_level_dotted_theme_keys_gain_a_dotted_mode_before_the_first_header() {
        assert_eq!(
            inject_presentation("theme.name = \"votive\"\n", PLAIN),
            "theme.name = \"votive\"\ntheme.mode = \"plain\"\n"
        );
        assert_eq!(
            inject_presentation(
                "\"theme\".name = \"votive\"\n[list]\ndead = \"hidden\"\n",
                PLAIN
            ),
            "\"theme\".name = \"votive\"\ntheme.mode = \"plain\"\n[list]\ndead = \"hidden\"\n"
        );
        assert_eq!(
            inject_presentation(
                "theme.name = \"votive\"\n[theme.harnesses.cc]\nclass = \"x\"\n",
                PLAIN
            ),
            "theme.name = \"votive\"\ntheme.mode = \"plain\"\n[theme.harnesses.cc]\nclass = \"x\"\n"
        );
    }

    #[test]
    fn a_test_that_spells_its_own_mode_or_theme_keeps_it_verbatim() {
        for toml in [
            "[theme]\nmode = \"immersive\"\n",
            "[theme]\nname = \"seance\"\n  mode=\"loud\"\n",
            "[theme]\n\"mode\" = 1\n",
            "theme = \"cold_crypt\"\n",
            "theme = { mode = \"immersive\", name = \"votive\" }\n",
            "theme = {\"mo\\u0064e\" = \"immersive\"}\n",
            "theme = {\n  name = \"votive\"\n}\n",
            "[\"th\\u0065me\"]\n\"mo\\u0064e\" = \"immersive\"\n",
            "[theme]\n'mode' = \"plain\"\n",
            "theme.mode = \"plain\"\n[list]\n",
            "[[theme]]\nname = \"a\"\n",
        ] {
            assert_eq!(inject_presentation(toml, PLAIN), toml, "{toml:?}");
        }
        // A `mode` key in another table is not the theme's.
        assert_eq!(
            inject_presentation("[arrivals]\nmode = \"portal\"\n", PLAIN),
            "[arrivals]\nmode = \"portal\"\n\n[theme]\nmode = \"plain\"\n"
        );
    }

    #[test]
    fn a_basic_key_is_compared_decoded() {
        // `\u0065` is `e`: valid TOML spells the table `theme` and so gets its mode inside it, not a
        // second `[theme]` (critic D8).
        assert_eq!(
            inject_presentation("[\"th\\u0065me\"]\nname = \"votive\"\n", PLAIN),
            "[\"th\\u0065me\"]\nmode = \"plain\"\nname = \"votive\"\n"
        );
        assert_eq!(
            inject_presentation("\"th\\u0065me\".name = \"votive\"\n[list]\n", PLAIN),
            "\"th\\u0065me\".name = \"votive\"\ntheme.mode = \"plain\"\n[list]\n"
        );
        assert_eq!(
            inject_presentation("[\"\\U00000074heme\"]\n", PLAIN),
            "[\"\\U00000074heme\"]\nmode = \"plain\"\n"
        );
        // An escape TOML does not have is not a key at all: unreadable, verbatim.
        let bad = "[\"th\\qeme\"]\nname = \"votive\"\n";
        assert_eq!(inject_presentation(bad, PLAIN), bad);
    }

    #[test]
    fn an_inline_theme_table_gains_the_mode_as_its_first_key() {
        for (toml, want) in [
            (
                "theme = { name = \"votive\" }\n",
                "theme = {mode = \"plain\", name = \"votive\" }\n",
            ),
            (
                "theme={name=\"votive\"}\n[list]\ndead = \"hidden\"\n",
                "theme={mode = \"plain\", name=\"votive\"}\n[list]\ndead = \"hidden\"\n",
            ),
            ("theme = {}\n", "theme = {mode = \"plain\"}\n"),
            (
                "theme = { }  # none\n",
                "theme = {mode = \"plain\" }  # none\n",
            ),
            (
                "\"theme\" = { harnesses = { cc = { class = \"mode, }\" } }, name = \"x\" }\n",
                "\"theme\" = {mode = \"plain\", harnesses = { cc = { class = \"mode, }\" } }, name = \"x\" }\n",
            ),
        ] {
            assert_eq!(inject_presentation(toml, PLAIN), want, "{toml:?}");
        }
        // A `mode` nested deeper is not the theme's own.
        assert_eq!(
            inject_presentation("theme = { harnesses = { mode = 1 } }\n", PLAIN),
            "theme = {mode = \"plain\", harnesses = { mode = 1 } }\n"
        );
    }

    #[test]
    fn text_that_only_looks_like_a_header_is_not_one() {
        // A multi-line string and a multi-line array holding `[theme]` lines.
        let strings = "[spell]\nnote = \"\"\"\n[theme]\nmode = \"x\"\n\"\"\"\nitems = [\n  \"a\",\n[theme]\n]\n";
        assert_eq!(
            inject_presentation(strings, PLAIN),
            format!("{strings}\n[theme]\nmode = \"plain\"\n")
        );
        // A `[theme]` inside a comment or a string value.
        let quoted = "# [theme]\nnote = \"[theme]\" # [theme]\n";
        assert_eq!(
            inject_presentation(quoted, PLAIN),
            format!("{quoted}\n[theme]\nmode = \"plain\"\n")
        );
    }

    #[test]
    fn a_multiline_basic_string_is_closed_by_an_unescaped_delimiter_only() {
        // `\"""` is an escaped quote and two more, not a closer; the table after the string is read.
        for toml in [
            "note = \"\"\"a \\\"\"\" b\"\"\"\n[theme]\nname = \"votive\"\n",
            "note = \"\"\"\nline \\\"\"\"\n[theme]\nmode = \"x\"\n\"\"\"\n[theme]\nname = \"votive\"\n",
            "note = \"\"\"quoted \"\"\"\" # five quotes close at the last three\n[theme]\nname = \"votive\"\n",
            "note = '''a \\'''\n[theme]\nname = \"votive\"\n",
            "theme = { name = \"votive\", note = \"\"\"x \\\"\"\" y\"\"\" }\n",
        ] {
            let composed = inject_presentation(toml, PLAIN);
            assert_ne!(composed, toml, "{toml:?} is readable, so it gains the mode");
            assert_eq!(
                composed.matches("mode = \"plain\"").count(),
                1 + toml.matches("mode = \"plain\"").count(),
                "{composed:?}"
            );
        }
    }

    #[test]
    fn text_whose_structure_cannot_be_read_is_the_tests_own() {
        for toml in [
            "[theme\nname = \"votive\"\n",
            "not a key\n",
            "[list]\nitems = [\n\"a\"\n",
            "note = \"\"\"\nopen\n",
            "[theme] stray\n",
            "theme.name = \"votive\"\n[theme]\nname = \"a\"\n",
        ] {
            assert_eq!(inject_presentation(toml, PLAIN), toml, "{toml:?}");
        }
    }
}

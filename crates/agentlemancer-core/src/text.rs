//! Small pure text helpers shared by every crate that reports another program's bytes or hands
//! words to a shell: one spelling of a truncated finding ([`briefly`]) and one POSIX quoting
//! ([`shell_single_quote`]).

/// A fragment of another program's data, capped for embedding in a `found:` field or an error
/// message.
///
/// Findings are read by agents and humans, not by parsers: a megabyte of unexpected output in a
/// finding helps nobody. Trims, then cuts on a `char` boundary and marks that it cut, so a
/// truncated finding is never mistaken for the whole of what was found.
#[must_use]
pub fn briefly(text: &str) -> String {
    const LIMIT: usize = 120;

    let trimmed = text.trim();
    match trimmed.char_indices().nth(LIMIT) {
        None => trimmed.to_owned(),
        Some((cut, _)) => match trimmed.get(..cut) {
            Some(head) => format!("{head}… (truncated)"),
            None => trimmed.to_owned(),
        },
    }
}

/// A word [`shell_single_quote`] refuses: it holds a NUL byte, which no POSIX shell word and no
/// `exec` argument can carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the word holds a NUL byte")]
pub struct HoldsNul;

/// One word wrapped in single quotes, every `'` inside it written `'\''` (close, an escaped
/// quote, reopen), or [`HoldsNul`] when it holds a NUL.
///
/// Inside single quotes a POSIX shell takes every byte literally (spaces, `$`, backticks,
/// newlines, backslashes) with exactly one exception, the single quote itself, which the splice
/// spells. Always quoted, even when nothing needs it: an unquoted-when-safe rule would have to be
/// right about what "safe" means in every shell, and always quoting costs two characters.
///
/// # Errors
///
/// [`HoldsNul`] when `word` contains `'\0'`: the shell would cut the word there, so passing it
/// on would run something other than what was asked for.
pub fn shell_single_quote(word: &str) -> Result<String, HoldsNul> {
    if word.contains('\0') {
        return Err(HoldsNul);
    }
    Ok(format!("'{}'", word.replace('\'', r"'\''")))
}

#[cfg(test)]
mod tests {
    use super::{HoldsNul, briefly, shell_single_quote};

    #[test]
    fn briefly_keeps_short_findings_whole_and_marks_what_it_cuts() {
        assert_eq!(briefly("  not json  "), "not json");

        let long = "x".repeat(500);
        let cut = briefly(&long);
        assert!(cut.len() < long.len());
        assert!(cut.ends_with("… (truncated)"), "{cut}");
    }

    #[test]
    fn briefly_cuts_on_a_char_boundary() {
        // A multi-byte finding must not panic or produce invalid UTF-8 at the cut.
        let long = "ø".repeat(500);

        let cut = briefly(&long);

        assert!(cut.len() < long.len());
        assert!(cut.ends_with("… (truncated)"), "{cut}");
    }

    #[test]
    fn a_word_holding_a_quote_cannot_break_out_of_its_quoting() {
        // What a shell reconstructs from that: the original word, one argument, no injection.
        assert_eq!(shell_single_quote("a'b").as_deref(), Ok(r"'a'\''b'"));
    }

    #[test]
    fn a_word_made_only_of_quotes_is_escaped_quote_by_quote() {
        assert_eq!(shell_single_quote("''").as_deref(), Ok("''\\'''\\'''"));
    }

    #[test]
    fn a_word_holding_a_nul_is_refused() {
        assert_eq!(shell_single_quote("a\0b"), Err(HoldsNul));
    }
}

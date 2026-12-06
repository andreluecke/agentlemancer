//! The **end of options** in another program's observed command line (`ADR-0057` slice 2).
//!
//! agentlemancer reads a Harness's command line from `ps … args=`, argv joined with spaces, so a
//! Summon prompt's words are indistinguishable from the Harness's own flags. A prompt is always
//! the last argument and is introduced by a boundary the adapter writes (`--`, or opencode's
//! `--prompt=` word); every reader of another program's argv reads options only up to it, so a
//! prompt's words are never a flag, a marker or a Session id.
//!
//! Core holds the **mechanism and two shapes**, never a Harness's spelling (it does not learn a
//! Harness's argv): the crate that owns a Harness's reading declares which shape that Harness
//! uses.

/// The POSIX word that ends a program's options: the words after it are arguments, never flags.
pub const TERMINATOR: &str = "--";

/// The shape of the word that ends a Harness's own command-line options in an observed argv.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionsEnd {
    /// A standalone [`TERMINATOR`] word ends the options; the words after it are the prompt.
    Terminator,
    /// The first word that starts with this prefix begins the prompt: it and every word after it
    /// are the prompt (opencode's `--prompt=<p>`, one argv word).
    PromptWord(&'static str),
}

impl OptionsEnd {
    /// The option words of `words`: those before the boundary word (all of them when there is
    /// none). The boundary word itself and everything after it are not options.
    #[must_use]
    pub fn options<'w, 'a>(self, words: &'w [&'a str]) -> &'w [&'a str] {
        let boundary = match self {
            Self::Terminator => words.iter().position(|word| *word == TERMINATOR),
            Self::PromptWord(prefix) => words.iter().position(|word| word.starts_with(prefix)),
        };
        match boundary {
            Some(index) => &words[..index],
            None => words,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{OptionsEnd, TERMINATOR};

    const PROMPT: OptionsEnd = OptionsEnd::PromptWord("--prompt=");

    #[test]
    fn a_terminator_ends_the_options_before_itself() {
        let words = ["-x", "--", "--print", "hi"];
        assert_eq!(OptionsEnd::Terminator.options(&words), &["-x"]);
    }

    #[test]
    fn no_boundary_leaves_every_word_an_option() {
        let words = ["-p", "--print", "x"];
        assert_eq!(OptionsEnd::Terminator.options(&words), &words[..]);
        assert_eq!(PROMPT.options(&words), &words[..]);
    }

    #[test]
    fn the_first_boundary_wins() {
        let words = ["a", "--", "b", "--", "c"];
        assert_eq!(OptionsEnd::Terminator.options(&words), &["a"]);
        let words = ["a", "--prompt=x", "--prompt=y"];
        assert_eq!(PROMPT.options(&words), &["a"]);
    }

    #[test]
    fn only_the_exact_terminator_ends_the_options() {
        let words = ["--x", "a--b", "---", "--"];
        assert_eq!(
            OptionsEnd::Terminator.options(&words),
            &["--x", "a--b", "---"]
        );
        assert_eq!(TERMINATOR, "--");
    }

    #[test]
    fn the_prompt_word_is_matched_by_prefix_and_an_empty_slice_has_no_options() {
        let words = ["--prompt=", "--session", "x"];
        assert_eq!(PROMPT.options(&words).len(), 0);
        assert_eq!(PROMPT.options(&[]).len(), 0);
        assert_eq!(OptionsEnd::Terminator.options(&[]).len(), 0);
        let words = ["--prompt", "x"];
        assert_eq!(
            PROMPT.options(&words),
            &words[..],
            "the two-word form has no boundary"
        );
    }
}

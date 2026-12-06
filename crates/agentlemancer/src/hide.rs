//! `config.toml`'s `[worktrees] hide` patterns, compiled once (`ADR-0031` "Which worktrees get a
//! row").
//!
//! The syntax is `globset`'s: `*`, `?`, `**`, `[..]`, `{a,b}`, with `*` never crossing a `/`
//! (`literal_separator`). A leading `~/` is the home folder. A pattern starting with `!` is
//! refused rather than silently ignored: gitignore-style negation is not supported, and a hide
//! pattern that quietly matches nothing would be a promise the list does not keep.

use std::path::Path;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

/// A compiled hide set. The gather evaluates it for every observed worktree path.
///
/// Two sets are equal when their patterns, as written, are: compilation is a function of them
/// and of the home folder, which is fixed for the process.
#[derive(Debug, Clone)]
pub(crate) struct HideSet {
    set: GlobSet,
    patterns: Vec<String>,
}

impl PartialEq for HideSet {
    fn eq(&self, other: &Self) -> bool {
        self.patterns == other.patterns
    }
}

impl Eq for HideSet {}

/// Why a hide pattern was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub(crate) enum HideError {
    /// The pattern is not a valid glob.
    #[error("hide pattern {pattern:?} is not a valid glob: {reason}")]
    Invalid {
        /// The pattern as written.
        pattern: String,
        /// `globset`'s own words.
        reason: String,
    },
    /// The pattern negates (`!…`), which is not supported.
    #[error("hide pattern {pattern:?} starts with `!`; negation is not supported")]
    Negation {
        /// The pattern as written.
        pattern: String,
    },
    /// The pattern starts with `~/` and the home folder is unknown.
    #[error("hide pattern {pattern:?} starts with `~/`, but the home folder is unknown")]
    NoHome {
        /// The pattern as written.
        pattern: String,
    },
}

impl HideSet {
    /// The empty set: nothing is hidden.
    #[must_use]
    pub(crate) fn empty() -> Self {
        Self {
            set: GlobSet::empty(),
            patterns: Vec::new(),
        }
    }

    /// Compiles `patterns`, expanding a leading `~/` from `home`.
    ///
    /// # Errors
    ///
    /// The first pattern that is invalid, negates, or needs an unknown home.
    pub(crate) fn compile(patterns: &[String], home: Option<&Path>) -> Result<Self, HideError> {
        let mut builder = GlobSetBuilder::new();
        for pattern in patterns {
            if pattern.starts_with('!') {
                return Err(HideError::Negation {
                    pattern: pattern.clone(),
                });
            }
            let expanded = match pattern.strip_prefix("~/") {
                Some(rest) => match home {
                    Some(home) => home.join(rest).to_string_lossy().into_owned(),
                    None => {
                        return Err(HideError::NoHome {
                            pattern: pattern.clone(),
                        });
                    }
                },
                None => pattern.clone(),
            };
            let glob = GlobBuilder::new(&expanded)
                .literal_separator(true)
                .build()
                .map_err(|error| HideError::Invalid {
                    pattern: pattern.clone(),
                    reason: error.kind().to_string(),
                })?;
            builder.add(glob);
        }
        let set = builder.build().map_err(|error| HideError::Invalid {
            pattern: patterns.join(", "),
            reason: error.kind().to_string(),
        })?;
        Ok(Self {
            set,
            patterns: patterns.to_vec(),
        })
    }

    /// Whether `path` matches any pattern.
    #[must_use]
    pub(crate) fn matches(&self, path: &Path) -> bool {
        self.set.is_match(path)
    }

    /// The patterns as written, in configuration order.
    #[must_use]
    pub(crate) fn patterns(&self) -> &[String] {
        &self.patterns
    }

    /// How many of `paths` each pattern matches, in [`Self::patterns`]' order.
    #[must_use]
    pub(crate) fn match_counts<'a>(&self, paths: impl IntoIterator<Item = &'a Path>) -> Vec<usize> {
        let mut counts = vec![0; self.patterns.len()];
        for path in paths {
            for index in self.set.matches(path) {
                if let Some(count) = counts.get_mut(index) {
                    *count += 1;
                }
            }
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{HideError, HideSet};

    fn compiled(patterns: &[&str]) -> HideSet {
        let owned: Vec<String> = patterns
            .iter()
            .map(|pattern| (*pattern).to_owned())
            .collect();
        match HideSet::compile(&owned, Some(Path::new("/home/u"))) {
            Ok(set) => set,
            Err(error) => panic!("{patterns:?} compiles: {error}"),
        }
    }

    #[test]
    fn a_star_never_crosses_a_slash_and_a_double_star_does() {
        let single = compiled(&["/w/*-scratch"]);
        assert!(single.matches(Path::new("/w/a-scratch")));
        assert!(!single.matches(Path::new("/w/deep/a-scratch")));
        let double = compiled(&["/w/**/tmp-*"]);
        assert!(double.matches(Path::new("/w/deep/er/tmp-1")));
        assert!(!HideSet::empty().matches(Path::new("/w/a-scratch")));
    }

    #[test]
    fn a_home_pattern_expands_and_negation_or_bad_syntax_is_refused() {
        assert!(
            compiled(&["~/git/*/.claude/worktrees/*"])
                .matches(Path::new("/home/u/git/agentlemancer/.claude/worktrees/x"))
        );
        let refused = |pattern: &str, home| HideSet::compile(&[pattern.to_owned()], home).err();
        assert!(matches!(
            refused("!/w/keep", Some(Path::new("/h"))),
            Some(HideError::Negation { .. })
        ));
        assert!(matches!(
            refused("/w/[unclosed", Some(Path::new("/h"))),
            Some(HideError::Invalid { .. })
        ));
        assert!(matches!(
            refused("~/x", None),
            Some(HideError::NoHome { .. })
        ));
    }
}

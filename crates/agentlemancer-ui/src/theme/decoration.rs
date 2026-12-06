//! The per-harness customization of `[theme.harnesses.<cc|oc|om>]` (ADR-0051): a
//! class (a short human label) and an avatar (one of five shipped ids). This module parses and
//! reports them; the immersive character sheet (`crate::render::immersive`) draws them.

use agentlemancer_core::domain::HarnessKind;

/// The most Unicode scalar values a class may hold after trimming.
pub const CLASS_MAX_SCALARS: usize = 64;

/// One of the five shipped avatars. Exact and case-sensitive as a config value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Avatar {
    /// `scribe`.
    Scribe,
    /// `bone-artificer`.
    BoneArtificer,
    /// `wisp`.
    Wisp,
    /// `tomb`.
    Tomb,
    /// `necromancer`.
    Necromancer,
}

impl Avatar {
    /// Every avatar, in the order the accepted-values list prints them.
    pub const ALL: [Self; 5] = [
        Self::Scribe,
        Self::BoneArtificer,
        Self::Wisp,
        Self::Tomb,
        Self::Necromancer,
    ];

    /// The id a user writes in `config.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Scribe => "scribe",
            Self::BoneArtificer => "bone-artificer",
            Self::Wisp => "wisp",
            Self::Tomb => "tomb",
            Self::Necromancer => "necromancer",
        }
    }

    /// The avatar an id names: exact, case-sensitive, no trimming.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|avatar| avatar.key() == key)
    }

    /// Every accepted id, for a refusal's words.
    #[must_use]
    pub const fn accepted() -> &'static [&'static str] {
        &["scribe", "bone-artificer", "wisp", "tomb", "necromancer"]
    }
}

/// One harness's effective class and avatar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessDecoration {
    /// The class: trimmed, 1 to [`CLASS_MAX_SCALARS`] scalars, no control character.
    pub class: String,
    /// The avatar.
    pub avatar: Avatar,
}

impl HarnessDecoration {
    /// The shipped class and avatar of a harness: Claude Code `the Scribe`/`scribe`, opencode
    /// `the Bone Artificer`/`bone-artificer`, omp `the Wisp`/`wisp`.
    #[must_use]
    pub fn shipped(harness: HarnessKind) -> Self {
        let (class, avatar) = match harness {
            HarnessKind::ClaudeCode => ("the Scribe", Avatar::Scribe),
            HarnessKind::Opencode => ("the Bone Artificer", Avatar::BoneArtificer),
            HarnessKind::Omp => ("the Wisp", Avatar::Wisp),
        };
        Self {
            class: class.to_owned(),
            avatar,
        }
    }
}

/// The effective decoration of all three harnesses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decorations {
    /// Claude Code (`cc`).
    pub cc: HarnessDecoration,
    /// opencode (`oc`).
    pub oc: HarnessDecoration,
    /// omp (`om`).
    pub om: HarnessDecoration,
}

impl Decorations {
    /// Every harness at its shipped decoration.
    #[must_use]
    pub fn shipped() -> Self {
        Self {
            cc: HarnessDecoration::shipped(HarnessKind::ClaudeCode),
            oc: HarnessDecoration::shipped(HarnessKind::Opencode),
            om: HarnessDecoration::shipped(HarnessKind::Omp),
        }
    }

    /// The decoration of one harness.
    #[must_use]
    pub const fn get(&self, harness: HarnessKind) -> &HarnessDecoration {
        match harness {
            HarnessKind::ClaudeCode => &self.cc,
            HarnessKind::Opencode => &self.oc,
            HarnessKind::Omp => &self.om,
        }
    }

    /// The decoration of one harness, mutably.
    pub const fn get_mut(&mut self, harness: HarnessKind) -> &mut HarnessDecoration {
        match harness {
            HarnessKind::ClaudeCode => &mut self.cc,
            HarnessKind::Opencode => &mut self.oc,
            HarnessKind::Omp => &mut self.om,
        }
    }
}

impl Default for Decorations {
    fn default() -> Self {
        Self::shipped()
    }
}

/// Why a class did not take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassRefusal {
    /// It trims to nothing.
    Empty,
    /// It holds more than [`CLASS_MAX_SCALARS`] scalars after trimming.
    TooLong {
        /// The scalar count after trimming.
        scalars: usize,
    },
    /// It holds a `char::is_control` character after trimming.
    Control,
}

impl ClassRefusal {
    /// The reason a customization note and doctor print.
    #[must_use]
    pub fn reason(self) -> String {
        match self {
            Self::Empty => "empty after trimming whitespace".to_owned(),
            Self::TooLong { scalars } => {
                format!("{scalars} characters; at most {CLASS_MAX_SCALARS}")
            }
            Self::Control => "contains a control character".to_owned(),
        }
    }
}

/// The effective class of `raw`: `raw.trim()` (Unicode `White_Space`) when non-empty, at most
/// [`CLASS_MAX_SCALARS`] scalars and free of `char::is_control` characters.
///
/// # Errors
///
/// The [`ClassRefusal`] that says why `raw` does not take.
pub fn class_of(raw: &str) -> Result<String, ClassRefusal> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ClassRefusal::Empty);
    }
    let scalars = trimmed.chars().count();
    if scalars > CLASS_MAX_SCALARS {
        return Err(ClassRefusal::TooLong { scalars });
    }
    if trimmed.chars().any(char::is_control) {
        return Err(ClassRefusal::Control);
    }
    Ok(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{Avatar, CLASS_MAX_SCALARS, ClassRefusal, Decorations, class_of};
    use agentlemancer_core::domain::HarnessKind;

    #[test]
    fn a_class_is_trimmed_and_bounded_in_scalars_not_bytes() {
        assert_eq!(class_of("  the Scribe \t"), Ok("the Scribe".to_owned()));
        assert_eq!(class_of(" \u{3000} "), Err(ClassRefusal::Empty));
        let sixty_four = "é".repeat(CLASS_MAX_SCALARS);
        assert_eq!(class_of(&sixty_four), Ok(sixty_four.clone()));
        assert_eq!(
            class_of(&format!("{sixty_four}é")),
            Err(ClassRefusal::TooLong { scalars: 65 })
        );
        assert_eq!(class_of("a\u{7}b"), Err(ClassRefusal::Control));
        assert_eq!(class_of("a\nb"), Err(ClassRefusal::Control));
        // A format character is not a control character: valid, printed inert elsewhere.
        assert!(class_of("a\u{202e}b").is_ok());
    }

    #[test]
    fn an_avatar_id_is_exact() {
        for avatar in Avatar::ALL {
            assert_eq!(Avatar::from_key(avatar.key()), Some(avatar));
        }
        assert_eq!(Avatar::from_key("Scribe"), None);
        assert_eq!(Avatar::from_key(" wisp"), None);
        assert_eq!(Avatar::from_key(""), None);
        assert_eq!(Avatar::accepted().len(), Avatar::ALL.len());
    }

    #[test]
    fn the_shipped_decorations_are_the_briefs_table() {
        let shipped = Decorations::shipped();
        assert_eq!(shipped.get(HarnessKind::ClaudeCode).class, "the Scribe");
        assert_eq!(
            shipped.get(HarnessKind::Opencode).avatar,
            Avatar::BoneArtificer
        );
        assert_eq!(shipped.get(HarnessKind::Omp).class, "the Wisp");
    }
}

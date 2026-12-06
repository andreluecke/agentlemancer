//! Where a new worktree goes (`ADR-0042`, rulings L13 and L16): the `[worktrees] path` template
//! and the slug a branch name becomes in it. Pure: the shell supplies the main checkout and
//! `$HOME`, and creates nothing.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// `[worktrees] path` when the key is unset (L16).
pub const DEFAULT_TEMPLATE: &str = "{parent}/{repo}-{slug}";

/// A branch name made into one folder name: never empty, never `.` or `..`, never holding `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slug(String);

impl Slug {
    /// Every character that is not alphanumeric, `-`, `_` or `.` becomes `-`, runs of `-` become
    /// one, and leading and trailing `-` and `.` are removed: `fix/1234` → `fix-1234`. `None`
    /// when nothing is left (`+`, `..`).
    #[must_use]
    pub fn of(branch: &str) -> Option<Self> {
        let mut slug = String::with_capacity(branch.len());
        for ch in branch.chars() {
            let kept = if ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                ch
            } else {
                '-'
            };
            if kept == '-' && slug.ends_with('-') {
                continue;
            }
            slug.push(kept);
        }
        let trimmed = slug.trim_matches(|ch| ch == '-' || ch == '.');
        (!trimmed.is_empty()).then(|| Self(trimmed.to_owned()))
    }

    /// The folder name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What the first part of a template is anchored at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Anchor {
    /// A leading `/`.
    Root,
    /// A leading `~/`.
    Home,
    /// A leading `{parent}`: the folder holding the main checkout.
    Parent,
}

/// One piece of a later part.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    /// Literal text.
    Text(String),
    /// `{repo}`.
    Repo,
    /// `{slug}`.
    Slug,
}

/// A parsed, validated `[worktrees] path`: anchored at `/`, `~/` or `{parent}`, every later part
/// non-empty and never `.` or `..`, `{slug}` somewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathTemplate {
    raw: String,
    anchor: Anchor,
    parts: Vec<Vec<Piece>>,
}

/// Why a `[worktrees] path` is refused at startup.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{template:?}: {fault}")]
pub struct TemplateError {
    /// The template as written.
    pub template: String,
    /// What is wrong with it.
    pub fault: TemplateFault,
}

/// What is wrong with a template; each word names the fix.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateFault {
    /// No `{slug}`: every branch would get one folder.
    #[error("it has no `{{slug}}`, so two branches would share one folder")]
    NoSlug,
    /// A `{…}` that is not one of the three placeholders, as written.
    #[error(
        "`{0}` is not a placeholder; the placeholders are `{{parent}}`, `{{repo}}` and `{{slug}}`"
    )]
    UnknownPlaceholder(String),
    /// A `{` or `}` outside a placeholder.
    #[error("a `{{` or `}}` is not part of a placeholder")]
    Unmatched,
    /// The first part is not `/`, `~/` or `{parent}`.
    #[error("it must start with `/`, `~/` or `{{parent}}`")]
    NotAnchored,
    /// `{parent}` somewhere other than the whole first part.
    #[error("`{{parent}}` may only be the whole first part")]
    ParentNotFirst,
    /// A `.` or `..` part.
    #[error("a `.` or `..` part could leave the folder it names")]
    DotPart,
    /// An empty part: `//` or a trailing `/`.
    #[error("it has an empty part (`//`, or a trailing `/`)")]
    EmptyPart,
}

/// Why a valid template could not be expanded for one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpandRefusal {
    /// `{parent}` (or `{repo}`) of a main checkout that has none (`/`).
    NoParent {
        /// The main checkout.
        main_checkout: PathBuf,
    },
    /// A leading `~/` with no `$HOME`.
    HomeUnknown,
    /// The expansion is not absolute or holds a `.`/`..` component.
    Escapes {
        /// The expansion.
        path: PathBuf,
    },
}

impl PathTemplate {
    /// Parses and validates `raw` (`ADR-0042`'s rules).
    ///
    /// # Errors
    ///
    /// [`TemplateError`] naming the first fault found, `NoSlug` last.
    pub fn parse(raw: &str) -> Result<Self, TemplateError> {
        let refuse = |fault| TemplateError {
            template: raw.to_owned(),
            fault,
        };
        if raw.is_empty() {
            return Err(refuse(TemplateFault::NotAnchored));
        }
        let mut split = raw.split('/');
        let anchor = match split.next() {
            Some("") => Anchor::Root,
            Some("~") => Anchor::Home,
            Some("{parent}") => Anchor::Parent,
            Some(first) if first.contains("{parent}") => {
                return Err(refuse(TemplateFault::ParentNotFirst));
            }
            Some(_) | None => return Err(refuse(TemplateFault::NotAnchored)),
        };
        let mut parts = Vec::new();
        for part in split {
            if part.is_empty() {
                return Err(refuse(TemplateFault::EmptyPart));
            }
            if part == "." || part == ".." {
                return Err(refuse(TemplateFault::DotPart));
            }
            parts.push(pieces(part).map_err(refuse)?);
        }
        let has_slug = parts
            .iter()
            .flatten()
            .any(|piece| matches!(piece, Piece::Slug));
        if !has_slug {
            return Err(refuse(TemplateFault::NoSlug));
        }
        Ok(Self {
            raw: raw.to_owned(),
            anchor,
            parts,
        })
    }

    /// [`DEFAULT_TEMPLATE`], parsed.
    #[must_use]
    pub fn default_template() -> Self {
        Self {
            raw: DEFAULT_TEMPLATE.to_owned(),
            anchor: Anchor::Parent,
            parts: vec![vec![Piece::Repo, Piece::Text("-".to_owned()), Piece::Slug]],
        }
    }

    /// The template as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// The folder for `slug` in the project whose main checkout is `main_checkout`: `{parent}`
    /// its parent, `{repo}` its folder name (bytes kept), `~` `home`. Each part is one component.
    ///
    /// # Errors
    ///
    /// [`ExpandRefusal`]: no parent (or folder name), no home, or a result that is not
    /// absolute or holds a `.`/`..` component (defence in depth: `parse` and [`Slug::of`]
    /// already exclude it).
    pub fn expand(
        &self,
        main_checkout: &Path,
        slug: &Slug,
        home: Option<&Path>,
    ) -> Result<PathBuf, ExpandRefusal> {
        let no_parent = || ExpandRefusal::NoParent {
            main_checkout: main_checkout.to_path_buf(),
        };
        let mut path = match self.anchor {
            Anchor::Root => PathBuf::from("/"),
            Anchor::Home => home.ok_or(ExpandRefusal::HomeUnknown)?.to_path_buf(),
            Anchor::Parent => main_checkout.parent().ok_or_else(no_parent)?.to_path_buf(),
        };
        for part in &self.parts {
            let mut component = OsString::new();
            for piece in part {
                match piece {
                    Piece::Text(text) => component.push(text),
                    Piece::Repo => component.push(main_checkout.file_name().ok_or_else(no_parent)?),
                    Piece::Slug => component.push(slug.as_str()),
                }
            }
            path.push(component);
        }
        let escapes = !path.is_absolute()
            || path
                .components()
                .any(|component| matches!(component, Component::CurDir | Component::ParentDir));
        if escapes {
            return Err(ExpandRefusal::Escapes { path });
        }
        Ok(path)
    }
}

/// One later part's text and placeholders.
fn pieces(part: &str) -> Result<Vec<Piece>, TemplateFault> {
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut rest = part;
    while let Some(ch) = rest.chars().next() {
        match ch {
            '{' => {
                let close = rest.find('}').ok_or(TemplateFault::Unmatched)?;
                let placeholder = &rest[..=close];
                if placeholder[1..].contains('{') {
                    return Err(TemplateFault::Unmatched);
                }
                let piece = match placeholder {
                    "{repo}" => Piece::Repo,
                    "{slug}" => Piece::Slug,
                    "{parent}" => return Err(TemplateFault::ParentNotFirst),
                    other => return Err(TemplateFault::UnknownPlaceholder(other.to_owned())),
                };
                if !text.is_empty() {
                    pieces.push(Piece::Text(std::mem::take(&mut text)));
                }
                pieces.push(piece);
                rest = &rest[close + 1..];
            }
            '}' => return Err(TemplateFault::Unmatched),
            other => {
                text.push(other);
                rest = &rest[other.len_utf8()..];
            }
        }
    }
    if !text.is_empty() {
        pieces.push(Piece::Text(text));
    }
    Ok(pieces)
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_TEMPLATE, ExpandRefusal, PathTemplate, Slug, TemplateFault};
    use std::path::{Path, PathBuf};

    fn slug(branch: &str) -> Slug {
        Slug::of(branch).unwrap_or_else(|| panic!("{branch:?} must slug"))
    }

    fn template(raw: &str) -> PathTemplate {
        PathTemplate::parse(raw).unwrap_or_else(|error| panic!("{raw:?} must parse: {error}"))
    }

    fn fault(raw: &str) -> TemplateFault {
        match PathTemplate::parse(raw) {
            Ok(parsed) => panic!("{raw:?} must be refused, parsed as {parsed:?}"),
            Err(error) => {
                assert_eq!(error.template, raw);
                error.fault
            }
        }
    }

    #[test]
    fn a_slug_keeps_letters_digits_dash_underscore_and_dot_and_maps_the_rest() {
        assert_eq!(slug("fix/1234").as_str(), "fix-1234");
        assert_eq!(slug("feat/ABC-12_x.y").as_str(), "feat-ABC-12_x.y");
        assert_eq!(slug("ö/x").as_str(), "ö-x");
        assert_eq!(slug("a//b--c").as_str(), "a-b-c", "runs collapse");
        assert_eq!(slug("-.x.-").as_str(), "x", "edges trimmed");
        assert_eq!(slug("a..b").as_str(), "a..b", "an inner `..` is one name");
        assert_eq!(slug("Fix").as_str(), "Fix", "never lower-cased");
    }

    #[test]
    fn a_slug_that_leaves_nothing_is_none() {
        for branch in ["", "+", "..", ".", "/", "-", "+/+", "\u{1b}"] {
            assert_eq!(Slug::of(branch), None, "{branch:?}");
        }
    }

    #[test]
    fn the_default_template_is_what_parsing_it_gives() {
        assert_eq!(PathTemplate::default_template(), template(DEFAULT_TEMPLATE));
        assert_eq!(PathTemplate::default_template().as_str(), DEFAULT_TEMPLATE);
    }

    #[test]
    fn every_fault_is_named() {
        assert_eq!(fault("{parent}/{repo}-wt"), TemplateFault::NoSlug);
        assert_eq!(fault("~"), TemplateFault::NoSlug);
        assert_eq!(
            fault("{parent}/{branch}"),
            TemplateFault::UnknownPlaceholder("{branch}".to_owned())
        );
        assert_eq!(fault("{parent}/{slug"), TemplateFault::Unmatched);
        assert_eq!(fault("{parent}/slug}"), TemplateFault::Unmatched);
        assert_eq!(fault("{parent}/{a{slug}"), TemplateFault::Unmatched);
        assert_eq!(fault("wt/{slug}"), TemplateFault::NotAnchored);
        assert_eq!(fault("~x/{slug}"), TemplateFault::NotAnchored);
        assert_eq!(fault(""), TemplateFault::NotAnchored);
        assert_eq!(fault("/{parent}/{slug}"), TemplateFault::ParentNotFirst);
        assert_eq!(fault("{parent}x/{slug}"), TemplateFault::ParentNotFirst);
        assert_eq!(fault("{parent}/../{slug}"), TemplateFault::DotPart);
        assert_eq!(fault("~/./{slug}"), TemplateFault::DotPart);
        assert_eq!(fault("{parent}//{slug}"), TemplateFault::EmptyPart);
        assert_eq!(fault("{parent}/{slug}/"), TemplateFault::EmptyPart);
        assert_eq!(fault("/"), TemplateFault::EmptyPart);
    }

    #[test]
    fn a_fault_reads_as_the_template_and_its_words() {
        let Err(error) = PathTemplate::parse("{parent}/{repo}-wt") else {
            panic!("must be refused");
        };
        assert_eq!(
            error.to_string(),
            "\"{parent}/{repo}-wt\": it has no `{slug}`, so two branches would share one folder"
        );
        assert_eq!(
            TemplateFault::UnknownPlaceholder("{x}".to_owned()).to_string(),
            "`{x}` is not a placeholder; the placeholders are `{parent}`, `{repo}` and `{slug}`"
        );
    }

    #[test]
    fn the_default_places_the_slug_beside_the_main_checkout() {
        let path = PathTemplate::default_template().expand(
            Path::new("/src/repo"),
            &slug("fix/1234"),
            None,
        );
        assert_eq!(path, Ok(PathBuf::from("/src/repo-fix-1234")));
    }

    #[test]
    fn a_home_template_expands_under_home_and_a_mid_path_tilde_is_literal() {
        let home = Path::new("/home/u");
        assert_eq!(
            template("~/wt/{repo}/{slug}").expand(Path::new("/src/repo"), &slug("b"), Some(home)),
            Ok(PathBuf::from("/home/u/wt/repo/b"))
        );
        assert_eq!(
            template("/wt/~/{slug}").expand(Path::new("/src/repo"), &slug("b"), Some(home)),
            Ok(PathBuf::from("/wt/~/b"))
        );
    }

    #[test]
    fn each_expansion_refusal() {
        assert_eq!(
            template("~/{slug}").expand(Path::new("/src/repo"), &slug("b"), None),
            Err(ExpandRefusal::HomeUnknown)
        );
        assert_eq!(
            PathTemplate::default_template().expand(Path::new("/"), &slug("b"), None),
            Err(ExpandRefusal::NoParent {
                main_checkout: PathBuf::from("/")
            })
        );
        assert_eq!(
            template("~/{slug}").expand(Path::new("/r"), &slug("b"), Some(Path::new("/h/../x"))),
            Err(ExpandRefusal::Escapes {
                path: PathBuf::from("/h/../x/b")
            })
        );
        assert_eq!(
            template("~/{slug}").expand(Path::new("/r"), &slug("b"), Some(Path::new("rel"))),
            Err(ExpandRefusal::Escapes {
                path: PathBuf::from("rel/b")
            })
        );
    }

    #[test]
    fn a_non_utf8_repository_name_is_kept_byte_for_byte() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;
        let main = Path::new("/src").join(OsStr::from_bytes(b"r\xffo"));
        let Ok(path) = PathTemplate::default_template().expand(&main, &slug("b"), None) else {
            panic!("a non-UTF-8 folder name must expand");
        };
        assert_eq!(path.as_os_str().as_bytes(), b"/src/r\xffo-b");
    }
}

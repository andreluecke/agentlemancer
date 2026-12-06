//! Creating a worktree (`ADR-0042`, rulings L11 and L15): how a branch name is read into a plan,
//! where the plan's worktree goes, and why one is refused. Pure: the facts are read by the shell
//! (`agentlemancer_system::worktree_probe`) and the write is the [`crate::ports::WorktreeCreator`]
//! port's.
//!
//! Every refusal here is decided before the write; [`CreateRefusal`] is never produced after it.

use std::path::{Path, PathBuf};

use crate::domain::InertText;
use crate::git_facts::{BaseBranch, BranchName, Oid, RemoteName};
use crate::worktree_path::{ExpandRefusal, PathTemplate, Slug};

/// What the operator asked of the branch (L15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartPoint {
    /// Existing branch wins: local, then remote-tracking, else new from the base.
    Reading,
    /// `--new`: a new branch from the base; an existing local or remote-tracking one refuses.
    New,
    /// `--from <ref>`: a new branch at `<ref>` (implies `--new`), as typed.
    From(String),
}

/// What one `for-each-ref` (and, for `--from`, one `rev-parse`) said about the name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameFacts {
    /// `refs/heads/<name>` exists.
    pub local: bool,
    /// Every configured remote `r` (its whole name, which may hold a `/`) with
    /// `refs/remotes/<r>/<name>`, sorted, `HEAD` symrefs excluded.
    pub remotes: Vec<RemoteName>,
    /// The project's base over the same rows (`ADR-0032`).
    pub base: Option<BaseBranch>,
    /// The commit `--from`'s ref names; `None` when not asked or when git said it names none.
    pub from_commit: Option<Oid>,
}

/// How the branch is obtained; the output names which (L15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchPlan {
    /// A local branch of that name, checked out.
    CheckOutLocal {
        /// The branch.
        branch: BranchName,
    },
    /// `<remote>/<name>` from the last fetch, as a new local branch tracking it.
    TrackRemote {
        /// The new local branch.
        branch: BranchName,
        /// The remote whose remote-tracking branch it tracks.
        remote: RemoteName,
    },
    /// A new branch at the base's sampled tip.
    NewFromBase {
        /// The new branch.
        branch: BranchName,
        /// The base, with the tip it was read at.
        base: BaseBranch,
    },
    /// A new branch at the commit `--from` named.
    NewFrom {
        /// The new branch.
        branch: BranchName,
        /// `--from`'s value as typed.
        typed: String,
        /// The commit it named when read.
        commit: Oid,
    },
}

impl BranchPlan {
    /// The branch the new worktree is on.
    #[must_use]
    pub const fn branch(&self) -> &BranchName {
        match self {
            Self::CheckOutLocal { branch }
            | Self::TrackRemote { branch, .. }
            | Self::NewFromBase { branch, .. }
            | Self::NewFrom { branch, .. } => branch,
        }
    }

    /// Whether the write creates the branch (every plan but [`Self::CheckOutLocal`]).
    #[must_use]
    pub const fn creates_branch(&self) -> bool {
        match self {
            Self::CheckOutLocal { .. } => false,
            Self::TrackRemote { .. } | Self::NewFromBase { .. } | Self::NewFrom { .. } => true,
        }
    }
}

/// Which flag asked for a new branch, for the refusal's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskedNew {
    /// `--new`.
    New,
    /// `--from <ref>`.
    From,
}

/// Why a worktree is not created. Every variant carries every value its sentence interpolates:
/// [`CreateRefusal::sentence`] takes no context, so every surface renders one refusal identically.
/// No variant is ever produced after the write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateRefusal {
    /// The name is empty.
    EmptyName,
    /// git's `check-ref-format --branch` refused `name`.
    NotABranchName {
        /// The name as typed.
        name: String,
    },
    /// [`Slug::of`] left nothing of `name`.
    EmptySlug {
        /// The name as typed.
        name: String,
    },
    /// `--new`/`--from` and the branch exists `local`ly and/or on `remotes`.
    Exists {
        /// The branch.
        branch: BranchName,
        /// It exists locally.
        local: bool,
        /// The remotes with a remote-tracking branch of that name, sorted.
        remotes: Vec<RemoteName>,
        /// Which flag asked for a new one.
        asked: AskedNew,
    },
    /// `--from`'s ref, as typed, names no commit.
    InvalidFrom {
        /// The ref as typed.
        typed: String,
    },
    /// No base to start `branch` from.
    NoBase {
        /// The branch.
        branch: BranchName,
    },
    /// `branch` is not local and is on two or more `remotes` (sorted).
    SeveralRemotes {
        /// The branch.
        branch: BranchName,
        /// The remotes, sorted.
        remotes: Vec<RemoteName>,
    },
    /// `target` exists; `branch` is the one it was for.
    TargetExists {
        /// The path the template gave.
        target: PathBuf,
        /// The branch.
        branch: BranchName,
    },
    /// The template could not be expanded.
    Template(ExpandRefusal),
}

/// A foreign value, minted inert at its interpolation.
fn inert(value: &str) -> InertText {
    InertText::from_untrusted(value)
}

/// A path, lossy first, then inert.
fn inert_path(path: &Path) -> InertText {
    InertText::from_untrusted(&path.to_string_lossy())
}

impl CreateRefusal {
    /// The refusal's one sentence, every foreign value minted inert at its interpolation.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Self::EmptyName => "the branch name is empty — name the branch the worktree is for; \
                                nothing was created"
                .to_owned(),
            Self::NotABranchName { name } => format!(
                "\"{}\" is not a valid branch name (git check-ref-format refused it) — nothing \
                 was created",
                inert(name).as_str()
            ),
            Self::EmptySlug { name } => format!(
                "the branch name \"{}\" leaves no folder name once slugged (letters, digits, \
                 \"-\", \"_\" and \".\" are kept) — nothing was created",
                inert(name).as_str()
            ),
            Self::Exists {
                branch,
                local,
                remotes,
                asked,
            } => {
                let b = inert(branch.as_str());
                let on_remotes = remotes
                    .iter()
                    .map(|remote| format!("{}/{}", inert(remote.as_str()).as_str(), b.as_str()))
                    .collect::<Vec<_>>()
                    .join(", ");
                let place = match (*local, on_remotes.is_empty()) {
                    (true, true) => "locally".to_owned(),
                    (true, false) => format!("locally and as {on_remotes}"),
                    (false, _) => format!("as {on_remotes}"),
                };
                let flag = match asked {
                    AskedNew::New => "`--new`",
                    AskedNew::From => "`--from`",
                };
                format!(
                    "the branch \"{}\" already exists ({place}), and {flag} asks for a new one — \
                     run without {flag} to check it out; nothing was created",
                    b.as_str()
                )
            }
            Self::InvalidFrom { typed } => format!(
                "\"{}\" does not name a commit in this repository — nothing was created",
                inert(typed).as_str()
            ),
            Self::NoBase { branch } => format!(
                "the project has no base branch (origin/HEAD's target, main or master) to start \
                 \"{}\" from — pass --from <ref>; nothing was created",
                inert(branch.as_str()).as_str()
            ),
            Self::SeveralRemotes { branch, remotes } => {
                let b = inert(branch.as_str());
                let listed = remotes
                    .iter()
                    .map(|remote| format!("{}/{}", inert(remote.as_str()).as_str(), b.as_str()))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "the branch \"{}\" is not local and exists on several remotes ({listed}) — \
                     nothing was created; check out the one you mean with git",
                    b.as_str()
                )
            }
            Self::TargetExists { target, branch } => format!(
                "{} already exists — [worktrees] path puts the branch \"{}\" there; nothing was \
                 created",
                inert_path(target).as_str(),
                inert(branch.as_str()).as_str()
            ),
            Self::Template(ExpandRefusal::NoParent { main_checkout }) => format!(
                "the main checkout {} has no parent folder for `{{parent}}` — nothing was created",
                inert_path(main_checkout).as_str()
            ),
            Self::Template(ExpandRefusal::HomeUnknown) => {
                "[worktrees] path starts with ~/, but $HOME is not set — nothing was created"
                    .to_owned()
            }
            Self::Template(ExpandRefusal::Escapes { path }) => format!(
                "[worktrees] path expands to {}, which leaves the folder it names — nothing was \
                 created",
                inert_path(path).as_str()
            ),
        }
    }
}

impl std::fmt::Display for CreateRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.sentence())
    }
}

impl std::error::Error for CreateRefusal {}

/// Reads `name` into a plan (L15), top to bottom: `Reading` checks out a local branch, else
/// tracks the one remote that has it, else starts from the base; `--new`/`--from` refuse any
/// existing branch, then start from the base or the commit `--from` named.
///
/// # Errors
///
/// [`CreateRefusal::Exists`], [`CreateRefusal::InvalidFrom`], [`CreateRefusal::NoBase`] or
/// [`CreateRefusal::SeveralRemotes`]. With `--from` naming no commit and the branch existing,
/// `Exists` is the refusal.
pub fn read_name(
    name: &BranchName,
    start: &StartPoint,
    facts: &NameFacts,
) -> Result<BranchPlan, CreateRefusal> {
    let branch = name.clone();
    let from_base = |branch: BranchName| match &facts.base {
        Some(base) => Ok(BranchPlan::NewFromBase {
            branch,
            base: base.clone(),
        }),
        None => Err(CreateRefusal::NoBase { branch }),
    };
    let asked = match start {
        StartPoint::Reading => {
            if facts.local {
                return Ok(BranchPlan::CheckOutLocal { branch });
            }
            return match facts.remotes.as_slice() {
                [] => from_base(branch),
                [remote] => Ok(BranchPlan::TrackRemote {
                    branch,
                    remote: remote.clone(),
                }),
                [_, _, ..] => Err(CreateRefusal::SeveralRemotes {
                    branch,
                    remotes: facts.remotes.clone(),
                }),
            };
        }
        StartPoint::New => AskedNew::New,
        StartPoint::From(_) => AskedNew::From,
    };
    if facts.local || !facts.remotes.is_empty() {
        return Err(CreateRefusal::Exists {
            branch,
            local: facts.local,
            remotes: facts.remotes.clone(),
            asked,
        });
    }
    match start {
        StartPoint::From(typed) => match &facts.from_commit {
            Some(commit) => Ok(BranchPlan::NewFrom {
                branch,
                typed: typed.clone(),
                commit: commit.clone(),
            }),
            None => Err(CreateRefusal::InvalidFrom {
                typed: typed.clone(),
            }),
        },
        StartPoint::New | StartPoint::Reading => from_base(branch),
    }
}

/// One worktree creation, minted only by [`plan_creation`]: the target is a template expansion,
/// never a path a caller typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeCreation {
    root: PathBuf,
    target: PathBuf,
    plan: BranchPlan,
}

impl WorktreeCreation {
    /// The main checkout git runs in (`-C`).
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folder git creates.
    #[must_use]
    pub fn target(&self) -> &Path {
        &self.target
    }

    /// How the branch is obtained.
    #[must_use]
    pub const fn plan(&self) -> &BranchPlan {
        &self.plan
    }
}

/// The creation of `plan`'s worktree in the project whose main checkout is `root`, at
/// `template`'s expansion for `slug`.
///
/// # Errors
///
/// [`CreateRefusal::Template`] when the template cannot be expanded.
pub fn plan_creation(
    root: &Path,
    plan: BranchPlan,
    template: &PathTemplate,
    slug: &Slug,
    home: Option<&Path>,
) -> Result<WorktreeCreation, CreateRefusal> {
    let target = template
        .expand(root, slug, home)
        .map_err(CreateRefusal::Template)?;
    Ok(WorktreeCreation {
        root: root.to_path_buf(),
        target,
        plan,
    })
}

/// What git did, raw: the shell classifies it, re-reading the world when it is not a clean exit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRun {
    /// The exit code; `None` for a signal.
    pub status: Option<i32>,
    /// git's stdout.
    pub stdout: Vec<u8>,
    /// git's stderr (a hook's output included).
    pub stderr: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::{
        AskedNew, BranchPlan, CreateRefusal, NameFacts, StartPoint, plan_creation, read_name,
    };
    use crate::git_facts::{BaseBranch, BaseSource, BranchName, Oid, RemoteName};
    use crate::worktree_path::{ExpandRefusal, PathTemplate, Slug};
    use std::path::{Path, PathBuf};

    const TIP: &str = "1111111111111111111111111111111111111111";
    const FROM: &str = "2222222222222222222222222222222222222222";

    fn oid(text: &str) -> Oid {
        Oid::parse(text).unwrap_or_else(|| panic!("{text} is a full id"))
    }

    fn b() -> BranchName {
        BranchName::new("b".to_owned())
    }

    fn remote(name: &str) -> RemoteName {
        RemoteName::new(name.to_owned())
    }

    fn base() -> BaseBranch {
        BaseBranch {
            name: BranchName::new("main".to_owned()),
            tip: oid(TIP),
            source: BaseSource::Main,
        }
    }

    fn facts(local: bool, remotes: &[&str], with_base: bool, from: bool) -> NameFacts {
        NameFacts {
            local,
            remotes: remotes.iter().map(|name| remote(name)).collect(),
            base: with_base.then(base),
            from_commit: from.then(|| oid(FROM)),
        }
    }

    fn from(typed: &str) -> StartPoint {
        StartPoint::From(typed.to_owned())
    }

    #[test]
    fn reading_a_local_branch_checks_it_out_whatever_the_remotes() {
        for remotes in [&[][..], &["origin"][..], &["a", "b"][..]] {
            assert_eq!(
                read_name(
                    &b(),
                    &StartPoint::Reading,
                    &facts(true, remotes, true, false)
                ),
                Ok(BranchPlan::CheckOutLocal { branch: b() })
            );
        }
    }

    #[test]
    fn reading_one_remote_tracks_it_and_several_refuse() {
        assert_eq!(
            read_name(
                &b(),
                &StartPoint::Reading,
                &facts(false, &["origin"], true, false)
            ),
            Ok(BranchPlan::TrackRemote {
                branch: b(),
                remote: remote("origin")
            })
        );
        assert_eq!(
            read_name(
                &b(),
                &StartPoint::Reading,
                &facts(false, &["a", "z"], true, false)
            ),
            Err(CreateRefusal::SeveralRemotes {
                branch: b(),
                remotes: vec![remote("a"), remote("z")]
            })
        );
    }

    #[test]
    fn reading_nothing_starts_from_the_base_or_refuses_without_one() {
        for start in [StartPoint::Reading, StartPoint::New] {
            assert_eq!(
                read_name(&b(), &start, &facts(false, &[], true, false)),
                Ok(BranchPlan::NewFromBase {
                    branch: b(),
                    base: base()
                })
            );
            assert_eq!(
                read_name(&b(), &start, &facts(false, &[], false, false)),
                Err(CreateRefusal::NoBase { branch: b() })
            );
        }
    }

    #[test]
    fn new_and_from_refuse_any_existing_branch_naming_where_and_which_flag() {
        for (start, asked) in [
            (StartPoint::New, AskedNew::New),
            (from("x"), AskedNew::From),
        ] {
            for (local, remotes) in [
                (true, &[][..]),
                (false, &["origin"][..]),
                (true, &["o"][..]),
            ] {
                assert_eq!(
                    read_name(&b(), &start, &facts(local, remotes, true, true)),
                    Err(CreateRefusal::Exists {
                        branch: b(),
                        local,
                        remotes: remotes.iter().map(|name| remote(name)).collect(),
                        asked
                    })
                );
            }
        }
    }

    #[test]
    fn from_starts_at_its_commit_and_a_ref_naming_none_refuses_after_the_branch_fact() {
        assert_eq!(
            read_name(&b(), &from("HEAD~1"), &facts(false, &[], false, true)),
            Ok(BranchPlan::NewFrom {
                branch: b(),
                typed: "HEAD~1".to_owned(),
                commit: oid(FROM)
            })
        );
        assert_eq!(
            read_name(&b(), &from("nope"), &facts(false, &[], true, false)),
            Err(CreateRefusal::InvalidFrom {
                typed: "nope".to_owned()
            })
        );
        assert!(matches!(
            read_name(&b(), &from("nope"), &facts(true, &[], true, false)),
            Err(CreateRefusal::Exists { .. })
        ));
    }

    #[test]
    fn only_a_checkout_creates_no_branch() {
        assert!(!BranchPlan::CheckOutLocal { branch: b() }.creates_branch());
        assert!(
            BranchPlan::TrackRemote {
                branch: b(),
                remote: remote("o")
            }
            .creates_branch()
        );
        assert!(
            BranchPlan::NewFromBase {
                branch: b(),
                base: base()
            }
            .creates_branch()
        );
    }

    #[test]
    fn every_sentence_says_nothing_was_created_and_names_its_values() {
        let cases = [
            (CreateRefusal::EmptyName, "the branch name is empty"),
            (
                CreateRefusal::NotABranchName {
                    name: "a..b".to_owned(),
                },
                "\"a..b\" is not a valid branch name",
            ),
            (
                CreateRefusal::EmptySlug {
                    name: "+".to_owned(),
                },
                "the branch name \"+\" leaves no folder name once slugged",
            ),
            (
                CreateRefusal::Exists {
                    branch: b(),
                    local: true,
                    remotes: vec![remote("o"), remote("u")],
                    asked: AskedNew::New,
                },
                "the branch \"b\" already exists (locally and as o/b, u/b), and `--new` asks for \
                 a new one — run without `--new` to check it out",
            ),
            (
                CreateRefusal::Exists {
                    branch: b(),
                    local: false,
                    remotes: vec![remote("o")],
                    asked: AskedNew::From,
                },
                "already exists (as o/b), and `--from` asks",
            ),
            (
                CreateRefusal::Exists {
                    branch: b(),
                    local: true,
                    remotes: vec![],
                    asked: AskedNew::New,
                },
                "already exists (locally),",
            ),
            (
                CreateRefusal::InvalidFrom {
                    typed: "x".to_owned(),
                },
                "\"x\" does not name a commit in this repository",
            ),
            (
                CreateRefusal::NoBase { branch: b() },
                "to start \"b\" from — pass --from <ref>",
            ),
            (
                CreateRefusal::SeveralRemotes {
                    branch: b(),
                    remotes: vec![remote("a"), remote("z")],
                },
                "exists on several remotes (a/b, z/b)",
            ),
            (
                CreateRefusal::TargetExists {
                    target: PathBuf::from("/w/r-b"),
                    branch: b(),
                },
                "/w/r-b already exists — [worktrees] path puts the branch \"b\" there",
            ),
            (
                CreateRefusal::Template(ExpandRefusal::NoParent {
                    main_checkout: PathBuf::from("/"),
                }),
                "the main checkout / has no parent folder for `{parent}`",
            ),
            (
                CreateRefusal::Template(ExpandRefusal::HomeUnknown),
                "starts with ~/, but $HOME is not set",
            ),
            (
                CreateRefusal::Template(ExpandRefusal::Escapes {
                    path: PathBuf::from("/a/../b"),
                }),
                "expands to /a/../b, which leaves the folder it names",
            ),
        ];
        for (refusal, words) in cases {
            let sentence = refusal.sentence();
            assert!(sentence.contains(words), "{sentence:?} lacks {words:?}");
            assert!(sentence.contains("nothing was created"), "{sentence:?}");
            assert!(!sentence.contains('\n'), "one line: {sentence:?}");
            assert_eq!(refusal.to_string(), sentence);
        }
    }

    #[test]
    fn a_hostile_value_is_inert_in_every_sentence() {
        let hostile = "x\u{1b}[2J\ny";
        for refusal in [
            CreateRefusal::NotABranchName {
                name: hostile.to_owned(),
            },
            CreateRefusal::EmptySlug {
                name: hostile.to_owned(),
            },
            CreateRefusal::InvalidFrom {
                typed: hostile.to_owned(),
            },
            CreateRefusal::NoBase {
                branch: BranchName::new(hostile.to_owned()),
            },
            CreateRefusal::TargetExists {
                target: PathBuf::from(hostile),
                branch: BranchName::new(hostile.to_owned()),
            },
            CreateRefusal::SeveralRemotes {
                branch: BranchName::new(hostile.to_owned()),
                remotes: vec![remote(hostile), remote("o")],
            },
        ] {
            let sentence = refusal.sentence();
            assert!(!sentence.contains('\u{1b}'), "{sentence:?}");
            assert!(!sentence.contains('\n'), "{sentence:?}");
            assert!(sentence.contains("x<U+001B>[2J<U+000A>y"), "{sentence:?}");
        }
    }

    #[test]
    fn a_creation_is_the_template_expansion_and_carries_the_plan() {
        let plan = BranchPlan::CheckOutLocal { branch: b() };
        let slug = Slug::of("b").unwrap_or_else(|| panic!("b slugs"));
        let Ok(creation) = plan_creation(
            Path::new("/src/repo"),
            plan.clone(),
            &PathTemplate::default_template(),
            &slug,
            None,
        ) else {
            panic!("the default expands");
        };
        assert_eq!(creation.root(), Path::new("/src/repo"));
        assert_eq!(creation.target(), Path::new("/src/repo-b"));
        assert_eq!(creation.plan(), &plan);

        let home_only = PathTemplate::parse("~/{slug}").unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            plan_creation(Path::new("/src/repo"), plan, &home_only, &slug, None),
            Err(CreateRefusal::Template(ExpandRefusal::HomeUnknown))
        );
    }
}

//! The step engine's pure core (ADR-0057): which Step starts next with its fields filled and
//! checked, what each report means, and the account of what ran, failed, was skipped and was left
//! behind. Nothing here touches the world; the binary crate's coordinator carries the Steps out.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use super::SpellName;
use super::cast::CastContext;
use super::check::{Finding, Problem, ValueField, harness_kind, value_problems};
use super::definition::{
    Field, ResultKey, Segment, SpellDefinition, StepBody, StepId, StepIndex, StepKind, StepLayout,
};
use crate::domain::{HarnessKind, InertText, PaneId};
use crate::lexicon::{Term, Words};
use crate::ports::{
    FocusReading, PaneObservation, PaneThen, PromptJudge, SplitDirection, SplitPercent,
    SummonPrompt,
};
use crate::worktree_path::Slug;

/// The Spell's answers, definition and frozen context.
#[derive(Debug, Clone)]
pub struct AnsweredSpell {
    /// The definition the checker read.
    pub definition: SpellDefinition,
    /// One Answer per Input, in declaration order.
    pub answers: Vec<String>,
    /// What the cast froze at initiation.
    pub context: CastContext,
    /// The presentation, read once at start.
    pub words: Words,
}

/// The environment edit of one `run` child, beyond what the system adapter adds itself
/// (`AGENTLEMANCER_OUTPUT`, `PWD`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepEnvironment {
    /// Names removed from the inherited snapshot.
    pub remove: Vec<String>,
    /// Name prefixes removed from the inherited snapshot.
    pub remove_prefixes: Vec<String>,
    /// Names set.
    pub set: Vec<(String, OsString)>,
}

/// A `run` Step, ready to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStart {
    /// The zsh source.
    pub command: String,
    /// The working folder.
    pub cwd: PathBuf,
    /// The environment edit.
    pub environment: StepEnvironment,
    /// The Result keys the command may write.
    pub outputs: Vec<ResultKey>,
}

/// A `worktree.add` Step, ready to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeStart {
    /// The branch name, filled in.
    pub name: String,
    /// The repository (or its main checkout) the worktree is made in.
    pub project: PathBuf,
}

/// Where a new pane opens, the anchor's pane read from its Step's published `pane` Result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutStart {
    /// A new tab.
    Tab,
    /// A new window.
    Window,
    /// A split beside an earlier Step's pane.
    Split {
        /// The anchor's pane.
        anchor: PaneId,
        /// The Step that opened it.
        anchor_step: StepId,
        /// Which side.
        direction: SplitDirection,
        /// The new pane's share; `None` is half.
        percent: Option<SplitPercent>,
    },
}

/// A new tab's or window's title: the filled `title`, or the default the Step thread resolves
/// (`ψ <short>` in a worktree, else the Spell's name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TitleStart {
    /// The filled `title`.
    Explicit(String),
    /// The Spell's authored name, used when no worktree names the tab.
    Default {
        /// The authored `name`.
        spell: SpellName,
    },
    /// No title is set: a split keeps its anchor's tab.
    None,
}

/// A `summon` Step, ready to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummonStart {
    /// The Harness to Summon.
    pub harness: HarnessKind,
    /// The agent's folder.
    pub folder: PathBuf,
    /// Where it opens; `None` lands as Summon lands.
    pub layout: Option<LayoutStart>,
    /// The tab's title.
    pub title: TitleStart,
    /// The agent's first message, already judged for this Harness.
    pub prompt: Option<SummonPrompt>,
}

/// A `pane` Step, ready to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneStart {
    /// The Hosted command, literal zsh source.
    pub command: String,
    /// The pane's folder.
    pub cwd: PathBuf,
    /// The environment edit of the spawning process (no `AGENTLEMANCER_OUTPUT`).
    pub environment: StepEnvironment,
    /// Where it opens.
    pub layout: LayoutStart,
    /// The tab's title.
    pub title: TitleStart,
    /// What the pane does after its command.
    pub then: PaneThen,
}

/// What a Step does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepStart {
    /// A `run`.
    Run(RunStart),
    /// A `worktree.add`.
    WorktreeAdd(WorktreeStart),
    /// A `summon`.
    Summon(SummonStart),
    /// A `pane`.
    Pane(PaneStart),
}

/// What the coordinator does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextStep {
    /// A Step is in flight: nothing to start.
    Waiting,
    /// Step `index`'s fields could not be filled and checked from the Results (T6): the shell
    /// settles it as [`StepReport::Refused`] and asks again.
    Refused {
        /// Which Step.
        index: StepIndex,
        /// The complete located Finding, with where the value came from.
        reason: String,
    },
    /// Start this Step.
    Start {
        /// Its position.
        index: StepIndex,
        /// How many Steps the Spell has.
        of: usize,
        /// What to do.
        start: StepStart,
    },
    /// The Spell's Steps all ran: bring `target` to the front, then call
    /// [`StepsRun::focused`] with what was read back.
    Focus {
        /// The one pane the finished Spell focuses.
        target: FinalFocus,
    },
    /// A Step stopped the Spell having made things: read each one back now (read-only), then call
    /// [`StepsRun::observed`].
    Observe {
        /// What the Spell made.
        survivors: Vec<LeftoverKind>,
    },
    /// Everything is settled.
    Settled(StepsOutcome),
}

/// What a Step made, as it read it back; never a Result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeftoverKind {
    /// A worktree git listed.
    Worktree {
        /// Its folder.
        path: PathBuf,
        /// Its branch, when known.
        branch: Option<String>,
        /// A hook or checkout stopped partway.
        setup_incomplete: bool,
        /// The repository it belongs to.
        repository: PathBuf,
    },
    /// A folder that exists although git does not list it as a worktree.
    Folder {
        /// The folder.
        path: PathBuf,
        /// The repository the worktree was for.
        repository: PathBuf,
    },
    /// A branch.
    Branch {
        /// Its name.
        name: String,
        /// The repository.
        repository: PathBuf,
    },
    /// A pane.
    Pane {
        /// Its id.
        pane: PaneId,
        /// The Harness it runs.
        harness: HarnessKind,
        /// Its folder.
        folder: PathBuf,
    },
    /// A pane that runs a `pane` Step's command, no Harness.
    HostedPane {
        /// Its id.
        pane: PaneId,
        /// Its folder.
        folder: PathBuf,
    },
    /// A read-back that failed: what could not be learned.
    Unknown {
        /// What it was about.
        what: String,
        /// Why the read failed.
        why: String,
        /// What to check.
        check: String,
    },
}

/// What the survival observation found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// Reported by the Step, not yet looked at.
    Reported,
    /// Still there at settlement.
    Held,
    /// No longer there at settlement.
    Gone,
    /// The read failed.
    Unobserved {
        /// Why.
        why: String,
    },
}

/// One thing a Step made and where it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    /// What it is.
    pub what: LeftoverKind,
    /// Whether the world still holds it.
    pub standing: Standing,
}

fn inert(text: &str) -> String {
    InertText::from_untrusted(text).as_str().to_owned()
}

fn shown(path: &Path) -> String {
    inert(&path.to_string_lossy())
}

impl LeftoverKind {
    /// The thing, as a noun phrase.
    fn noun(&self) -> String {
        match self {
            Self::Worktree { path, .. } => format!("the worktree at {}", shown(path)),
            Self::Folder { path, .. } => format!("the folder at {}", shown(path)),
            Self::Branch { name, repository } => {
                format!("the branch \"{}\" in {}", inert(name), shown(repository))
            }
            Self::Pane { pane, .. } | Self::HostedPane { pane, .. } => {
                format!("pane {}", pane.as_u64())
            }
            Self::Unknown { what, .. } => inert(what),
        }
    }
}

impl Leftover {
    /// T14/T15: the transcript line for this standing.
    #[must_use]
    pub fn words(&self) -> String {
        match (&self.what, &self.standing) {
            (what, Standing::Gone) => format!(
                "gone: {} was no longer there when the {} settled",
                what.noun(),
                "Spell"
            ),
            (LeftoverKind::Unknown { what, why, check }, _) => format!(
                "left behind: {} is unknown — {}; {}",
                inert(what),
                inert(why),
                inert(check)
            ),
            (what, Standing::Unobserved { why }) => format!(
                "left behind: {} is unknown — {}; check it yourself",
                what.noun(),
                inert(why)
            ),
            (
                LeftoverKind::Worktree {
                    path,
                    branch,
                    setup_incomplete,
                    ..
                },
                _,
            ) => format!(
                "left behind: the worktree at {}{}{}",
                shown(path),
                branch.as_ref().map_or_else(String::new, |branch| format!(
                    " (branch \"{}\")",
                    inert(branch)
                )),
                if *setup_incomplete {
                    ", its setup may be incomplete"
                } else {
                    ""
                }
            ),
            (LeftoverKind::Folder { path, .. }, _) => format!(
                "left behind: the folder at {} (git does not list it as a worktree)",
                shown(path)
            ),
            (LeftoverKind::Branch { name, repository }, _) => format!(
                "left behind: the branch \"{}\" in {}",
                inert(name),
                shown(repository)
            ),
            (
                LeftoverKind::Pane {
                    pane,
                    harness,
                    folder,
                },
                _,
            ) => format!(
                "left behind: pane {} ({} in {})",
                pane.as_u64(),
                harness.display_name(),
                shown(folder)
            ),
            (LeftoverKind::HostedPane { pane, folder }, _) => format!(
                "left behind: pane {} (its command in {})",
                pane.as_u64(),
                shown(folder)
            ),
        }
    }

    fn is_held(&self) -> bool {
        matches!(self.standing, Standing::Held | Standing::Reported)
            && !matches!(self.what, LeftoverKind::Unknown { .. })
    }

    fn is_gone(&self) -> bool {
        matches!(self.standing, Standing::Gone)
    }
}

/// Where one Step stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    /// Not reached.
    Pending,
    /// In flight.
    Running,
    /// Ran.
    Ran,
    /// Failed.
    Failed,
    /// Stopped by `esc` or shutdown.
    Stopped,
    /// Ended with an outcome nobody could observe.
    Unknown,
    /// Never started.
    Skipped,
}

/// One Step's line in the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepEntry {
    /// Its position.
    pub index: StepIndex,
    /// Its kind.
    pub kind: StepKind,
    /// Its id.
    pub id: Option<StepId>,
    /// Where it stands.
    pub status: StepStatus,
    /// What it said (the line of a Step that ran, the reason of one that did not).
    pub said: Option<String>,
    /// It failed before it started (a pre-effect refusal).
    pub refused: bool,
}

/// How a Spell ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepsOutcome {
    /// Every Step ran.
    Finished {
        /// How many.
        steps: usize,
    },
    /// A Step failed.
    Failed {
        /// Which.
        at: StepIndex,
        /// Of how many.
        of: usize,
    },
    /// `esc` or shutdown stopped it.
    Stopped {
        /// Which.
        at: StepIndex,
        /// Of how many.
        of: usize,
    },
    /// A Step ended with an unobservable outcome.
    Unknown {
        /// Which.
        at: StepIndex,
        /// Of how many.
        of: usize,
    },
}

/// A Step's report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepReport {
    /// It ran.
    Ran {
        /// The Results it published.
        results: Vec<(ResultKey, String)>,
        /// Its line (T2).
        line: String,
        /// What it made, for the survival observation.
        made: Vec<LeftoverKind>,
    },
    /// Planning, a consumer check or a start refused it; nothing was attempted or made.
    Refused {
        /// The refusal's words.
        reason: String,
    },
    /// It failed.
    Failed {
        /// Why.
        reason: String,
        /// What it made anyway.
        made: Vec<LeftoverKind>,
    },
    /// It was stopped.
    Stopped {
        /// What stopped it, and what was read back.
        reason: String,
        /// What it made anyway.
        made: Vec<LeftoverKind>,
    },
    /// Its outcome could not be observed.
    Unknown {
        /// Why.
        reason: String,
        /// What it may have made.
        made: Vec<LeftoverKind>,
    },
}

/// The account of one cast, as the transcript, the footer and the history show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepsRecord {
    /// The authored name.
    pub name: SpellName,
    /// Every Step, in order.
    pub steps: Vec<StepEntry>,
    /// What the Spell made and where it stands.
    pub leftovers: Vec<Leftover>,
    /// How it ended, once it has.
    pub outcome: Option<StepsOutcome>,
    /// The Final focus a finished Spell applied, once it has.
    pub focus: Option<FocusRecord>,
    /// What a Spell that did not finish observed of each pane it opened (read-only).
    pub observed_focus: Vec<ObservedFocus>,
}

/// Why a pane is the Final focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusWhy {
    /// A Step wrote `focus = true`.
    Claimed,
    /// The last `summon` Step.
    LastAgent,
    /// The last `pane` Step (no agent was summoned).
    LastPane,
}

impl FocusWhy {
    fn words(self) -> &'static str {
        match self {
            Self::Claimed => "focus = true",
            Self::LastAgent => "the last agent",
            Self::LastPane => "the last pane",
        }
    }
}

/// The one pane a finished Spell focuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinalFocus {
    /// The pane.
    pub pane: PaneId,
    /// The Step that opened it.
    pub step: StepIndex,
    /// Why it is the one.
    pub why: FocusWhy,
}

/// How many read-backs a Final focus takes after an accepted activation (ADR-0057, A26).
pub const FOCUS_SAMPLES: u32 = 15;
/// The schedule's spacing: sample `k` (1-based) is due `(k − 1) × 100` ms after the activation returned.
pub const FOCUS_SAMPLE_INTERVAL_MILLIS: u64 = 100;
/// No sample *begins* more than this long after the activation returned. A start bound: each read keeps the adapter's
/// own deadline, so the whole is bounded by this plus two of those.
pub const FOCUS_START_BOUND_MILLIS: u64 = 4_000;

/// What one read-back — one `wezterm cli list` and one `wezterm cli list-clients` — shows of the Final focus's pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sample {
    /// Listed, its tab's active pane, and no client names another pane of its window.
    Shown,
    /// Listed, and not its tab's active pane; `active` is the one that is, if any.
    Hidden {
        /// The pane that is active in its tab.
        active: Option<PaneId>,
    },
    /// Listed and active, but a client names another pane **of the target's own window** focused.
    ClientElsewhere(PaneId),
    /// Not listed.
    Gone,
    /// The listing could not be read.
    Unreadable(String),
}

impl Sample {
    /// The reading a lone sample is (a refused activation takes one).
    #[must_use]
    pub fn reading(&self) -> Readback {
        match self {
            Self::Shown => Readback::Active,
            Self::Hidden { active } => Readback::Inactive { active: *active },
            Self::ClientElsewhere(other) => Readback::ClientElsewhere(*other),
            Self::Gone => Readback::Gone,
            Self::Unreadable(why) => Readback::Unreadable(why.clone()),
        }
    }
}

/// Classifies one read-back (ADR-0057). The client can only rule focus out *inside the target's window*: a
/// `Known(p)` naming another pane **listed in the target's own window** means the GUI shows another pane there — the
/// focus was lost. A pane of another window is the cross-window Final focus before the OS raises the target's window,
/// which the raise request exists to change, and every other client reading (none, no field, ambiguous, unreachable,
/// the target itself, an unlisted pane) rules nothing out.
#[must_use]
pub fn classify_sample(
    target: PaneId,
    listing: &Result<Vec<PaneObservation>, String>,
    client: &FocusReading,
) -> Sample {
    let panes = match listing {
        Err(why) => return Sample::Unreadable(why.clone()),
        Ok(panes) => panes,
    };
    let Some(found) = panes.iter().find(|pane| pane.pane == target) else {
        return Sample::Gone;
    };
    if !found.is_active {
        return Sample::Hidden {
            active: panes
                .iter()
                .find(|other| other.tab == found.tab && other.is_active)
                .map(|other| other.pane),
        };
    }
    if let FocusReading::Known(other) = client
        && *other != target
        && panes
            .iter()
            .any(|pane| pane.pane == *other && pane.window == found.window)
    {
        return Sample::ClientElsewhere(*other);
    }
    Sample::Shown
}

/// What the read-backs of a Final focus show of its pane, aggregated by [`readback_of`] (or one reading of a refused
/// activation's lone sample).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Readback {
    /// Listed, and its tab's active pane — in every one of [`FOCUS_SAMPLES`] read-backs, any client agreeing in the end.
    Active,
    /// Listed, and not its tab's active pane; `active` is the one that is, if any.
    Inactive {
        /// The pane that is active in its tab.
        active: Option<PaneId>,
    },
    /// No longer listed.
    Gone,
    /// The listing could not be read.
    Unreadable(String),
    /// A client names another pane of the target's own window focused (the reading of a refused activation's lone
    /// sample; [`readback_of`] never builds it).
    ClientElsewhere(PaneId),
    /// Listed and active for the first `held` of `of` read-backs and never again; `then` is what the last one showed.
    Lost {
        /// How many leading read-backs listed it active.
        held: u32,
        /// How many were taken.
        of: u32,
        /// The last read-back's reading.
        then: Box<Readback>,
    },
    /// Not listed active until read-back `from` (1-based) of `of`, listed active from there to the end.
    Late {
        /// The first read-back that listed it active.
        from: u32,
        /// How many were taken.
        of: u32,
    },
    /// Listed active in `shown` of `of` read-backs and changing between listed and not `changes` times.
    Flickered {
        /// How many read-backs listed it active.
        shown: u32,
        /// How many were taken.
        of: u32,
        /// The number of listed ↔ not-listed transitions.
        changes: u32,
    },
    /// Every read-back taken showed it, but fewer than [`FOCUS_SAMPLES`] were begun inside the start bound.
    Incomplete {
        /// How many were taken.
        taken: u32,
        /// How many were due.
        of: u32,
    },
    /// Listed, and its tab's active pane, in every read-back, but a client named `pane` — another pane of its window —
    /// focused from read-back `from` to the last.
    ClientStayed {
        /// The pane the client showed.
        pane: PaneId,
        /// The first read-back of that trailing run (1-based).
        from: u32,
        /// How many were taken.
        of: u32,
    },
    /// Listed, and its tab's active pane, in every read-back, and the client agreed in the last, but it named another
    /// pane of its window after it had agreed: `elsewhere` read-backs in all, changing `changes` times.
    ClientWavered {
        /// How many read-backs a client named another pane of its window in.
        elsewhere: u32,
        /// How many were taken.
        of: u32,
        /// The number of agree ↔ elsewhere transitions.
        changes: u32,
    },
    /// Some read-backs could not be read, and the rest are aggregated alone: an unreadable listing observed nothing, so
    /// it is neither "not its tab's active pane" nor a change. `rest` is `None` when every readable read-back showed it
    /// its tab's active pane with its client agreeing.
    Partial {
        /// How many read-backs could not be read.
        unread: u32,
        /// How many were taken.
        of: u32,
        /// Why the last unreadable one could not be read.
        why: String,
        /// What the readable ones show, counted over the readable ones only.
        rest: Option<Box<Readback>>,
    },
}

/// Whether the sample's listing shows the target its tab's active pane.
const fn listed(sample: &Sample) -> bool {
    matches!(sample, Sample::Shown | Sample::ClientElsewhere(_))
}

/// The number of `false ↔ true` transitions of a sequence.
fn transitions(flags: impl Iterator<Item = bool>) -> u32 {
    let mut count = 0_u32;
    let mut before = None;
    for flag in flags {
        if before.is_some_and(|previous| previous != flag) {
            count = count.saturating_add(1);
        }
        before = Some(flag);
    }
    count
}

fn to_u32(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Aggregates `of` read-backs holding no `Unreadable` one (ADR-0057). The listing decides first, on
/// *listed* alone: none listed → the last one's reading; listed for the first `k` and never again → `Lost`; not listed
/// until `j` and listed from there on → `Late`; anything else → `Flickered`. Only when every one was listed does the
/// client decide: it named another pane only in a leading run and then agreed and stayed → `Active` (`Incomplete` when
/// fewer than [`FOCUS_SAMPLES`]); its reading persists to the last → `ClientStayed`; otherwise → `ClientWavered`.
fn settled<'a, I>(of: u32, samples: I) -> Readback
where
    I: Iterator<Item = &'a Sample> + Clone,
{
    let Some(last) = samples.clone().last() else {
        return Readback::Incomplete {
            taken: 0,
            of: FOCUS_SAMPLES,
        };
    };
    let listed_count = to_u32(samples.clone().filter(|sample| listed(sample)).count());
    if listed_count < of {
        if listed_count == 0 {
            return last.reading();
        }
        let lead = samples.clone().take_while(|sample| listed(sample)).count();
        if lead > 0 && samples.clone().skip(lead).all(|sample| !listed(sample)) {
            return Readback::Lost {
                held: to_u32(lead),
                of,
                then: Box::new(last.reading()),
            };
        }
        if let Some(index) = samples.clone().position(listed)
            && samples.clone().skip(index).all(listed)
        {
            return Readback::Late {
                from: to_u32(index + 1),
                of,
            };
        }
        return Readback::Flickered {
            shown: listed_count,
            of,
            changes: transitions(samples.map(listed)),
        };
    }
    let lead = samples
        .clone()
        .take_while(|sample| matches!(sample, Sample::ClientElsewhere(_)))
        .count();
    if to_u32(lead) < of
        && samples
            .clone()
            .skip(lead)
            .all(|sample| matches!(sample, Sample::Shown))
    {
        return if of >= FOCUS_SAMPLES {
            Readback::Active
        } else {
            Readback::Incomplete {
                taken: of,
                of: FOCUS_SAMPLES,
            }
        };
    }
    if let Sample::ClientElsewhere(pane) = last {
        let mut from = 0_u32;
        let mut running = None;
        for (index, sample) in samples.enumerate() {
            match sample {
                Sample::ClientElsewhere(other) if running != Some(*other) => {
                    from = to_u32(index + 1);
                    running = Some(*other);
                }
                Sample::ClientElsewhere(_) => {}
                Sample::Shown | Sample::Hidden { .. } | Sample::Gone | Sample::Unreadable(_) => {
                    running = None;
                }
            }
        }
        return Readback::ClientStayed {
            pane: *pane,
            from,
            of,
        };
    }
    Readback::ClientWavered {
        elsewhere: to_u32(
            samples
                .clone()
                .filter(|sample| matches!(sample, Sample::ClientElsewhere(_)))
                .count(),
        ),
        of,
        changes: transitions(samples.map(|sample| matches!(sample, Sample::Shown))),
    }
}

/// Aggregates the read-backs (ADR-0057's 2026-11-15 amendment). An unreadable listing observed
/// nothing: it is neither shown nor not shown. With none taken → `Incomplete`; none unreadable → `settled` over all;
/// all unreadable → the last one's reading; some → `Partial`, the readable ones aggregated alone.
#[must_use]
pub fn readback_of(samples: &[Sample]) -> Readback {
    let taken = to_u32(samples.len());
    let Some(last) = samples.last() else {
        return Readback::Incomplete {
            taken: 0,
            of: FOCUS_SAMPLES,
        };
    };
    let unread = to_u32(
        samples
            .iter()
            .filter(|sample| matches!(sample, Sample::Unreadable(_)))
            .count(),
    );
    if unread == 0 {
        return settled(taken, samples.iter());
    }
    if unread == taken {
        return last.reading();
    }
    let why = samples
        .iter()
        .rev()
        .find_map(|sample| match sample {
            Sample::Unreadable(why) => Some(why.clone()),
            Sample::Shown | Sample::Hidden { .. } | Sample::ClientElsewhere(_) | Sample::Gone => {
                None
            }
        })
        .unwrap_or_default();
    let readable = || {
        samples
            .iter()
            .filter(|sample| !matches!(sample, Sample::Unreadable(_)))
    };
    let rest = match settled(taken - unread, readable()) {
        Readback::Active | Readback::Incomplete { .. } => None,
        other => Some(Box::new(other)),
    };
    Readback::Partial {
        unread,
        of: taken,
        why,
        rest,
    }
}

impl Readback {
    /// The read-back as the transcript's clause after `; ` (A27, amended 2026-11-15).
    fn words(&self) -> String {
        match self {
            Self::Active => {
                "it is its tab's active pane, which does not show its tab in front".to_owned()
            }
            Self::Inactive {
                active: Some(other),
            } => format!("pane {} is its tab's active pane", other.as_u64()),
            Self::Inactive { active: None } => "its tab has no active pane".to_owned(),
            Self::Gone => "it is no longer listed".to_owned(),
            Self::Unreadable(why) => {
                format!("which pane is active is unknown: {}", inert(why))
            }
            Self::ClientElsewhere(other) => format!(
                "it is its tab's active pane, but its client shows pane {} of its window",
                other.as_u64()
            ),
            Self::Lost { held, of, then } => format!(
                "it was its tab's active pane in the first {held} of {of} read-backs, then {}",
                then.then_words()
            ),
            Self::Late { from, of } => {
                format!("it was not its tab's active pane until read-back {from} of {of}")
            }
            Self::Flickered { shown, of, changes } => format!(
                "it was its tab's active pane in {shown} of {of} read-backs and changed {changes} times"
            ),
            Self::Incomplete { taken, of } => {
                format!("only {taken} of {of} read-backs were begun in time")
            }
            Self::ClientStayed { pane, from: 1, of } => format!(
                "it was its tab's active pane in all {of} read-backs, but its client showed pane {} of its window in every one",
                pane.as_u64()
            ),
            Self::ClientStayed { pane, from, of } => format!(
                "it was its tab's active pane in all {of} read-backs, but its client showed pane {} of its window from read-back {from} to the last",
                pane.as_u64()
            ),
            Self::ClientWavered {
                elsewhere,
                of,
                changes,
            } => format!(
                "it was its tab's active pane in all {of} read-backs, but its client showed another pane of its window in {elsewhere} of them and changed {changes} times"
            ),
            Self::Partial {
                unread,
                of,
                why,
                rest: None,
            } => format!(
                "every one of the {} of {of} read-backs that could be read showed it its tab's active pane, but {unread} could not be read: {}",
                of.saturating_sub(*unread),
                inert(why)
            ),
            Self::Partial {
                unread,
                of,
                why,
                rest: Some(rest),
            } => format!(
                "{}; counting only the {} of {of} read-backs that could be read ({unread} could not be read: {})",
                rest.words(),
                of.saturating_sub(*unread),
                inert(why)
            ),
        }
    }

    /// The last read-back's reading, in the past tense after `then ` (only [`readback_of`]'s `Lost` builds one, from
    /// a sample the listing did not show active, so the aggregates have no past tense and speak as they do alone).
    fn then_words(&self) -> String {
        match self {
            Self::Inactive {
                active: Some(other),
            } => format!("pane {} was", other.as_u64()),
            Self::Inactive { active: None } => "its tab had no active pane".to_owned(),
            Self::Gone => "it was no longer listed".to_owned(),
            Self::Unreadable(why) => {
                format!("which pane is active was unknown: {}", inert(why))
            }
            Self::ClientElsewhere(other) => format!(
                "it was its tab's active pane, but its client showed pane {} of its window",
                other.as_u64()
            ),
            Self::Active
            | Self::Lost { .. }
            | Self::Late { .. }
            | Self::Flickered { .. }
            | Self::Incomplete { .. }
            | Self::ClientStayed { .. }
            | Self::ClientWavered { .. }
            | Self::Partial { .. } => self.words(),
        }
    }
}

/// Why the Final focus is not said done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FocusError {
    /// Every activation command was accepted but the read-back does not show it done (E-ACC).
    Accepted,
    /// A `wezterm cli` activation command was refused (E-REF).
    Refused(String),
}

/// How the Final focus ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FocusOutcome {
    /// Every activation was accepted and the read-back shows the pane its tab's active pane.
    Focused,
    /// Not said done: what went wrong and what the read-back shows.
    NotFocused {
        /// Accepted-but-not-shown, or refused.
        error: FocusError,
        /// What the listing showed.
        readback: Readback,
    },
}

/// The outcome matrix of the Final focus: `is_active` is per tab (a window's active tab is not in
/// the listing), so a pane that is locally active proves nothing about a refused activation.
/// **`Focused` needs every activation command accepted *and* the read-back showing the pane its
/// tab's active pane**; any activation error is `NotFocused` whatever the read-back says.
#[must_use]
pub fn focus_outcome(activation: Result<(), String>, readback: Readback) -> FocusOutcome {
    match (activation, readback) {
        (Ok(()), Readback::Active) => FocusOutcome::Focused,
        (Ok(()), readback) => FocusOutcome::NotFocused {
            error: FocusError::Accepted,
            readback,
        },
        (Err(why), readback) => FocusOutcome::NotFocused {
            error: FocusError::Refused(why),
            readback,
        },
    }
}

/// The Final focus a finished Spell applied, with its target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusRecord {
    /// The pane it was asked of.
    pub target: FinalFocus,
    /// How it ended.
    pub outcome: FocusOutcome,
}

impl FocusRecord {
    /// FC1/FC2: the transcript line (the raise clause is appended by the shell).
    #[must_use]
    pub fn line(&self) -> String {
        let head = format!(
            "focus: pane {} (step {}, {})",
            self.target.pane.as_u64(),
            self.target.step.get(),
            self.target.why.words()
        );
        match &self.outcome {
            FocusOutcome::Focused => format!("{head} is its tab's active pane"),
            FocusOutcome::NotFocused { error, readback } => {
                let error = match error {
                    FocusError::Accepted => {
                        "WezTerm accepted the request, but the read-back does not show it done"
                            .to_owned()
                    }
                    FocusError::Refused(why) => {
                        format!(
                            "WezTerm refused to bring the pane to the front: {}",
                            inert(why)
                        )
                    }
                };
                let observed = readback.words();
                format!("{head} was not focused: {error}; {observed}")
            }
        }
    }
}

/// What a fresh listing showed of a pane the Spell opened, when the Spell did not finish
/// (read-only; nothing is activated).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneFocus {
    /// Listed, and its tab's active pane.
    Active,
    /// Listed, and not its tab's active pane.
    Inactive,
    /// Not listed.
    NotListed,
    /// The listing could not be read.
    Unknown(String),
}

/// One arrival's observed focus, in the account of a Spell that did not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedFocus {
    /// The Step that opened it.
    pub step: StepIndex,
    /// The pane.
    pub pane: PaneId,
    /// What the listing showed.
    pub focus: PaneFocus,
}

impl ObservedFocus {
    /// FS1: `focus: not applied — the Spell did not finish; pane <n> (step <k>) …`.
    #[must_use]
    pub fn words(&self) -> String {
        let head = format!(
            "focus: not applied — the Spell did not finish; pane {} (step {})",
            self.pane.as_u64(),
            self.step.get()
        );
        match &self.focus {
            PaneFocus::Active => format!("{head} is its tab's active pane"),
            PaneFocus::Inactive => format!("{head} is not its tab's active pane"),
            PaneFocus::NotListed => format!("{head} is no longer listed"),
            PaneFocus::Unknown(why) => {
                format!("{head} — which pane is active is unknown: {}", inert(why))
            }
        }
    }
}

fn label(entry: &StepEntry, of: usize) -> String {
    format!(
        "step {}/{of} {}{}",
        entry.index.get(),
        entry.kind.spelling(),
        entry
            .id
            .as_ref()
            .map_or_else(String::new, |id| format!(" {id}"))
    )
}

fn short_label(entry: &StepEntry) -> String {
    format!(
        "{} {}{}",
        entry.index.get(),
        entry.kind.spelling(),
        entry
            .id
            .as_ref()
            .map_or_else(String::new, |id| format!(" {id}"))
    )
}

impl StepsRecord {
    fn entry(&self, index: StepIndex) -> Option<&StepEntry> {
        self.steps.get(index.get() - 1)
    }

    /// T1: the line written when Step `index` attempts its effect.
    #[must_use]
    pub fn start_line(&self, index: StepIndex) -> String {
        self.entry(index).map_or_else(String::new, |entry| {
            format!("{}: started", label(entry, self.steps.len()))
        })
    }

    /// T2–T7: the line written when Step `index` ended (or was skipped).
    #[must_use]
    pub fn ended_line(&self, index: StepIndex) -> String {
        let Some(entry) = self.entry(index) else {
            return String::new();
        };
        let head = label(entry, self.steps.len());
        let said = entry.said.as_deref().unwrap_or_default();
        match entry.status {
            StepStatus::Ran => format!("{head}: ran — {said}"),
            StepStatus::Failed if entry.refused => {
                format!("{head}: failed before it started — {said}")
            }
            StepStatus::Failed => format!("{head}: failed — {said}"),
            StepStatus::Stopped if said.is_empty() => format!("{head}: stopped by esc"),
            StepStatus::Stopped => format!("{head}: stopped by esc — {said}"),
            StepStatus::Unknown => format!("{head}: outcome unknown — {said}"),
            StepStatus::Skipped => format!("{head}: skipped"),
            StepStatus::Pending | StepStatus::Running => format!("{head}: started"),
        }
    }

    fn held(&self) -> Vec<&Leftover> {
        self.leftovers
            .iter()
            .filter(|leftover| leftover.is_held())
            .collect()
    }

    /// T10–T15: the summary block drawn last in transcript mode.
    #[must_use]
    pub fn summary_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for entry in &self.steps {
            let said = entry.said.as_deref().unwrap_or_default();
            let line = match entry.status {
                StepStatus::Ran => format!("ran: {}", short_label(entry)),
                StepStatus::Failed => format!("failed: {} — {said}", short_label(entry)),
                StepStatus::Stopped => format!("stopped: {}", short_label(entry)),
                StepStatus::Unknown => format!("unknown: {} — {said}", short_label(entry)),
                StepStatus::Skipped => format!("skipped: {}", short_label(entry)),
                StepStatus::Pending | StepStatus::Running => continue,
            };
            lines.push(line);
        }
        if matches!(self.outcome, Some(StepsOutcome::Finished { .. }) | None) {
            return lines;
        }
        let (gone, kept): (Vec<&Leftover>, Vec<&Leftover>) = self
            .leftovers
            .iter()
            .partition(|leftover| leftover.is_gone());
        lines.extend(kept.iter().map(|leftover| leftover.words()));
        if kept.is_empty() {
            lines.push("left behind: nothing".to_owned());
        }
        lines.extend(gone.iter().map(|leftover| leftover.words()));
        lines.extend(self.observed_focus.iter().map(ObservedFocus::words));
        lines
    }

    fn skipped(&self) -> usize {
        self.steps
            .iter()
            .filter(|entry| entry.status == StepStatus::Skipped)
            .count()
    }

    fn account(&self) -> String {
        let held = self.held();
        let unknown = self
            .leftovers
            .iter()
            .filter(|leftover| {
                matches!(leftover.what, LeftoverKind::Unknown { .. })
                    || matches!(leftover.standing, Standing::Unobserved { .. })
            })
            .count();
        let gone = self
            .leftovers
            .iter()
            .filter(|leftover| leftover.is_gone())
            .count();
        let mut out = format!("{} skipped; left behind: ", self.skipped());
        if held.is_empty() {
            out.push_str("nothing");
        } else {
            let nouns: Vec<String> = held.iter().map(|leftover| leftover.what.noun()).collect();
            out.push_str(&nouns.join(", "));
        }
        if unknown > 0 {
            let _ = write!(out, "; {unknown} unknown");
        }
        if gone > 0 {
            let _ = write!(out, "; {gone} gone");
        }
        out
    }

    /// FT4–FT7: the footer's sentence for the settled Spell (`full`, or the compact form).
    #[must_use]
    pub fn outcome_line(&self, words: Words, full: bool) -> Option<String> {
        let outcome = self.outcome?;
        let spell = format!("{} '{}'", Term::Spell.display(words), self.name.as_str());
        let reason_of = |at: StepIndex| {
            self.entry(at)
                .and_then(|entry| entry.said.clone())
                .unwrap_or_default()
        };
        let kind_of = |at: StepIndex| self.entry(at).map_or("run", |entry| entry.kind.spelling());
        let unfocused = self.focus.as_ref().and_then(|focus| match focus.outcome {
            FocusOutcome::NotFocused { .. } => Some(focus.target.pane.as_u64()),
            FocusOutcome::Focused => None,
        });
        // FT4 (OP-5, slice 4): a one-Step Spell says `its one step ran`, never `all 1 steps ran`.
        let ran_words = |steps: usize| {
            if steps == 1 {
                "its one step ran".to_owned()
            } else {
                format!("all {steps} steps ran")
            }
        };
        Some(match outcome {
            StepsOutcome::Finished { steps } if unfocused.is_some() => {
                let pane = unfocused.unwrap_or_default();
                if full {
                    format!(
                        "{spell} finished: {}, but pane {pane} was not focused — S shows the transcript",
                        ran_words(steps)
                    )
                } else {
                    format!("{spell} finished — pane {pane} not focused")
                }
            }
            StepsOutcome::Finished { steps } => {
                if full {
                    format!("{spell} finished: {}", ran_words(steps))
                } else {
                    format!("{spell} finished")
                }
            }
            StepsOutcome::Failed { at, of } => {
                if full {
                    format!(
                        "{spell} failed at step {}/{of} ({}): {}; {} — S shows the transcript",
                        at.get(),
                        kind_of(at),
                        reason_of(at),
                        self.account()
                    )
                } else {
                    format!(
                        "{spell} failed at step {}/{of} — S shows what was left",
                        at.get()
                    )
                }
            }
            StepsOutcome::Stopped { at, of } => {
                if full {
                    format!(
                        "{spell} was stopped at step {}/{of} ({}) by esc; {} — S shows the transcript",
                        at.get(),
                        kind_of(at),
                        self.account()
                    )
                } else {
                    format!(
                        "{spell} stopped at step {}/{of} — S shows what was left",
                        at.get()
                    )
                }
            }
            StepsOutcome::Unknown { at, of } => {
                if full {
                    format!(
                        "{spell}: step {}/{of} ({}) ended unknown: {}; {} — S shows the transcript",
                        at.get(),
                        kind_of(at),
                        reason_of(at),
                        self.account()
                    )
                } else {
                    format!(
                        "{spell}: step {}/{of} unknown — S shows what was left",
                        at.get()
                    )
                }
            }
        })
    }
}

/// One cast's step engine.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts of one cast, each read on its own"
)]
pub struct StepsRun {
    spell: AnsweredSpell,
    file: String,
    results: BTreeMap<(StepId, ResultKey), String>,
    record: StepsRecord,
    cursor: usize,
    in_flight: Option<StepIndex>,
    stop: bool,
    attempted: bool,
    failed: bool,
    made: Vec<LeftoverKind>,
    observing: bool,
    observed: bool,
    done: bool,
    judge: Option<PromptJudge>,
    opened: Vec<(StepIndex, PaneId)>,
    focus_started: bool,
    focusing: Option<FinalFocus>,
}

impl StepsRun {
    /// Starts the record of an answered Spell; nothing has run.
    #[must_use]
    pub fn new(spell: AnsweredSpell) -> Self {
        let steps = spell
            .definition
            .steps
            .iter()
            .map(|step| StepEntry {
                index: step.index,
                kind: step.kind(),
                id: step.id.clone(),
                status: StepStatus::Pending,
                said: None,
                refused: false,
            })
            .collect();
        let file = spell
            .definition
            .source
            .file_name()
            .map_or_else(String::new, super::doctor_escape);
        let record = StepsRecord {
            name: spell.definition.name.clone(),
            steps,
            leftovers: Vec::new(),
            outcome: None,
            focus: None,
            observed_focus: Vec::new(),
        };
        Self {
            spell,
            file,
            results: BTreeMap::new(),
            record,
            cursor: 0,
            in_flight: None,
            stop: false,
            attempted: false,
            failed: false,
            made: Vec::new(),
            observing: false,
            observed: false,
            done: false,
            judge: None,
            opened: Vec::new(),
            focus_started: false,
            focusing: None,
        }
    }

    /// This engine's consumer check also asks `judge` whether the Step's Harness can start with
    /// its prompt (F64); without it no Harness-specific refusal is asked. The shell sets it from
    /// the agents crate (core never learns a Harness's command line).
    #[must_use]
    pub fn with_prompt_judge(mut self, judge: PromptJudge) -> Self {
        self.judge = Some(judge);
        self
    }

    /// The account.
    #[must_use]
    pub fn account(&self) -> &StepsRecord {
        &self.record
    }

    /// How many Steps the Spell has.
    #[must_use]
    pub fn of(&self) -> usize {
        self.record.steps.len()
    }

    /// `esc`/shutdown: no later Step starts; the shell asks the one in flight to stop.
    pub fn request_stop(&mut self) {
        self.stop = true;
    }

    /// Whether a stop was requested.
    #[must_use]
    pub fn stop_requested(&self) -> bool {
        self.stop
    }

    /// The Step in flight.
    #[must_use]
    pub fn in_flight(&self) -> Option<StepIndex> {
        self.in_flight
    }

    /// Whether any Step has attempted its effect.
    #[must_use]
    pub fn attempted(&self) -> bool {
        self.attempted
    }

    /// Step `index` is about to attempt its effect: true the first time any Step does — the instant
    /// history commits.
    pub fn effect_attempted(&mut self, index: StepIndex) -> bool {
        if self.in_flight != Some(index) || self.attempted {
            return false;
        }
        self.attempted = true;
        true
    }

    /// The reason Step 1 was refused before any effect (R11), when that is how the Spell ended.
    #[must_use]
    pub fn refused_before_effect(&self) -> Option<&str> {
        if self.attempted || !self.failed {
            return None;
        }
        self.record
            .steps
            .iter()
            .find(|entry| entry.status == StepStatus::Failed && entry.refused)
            .and_then(|entry| entry.said.as_deref())
    }

    /// What the Spell has made so far (the survival observation's subject).
    #[must_use]
    pub fn survivors(&self) -> Vec<LeftoverKind> {
        self.made.clone()
    }

    /// What to do now.
    pub fn next_step(&mut self) -> NextStep {
        if self.in_flight.is_some() {
            return NextStep::Waiting;
        }
        let of = self.record.steps.len();
        loop {
            if self.done {
                return NextStep::Settled(self.outcome_or_finished());
            }
            if self.observing {
                return NextStep::Observe {
                    survivors: self.made.clone(),
                };
            }
            if !self.failed && self.cursor >= of {
                if self.stop && !self.focus_started {
                    // A stop asked for while the last Step was in flight: every Step's own facts
                    // stand as settled, but the Spell's one activation is never applied after a
                    // stop. It ends Stopped and settles through the read-only observation.
                    self.record.outcome = Some(StepsOutcome::Stopped {
                        at: StepIndex::new(of.max(1)),
                        of,
                    });
                    self.failed = true;
                    continue;
                }
                if !self.focus_started {
                    self.focus_started = true;
                    if let Some(target) = self.final_focus() {
                        self.focusing = Some(target.clone());
                        return NextStep::Focus { target };
                    }
                }
                if self.focusing.is_some() {
                    return NextStep::Waiting;
                }
                self.record.outcome = Some(StepsOutcome::Finished { steps: of });
                self.done = true;
                continue;
            }
            if self.stop || self.failed {
                if !self.failed {
                    // Stopped between Steps: the Step that would have run is the one stopped.
                    let at = self.cursor.min(of.saturating_sub(1));
                    if let Some(entry) = self.record.steps.get_mut(at) {
                        entry.status = StepStatus::Stopped;
                    }
                    self.cursor = at + 1;
                    self.record.outcome = Some(StepsOutcome::Stopped {
                        at: StepIndex::new(at + 1),
                        of,
                    });
                    self.failed = true;
                }
                self.skip_rest();
                if !self.made.is_empty() && !self.observed {
                    self.observing = true;
                } else {
                    self.done = true;
                }
                continue;
            }
            let index = StepIndex::new(self.cursor + 1);
            match self.prepare(index) {
                Ok(start) => {
                    self.in_flight = Some(index);
                    self.record.steps[self.cursor].status = StepStatus::Running;
                    return NextStep::Start { index, of, start };
                }
                Err(reason) => {
                    self.in_flight = Some(index);
                    return NextStep::Refused { index, reason };
                }
            }
        }
    }

    fn outcome_or_finished(&self) -> StepsOutcome {
        self.record.outcome.unwrap_or(StepsOutcome::Finished {
            steps: self.record.steps.len(),
        })
    }

    fn skip_rest(&mut self) {
        for entry in &mut self.record.steps {
            if entry.status == StepStatus::Pending {
                entry.status = StepStatus::Skipped;
            }
        }
    }

    /// Records Step `index`'s report; a report for any other index is ignored and returns false.
    pub fn settle(&mut self, index: StepIndex, report: StepReport) -> bool {
        if self.in_flight != Some(index) {
            return false;
        }
        self.in_flight = None;
        let of = self.record.steps.len();
        let at = index.get() - 1;
        self.cursor = at + 1;
        let id = self.record.steps[at].id.clone();
        let (status, said, refused, made) = match report {
            StepReport::Ran {
                results,
                line,
                made,
            } => {
                if let Some(id) = &id {
                    for (key, value) in results {
                        self.results.insert((id.clone(), key), value);
                    }
                }
                (StepStatus::Ran, Some(line), false, made)
            }
            StepReport::Refused { reason } => (StepStatus::Failed, Some(reason), true, Vec::new()),
            StepReport::Failed { reason, made } => (StepStatus::Failed, Some(reason), false, made),
            StepReport::Stopped { reason, made } => (
                StepStatus::Stopped,
                Some(reason).filter(|reason| !reason.is_empty()),
                false,
                made,
            ),
            StepReport::Unknown { reason, made } => {
                (StepStatus::Unknown, Some(reason), false, made)
            }
        };
        for kind in &made {
            if let LeftoverKind::Pane { pane, .. } | LeftoverKind::HostedPane { pane, .. } = kind {
                self.opened.push((index, *pane));
            }
        }
        self.made.extend(made);
        let entry = &mut self.record.steps[at];
        entry.status = status;
        entry.said = said;
        entry.refused = refused;
        let at_index = StepIndex::new(at + 1);
        match status {
            StepStatus::Ran | StepStatus::Pending | StepStatus::Running | StepStatus::Skipped => {}
            StepStatus::Failed => {
                self.failed = true;
                self.record.outcome = Some(StepsOutcome::Failed { at: at_index, of });
            }
            StepStatus::Stopped => {
                self.failed = true;
                self.stop = true;
                self.record.outcome = Some(StepsOutcome::Stopped { at: at_index, of });
            }
            StepStatus::Unknown => {
                self.failed = true;
                self.record.outcome = Some(StepsOutcome::Unknown { at: at_index, of });
            }
        }
        true
    }

    /// The survival observation's answer: every survivor with its standing, and — from the same
    /// listing — each pane the Spell opened and whether it is its tab's active pane.
    pub fn observed(&mut self, found: Vec<Leftover>, focus: &[(PaneId, PaneFocus)]) {
        if !self.observing {
            return;
        }
        self.observing = false;
        self.observed = true;
        self.record.leftovers = found;
        let mut opened = self.opened.clone();
        opened.sort_by_key(|(step, _)| *step);
        self.record.observed_focus = opened
            .into_iter()
            .map(|(step, pane)| ObservedFocus {
                step,
                pane,
                focus: focus.iter().find(|(seen, _)| *seen == pane).map_or_else(
                    || PaneFocus::Unknown("the observation did not read it".to_owned()),
                    |(_, focus)| focus.clone(),
                ),
            })
            .collect();
    }

    /// Records what the final focus read back ([`focus_outcome`]); the Spell then finishes.
    pub fn focused(&mut self, outcome: FocusOutcome) {
        if let Some(target) = self.focusing.take() {
            self.record.focus = Some(FocusRecord { target, outcome });
        }
    }

    /// Fills and checks Step `index`'s fields from the published Results.
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per kind, each filling its own fields"
    )]
    fn prepare(&self, index: StepIndex) -> Result<StepStart, String> {
        let step = &self.spell.definition.steps[index.get() - 1];
        let words = self.spell.words;
        let spells_dir = &self.spell.context.spells_dir;
        match &step.body {
            StepBody::WorktreeAdd { name, repo } => {
                let value = self.fill(name, ValueField::Name)?;
                if Slug::of(&value).is_none() {
                    return Err(self.consumer(
                        name.line,
                        Problem::EmptySlug {
                            name: value,
                            source: None,
                        },
                    ));
                }
                let project = match repo {
                    Some(repo) => resolve(spells_dir, &repo.value),
                    None => self.spell.context.main_checkout().cloned().map_err(|_| {
                        format!(
                            "no repository: the {} selected when it was cast has none",
                            Term::Crypt.display(words)
                        )
                    })?,
                };
                Ok(StepStart::WorktreeAdd(WorktreeStart {
                    name: value,
                    project,
                }))
            }
            StepBody::Run {
                command,
                cwd,
                outputs,
            } => {
                let cwd = match cwd {
                    Some(field) => resolve(spells_dir, &self.fill(field, ValueField::Cwd)?),
                    None => spells_dir.clone(),
                };
                Ok(StepStart::Run(RunStart {
                    command: command.value.clone(),
                    cwd,
                    environment: self.environment(),
                    outputs: outputs.clone(),
                }))
            }
            StepBody::Summon {
                harness,
                cwd,
                layout,
                title,
                prompt,
                ..
            } => {
                let token = self.fill(harness, ValueField::Harness)?;
                let folder = resolve(spells_dir, &self.fill(cwd, ValueField::Cwd)?);
                let kind = harness_kind(&token).unwrap_or(HarnessKind::Omp);
                let layout_start = layout
                    .as_ref()
                    .map(|layout| self.layout_start(layout))
                    .transpose()?;
                let title_start = self.title_start(layout.as_ref(), title.as_ref())?;
                let prompt = match prompt {
                    Some(field) => {
                        let text = self.fill(field, ValueField::Prompt)?;
                        if let Some(judge) = self.judge
                            && let Some(refusal) = judge(kind, &text)
                        {
                            return Err(self.consumer(
                                field.line,
                                Problem::PromptRefused {
                                    harness: token,
                                    prompt: text,
                                    refusal,
                                    source: None,
                                },
                            ));
                        }
                        SummonPrompt::new(text)
                    }
                    None => None,
                };
                Ok(StepStart::Summon(SummonStart {
                    harness: kind,
                    folder,
                    layout: layout_start,
                    title: title_start,
                    prompt,
                }))
            }
            StepBody::Pane {
                command,
                cwd,
                layout,
                title,
                then,
                ..
            } => {
                let cwd = match cwd {
                    Some(field) => resolve(spells_dir, &self.fill(field, ValueField::Cwd)?),
                    None => spells_dir.clone(),
                };
                Ok(StepStart::Pane(PaneStart {
                    command: command.value.clone(),
                    cwd,
                    environment: self.environment(),
                    layout: self.layout_start(layout)?,
                    title: self.title_start(Some(layout), title.as_ref())?,
                    then: *then,
                }))
            }
            StepBody::NotRunnable(kind) => Err(format!(
                "a {} step cannot run in this version of agentlemancer",
                kind.spelling()
            )),
        }
    }

    /// Where a Step opens, the anchor's pane read from its Step's published `pane` Result.
    fn layout_start(&self, layout: &StepLayout) -> Result<LayoutStart, String> {
        match layout {
            StepLayout::Tab => Ok(LayoutStart::Tab),
            StepLayout::Window => Ok(LayoutStart::Window),
            StepLayout::Split {
                anchor,
                direction,
                percent,
            } => {
                let key = ResultKey::parse("pane");
                let pane = key
                    .and_then(|key| self.results.get(&(anchor.value.clone(), key)))
                    .and_then(|text| text.parse::<u64>().ok())
                    .map(PaneId::new)
                    .ok_or_else(|| {
                        format!(
                            "step {} published no pane to open beside — nothing was started",
                            anchor.value
                        )
                    })?;
                Ok(LayoutStart::Split {
                    anchor: pane,
                    anchor_step: anchor.value.clone(),
                    direction: *direction,
                    percent: *percent,
                })
            }
        }
    }

    /// The title a Step's new tab or window takes: the filled `title`, else the Spell's name (the
    /// Step thread prefers `ψ <short>` inside a worktree); none for a split.
    fn title_start(
        &self,
        layout: Option<&StepLayout>,
        title: Option<&Field>,
    ) -> Result<TitleStart, String> {
        if matches!(layout, Some(StepLayout::Split { .. })) {
            return Ok(TitleStart::None);
        }
        match title {
            Some(field) => Ok(TitleStart::Explicit(self.fill(field, ValueField::Title)?)),
            None => Ok(TitleStart::Default {
                spell: self.spell.definition.name.clone(),
            }),
        }
    }

    /// The one pane a finished Spell focuses: the last Step with `focus = true`, else the last
    /// `summon`, else the last `pane` Step; `None` when no Step opened a pane.
    fn final_focus(&self) -> Option<FinalFocus> {
        let steps = &self.spell.definition.steps;
        let opened = |index: StepIndex| {
            self.opened
                .iter()
                .rev()
                .find(|(step, _)| *step == index)
                .map(|(_, pane)| *pane)
        };
        let found = |wanted: &dyn Fn(&StepBody) -> bool, why: FocusWhy| {
            steps.iter().rev().find_map(|step| {
                (wanted(&step.body))
                    .then(|| opened(step.index))
                    .flatten()
                    .map(|pane| FinalFocus {
                        pane,
                        step: step.index,
                        why,
                    })
            })
        };
        found(
            &|body| {
                matches!(
                    body,
                    StepBody::Summon { focus: true, .. } | StepBody::Pane { focus: true, .. }
                )
            },
            FocusWhy::Claimed,
        )
        .or_else(|| {
            found(
                &|body| matches!(body, StepBody::Summon { .. }),
                FocusWhy::LastAgent,
            )
        })
        .or_else(|| {
            found(
                &|body| matches!(body, StepBody::Pane { .. }),
                FocusWhy::LastPane,
            )
        })
    }

    /// One ★ field filled from the Answers and the published Results, then judged by the one value rule.
    fn fill(&self, field: &Field, rule: ValueField) -> Result<String, String> {
        let definition = &self.spell.definition;
        let filled = field.template.fill(|segment| match segment {
            Segment::Input(id) => {
                let at = definition.inputs.iter().position(|input| &input.id == id)?;
                self.spell.answers.get(at).cloned()
            }
            Segment::Result { step, result } => {
                self.results.get(&(step.clone(), result.clone())).cloned()
            }
            Segment::Literal(_) => None,
        });
        let value = match filled {
            Ok(value) => value,
            Err(Segment::Result { step, result }) => {
                return Err(self.consumer(
                    field.line,
                    Problem::AbsentResult {
                        field: rule.word().to_owned(),
                        reference: format!("{{steps.{step}.{result}}}"),
                        step: step.to_string(),
                    },
                ));
            }
            Err(Segment::Input(_) | Segment::Literal(_)) => {
                return Err(self.consumer(
                    field.line,
                    Problem::Empty {
                        field: rule.word().to_owned(),
                    },
                ));
            }
        };
        if let Some(problem) = value_problems(rule, &value) {
            return Err(self.consumer(
                field.line,
                Problem::Value {
                    field: rule,
                    problem,
                    value,
                    source: None,
                },
            ));
        }
        Ok(value)
    }

    /// The complete located Finding of a value that was only known at its consumer (T6).
    fn consumer(&self, line: super::document::SourceLine, problem: Problem) -> String {
        let finding = Finding::at(line, problem);
        format!(
            "{}; this value came from an earlier step's results and was checked only now",
            finding.render(&self.file, self.spell.words)
        )
    }

    fn environment(&self) -> StepEnvironment {
        let legacy = super::environment(&self.spell.context.legacy, None);
        let mut remove: Vec<String> = legacy
            .remove
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
        remove.push("AGENTLEMANCER_OUTPUT".to_owned());
        let mut set: Vec<(String, OsString)> = legacy
            .set
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect();
        for (input, answer) in self.spell.definition.inputs.iter().zip(&self.spell.answers) {
            set.push((
                format!("AGENTLEMANCER_INPUT_{}", input.id.env_suffix()),
                OsString::from(answer),
            ));
        }
        for ((step, result), value) in &self.results {
            set.push((
                format!(
                    "AGENTLEMANCER_STEP_{}_{}",
                    step.env_suffix(),
                    result.env_suffix()
                ),
                OsString::from(value),
            ));
        }
        StepEnvironment {
            remove,
            remove_prefixes: vec![
                "AGENTLEMANCER_INPUT_".to_owned(),
                "AGENTLEMANCER_STEP_".to_owned(),
            ],
            set,
        }
    }
}

/// A path field: absolute kept, relative joined to the spells folder.
fn resolve(spells_dir: &Path, value: &str) -> PathBuf {
    let path = Path::new(value);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        spells_dir.join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spell::SpellId;
    use crate::spell::definition::{StepDeclaration, Template};
    use crate::spell::document::SourceLine;

    fn field(text: &str, line: usize) -> Field {
        match Template::parse(text) {
            Ok(template) => Field {
                template,
                line: SourceLine::new(line),
            },
            Err(fault) => panic!("{text:?}: {fault:?}"),
        }
    }

    fn key(text: &str) -> ResultKey {
        ResultKey::parse(text).unwrap_or_else(|| panic!("{text}"))
    }

    fn id(text: &str) -> StepId {
        StepId::parse(text).unwrap_or_else(|| panic!("{text}"))
    }

    /// `run lookup` (outputs `branch`), `worktree.add` named by its Result, `summon`.
    fn spell() -> StepsRun {
        let steps = vec![
            StepDeclaration {
                index: StepIndex::new(1),
                id: Some(id("lookup")),
                line: SourceLine::new(5),
                body: StepBody::Run {
                    command: crate::spell::document::Located::new(
                        "true".to_owned(),
                        SourceLine::new(6),
                    ),
                    cwd: None,
                    outputs: vec![key("branch")],
                },
            },
            StepDeclaration {
                index: StepIndex::new(2),
                id: Some(id("wt")),
                line: SourceLine::new(9),
                body: StepBody::WorktreeAdd {
                    name: field("{steps.lookup.branch}", 11),
                    repo: None,
                },
            },
            StepDeclaration {
                index: StepIndex::new(3),
                id: None,
                line: SourceLine::new(13),
                body: StepBody::Summon {
                    harness: field("claude", 14),
                    cwd: field("{steps.wt.path}", 15),
                    layout: None,
                    title: None,
                    prompt: None,
                    focus: false,
                },
            },
        ];
        StepsRun::new(AnsweredSpell {
            definition: SpellDefinition {
                source: SpellId::new(PathBuf::from("/spells/x.toml")),
                name: SpellName::from_authored("X"),
                key: None,
                glyph: None,
                inputs: Vec::new(),
                steps,
            },
            answers: Vec::new(),
            context: CastContext {
                project: Some(crate::spell::cast::SpellProject {
                    title: "proj".to_owned(),
                    kind: crate::spell::cast::ProjectKind::Repository {
                        main: PathBuf::from("/w/proj"),
                    },
                    worktree: None,
                }),
                legacy: crate::spell::SpellContext::default(),
                inherited: BTreeMap::new(),
                spells_dir: PathBuf::from("/spells"),
            },
            words: Words::Necromancer,
        })
    }

    fn started(run: &mut StepsRun) -> (StepIndex, StepStart) {
        match run.next_step() {
            NextStep::Start { index, start, .. } => (index, start),
            other => panic!("a Step starts: {other:?}"),
        }
    }

    #[test]
    fn later_steps_are_filled_from_earlier_results_and_a_finished_spell_is_not_observed() {
        let mut run = spell();
        let (one, start) = started(&mut run);
        let StepStart::Run(first) = start else {
            panic!("a run")
        };
        assert_eq!(
            first.cwd,
            PathBuf::from("/spells"),
            "a run's cwd defaults to the spells folder"
        );
        assert_eq!(run.next_step(), NextStep::Waiting, "one Step at a time");
        assert!(run.effect_attempted(one));
        assert!(!run.effect_attempted(one), "history commits once");
        assert!(run.settle(
            one,
            StepReport::Ran {
                results: vec![(key("branch"), "feat/x".to_owned())],
                line: "exited with status 0; results: branch".to_owned(),
                made: Vec::new(),
            }
        ));
        let (two, start) = started(&mut run);
        let StepStart::WorktreeAdd(add) = start else {
            panic!("a worktree")
        };
        assert_eq!(
            (add.name.as_str(), add.project),
            ("feat/x", PathBuf::from("/w/proj"))
        );
        assert!(run.settle(
            two,
            StepReport::Ran {
                results: vec![(key("path"), "/w/proj-feat-x".to_owned())],
                line: "created".to_owned(),
                made: Vec::new(),
            }
        ));
        let (three, start) = started(&mut run);
        assert_eq!(
            start,
            StepStart::Summon(SummonStart {
                harness: HarnessKind::ClaudeCode,
                folder: PathBuf::from("/w/proj-feat-x"),
                layout: None,
                title: TitleStart::Default {
                    spell: SpellName::from_authored("X")
                },
                prompt: None,
            })
        );
        assert!(run.settle(
            three,
            StepReport::Ran {
                results: Vec::new(),
                line: "summoned".to_owned(),
                made: Vec::new(),
            }
        ));
        assert_eq!(
            run.next_step(),
            NextStep::Settled(StepsOutcome::Finished { steps: 3 })
        );
        assert!(
            !run.account()
                .summary_lines()
                .contains(&"left behind: nothing".to_owned())
        );
    }

    #[test]
    fn the_first_failure_skips_the_rest_and_what_it_made_is_observed_before_the_account_settles() {
        let mut run = spell();
        let (one, _) = started(&mut run);
        run.effect_attempted(one);
        let worktree = LeftoverKind::Worktree {
            path: PathBuf::from("/w/proj-feat-x"),
            branch: Some("feat/x".to_owned()),
            setup_incomplete: true,
            repository: PathBuf::from("/w/proj"),
        };
        run.settle(
            one,
            StepReport::Failed {
                reason: "exited with status 3".to_owned(),
                made: vec![worktree.clone()],
            },
        );
        let NextStep::Observe { survivors } = run.next_step() else {
            panic!("a stop that made something is observed")
        };
        assert_eq!(survivors, std::slice::from_ref(&worktree));
        run.observed(
            vec![
                Leftover {
                    what: worktree,
                    standing: Standing::Held,
                },
                Leftover {
                    what: LeftoverKind::Branch {
                        name: "feat/x".to_owned(),
                        repository: PathBuf::from("/w/proj"),
                    },
                    standing: Standing::Gone,
                },
            ],
            &[],
        );
        assert_eq!(
            run.next_step(),
            NextStep::Settled(StepsOutcome::Failed {
                at: StepIndex::new(1),
                of: 3
            })
        );
        let summary = run.account().summary_lines();
        assert!(summary.contains(&"failed: 1 run lookup — exited with status 3".to_owned()));
        assert!(summary.contains(&"skipped: 2 worktree.add wt".to_owned()));
        assert!(summary.contains(&"skipped: 3 summon".to_owned()));
        assert!(
            summary.contains(
                &"left behind: the worktree at /w/proj-feat-x (branch \"feat/x\"), its setup may be incomplete"
                    .to_owned()
            ),
            "{summary:?}"
        );
        assert!(
            summary
                .iter()
                .any(|line| line.starts_with("gone: the branch \"feat/x\" in /w/proj"))
        );
        let footer = run
            .account()
            .outcome_line(Words::Necromancer, true)
            .unwrap_or_default();
        assert!(footer.starts_with("Spell 'X' failed at step 1/3 (run): exited with status 3; 2 skipped; left behind: the worktree at"));
        assert!(
            footer.contains("; 1 gone — S shows the transcript"),
            "{footer}"
        );
    }

    #[test]
    fn a_step_refused_before_any_effect_leaves_the_history_to_the_previous_cast() {
        let mut run = spell();
        let (one, _) = started(&mut run);
        assert!(!run.attempted());
        run.settle(
            one,
            StepReport::Refused {
                reason: "could not create its result file: denied".to_owned(),
            },
        );
        assert_eq!(
            run.next_step(),
            NextStep::Settled(StepsOutcome::Failed {
                at: StepIndex::new(1),
                of: 3
            })
        );
        assert_eq!(
            run.refused_before_effect(),
            Some("could not create its result file: denied")
        );
    }

    #[test]
    fn a_result_nobody_published_fails_its_consumer_with_the_complete_located_finding() {
        let mut run = spell();
        let (one, _) = started(&mut run);
        run.effect_attempted(one);
        run.settle(
            one,
            StepReport::Ran {
                results: Vec::new(),
                line: "exited with status 0".to_owned(),
                made: Vec::new(),
            },
        );
        let NextStep::Refused { index, reason } = run.next_step() else {
            panic!("the consumer refuses")
        };
        assert_eq!(index, StepIndex::new(2));
        assert_eq!(
            reason,
            "x.toml:11: `name` uses `{steps.lookup.branch}`, which step lookup did not produce — make step lookup write branch; this value came from an earlier step's results and was checked only now"
        );
        run.settle(index, StepReport::Refused { reason });
        assert_eq!(
            run.next_step(),
            NextStep::Settled(StepsOutcome::Failed {
                at: StepIndex::new(2),
                of: 3
            })
        );
        assert_eq!(
            run.refused_before_effect(),
            None,
            "step 1 attempted its effect"
        );
        assert_eq!(
            run.account().ended_line(StepIndex::new(2)),
            "step 2/3 worktree.add wt: failed before it started — x.toml:11: `name` uses `{steps.lookup.branch}`, which step lookup did not produce — make step lookup write branch; this value came from an earlier step's results and was checked only now"
        );
    }

    #[test]
    fn a_stop_between_steps_stops_the_next_one_and_never_starts_it() {
        let mut run = spell();
        let (one, _) = started(&mut run);
        run.effect_attempted(one);
        run.settle(
            one,
            StepReport::Ran {
                results: vec![(key("branch"), "b".to_owned())],
                line: "ok".to_owned(),
                made: Vec::new(),
            },
        );
        run.request_stop();
        assert_eq!(
            run.next_step(),
            NextStep::Settled(StepsOutcome::Stopped {
                at: StepIndex::new(2),
                of: 3
            })
        );
        let lines = run.account().summary_lines();
        assert!(
            lines.contains(&"stopped: 2 worktree.add wt".to_owned()),
            "{lines:?}"
        );
        assert!(lines.contains(&"left behind: nothing".to_owned()));
        let mut early = spell();
        early.request_stop();
        assert!(matches!(
            early.next_step(),
            NextStep::Settled(StepsOutcome::Stopped { .. })
        ));
    }

    #[test]
    fn the_environment_names_inputs_and_published_results_and_removes_the_legacy_names() {
        let mut run = spell();
        let (one, start) = started(&mut run);
        let StepStart::Run(first) = start else {
            panic!("a run")
        };
        assert!(
            first
                .environment
                .remove
                .contains(&"AGENTLEMANCER_OUTPUT".to_owned())
        );
        assert!(
            first
                .environment
                .remove
                .contains(&"AGENTLEMANCER_INPUT".to_owned())
        );
        assert_eq!(
            first.environment.remove_prefixes,
            ["AGENTLEMANCER_INPUT_", "AGENTLEMANCER_STEP_"]
        );
        run.settle(
            one,
            StepReport::Ran {
                results: vec![(key("branch"), "b".to_owned())],
                line: "ok".to_owned(),
                made: Vec::new(),
            },
        );
        let (two, _) = started(&mut run);
        run.settle(
            two,
            StepReport::Ran {
                results: vec![(key("path"), "/p".to_owned())],
                line: "ok".to_owned(),
                made: Vec::new(),
            },
        );
        assert!(
            run.environment().set.iter().any(|(name, value)| {
                name == "AGENTLEMANCER_STEP_LOOKUP_BRANCH" && value == "b"
            })
        );
        assert!(
            run.environment()
                .set
                .iter()
                .any(|(name, value)| { name == "AGENTLEMANCER_STEP_WT_PATH" && value == "/p" })
        );
    }

    use crate::spell::document::Located;

    /// A `summon` (claiming nothing) in a new tab, then a `pane` split right of it: the shape of
    /// worked (a); `claim` puts `focus = true` on the `pane`.
    fn layout_spell(claim: bool, prompt: Option<&str>, harness: &str) -> StepsRun {
        let steps = vec![
            StepDeclaration {
                index: StepIndex::new(1),
                id: Some(id("agent")),
                line: SourceLine::new(5),
                body: StepBody::Summon {
                    harness: field(harness, 6),
                    cwd: field("/w/x", 7),
                    layout: Some(StepLayout::Tab),
                    title: None,
                    prompt: prompt.map(|text| field(text, 8)),
                    focus: false,
                },
            },
            StepDeclaration {
                index: StepIndex::new(2),
                id: None,
                line: SourceLine::new(10),
                body: StepBody::Pane {
                    command: Located::new("make build".to_owned(), SourceLine::new(11)),
                    cwd: None,
                    layout: StepLayout::Split {
                        anchor: Located::new(id("agent"), SourceLine::new(13)),
                        direction: SplitDirection::Right,
                        percent: SplitPercent::new(40),
                    },
                    title: None,
                    then: PaneThen::KeepShell,
                    focus: claim,
                },
            },
        ];
        StepsRun::new(AnsweredSpell {
            definition: SpellDefinition {
                source: SpellId::new(PathBuf::from("/spells/x.toml")),
                name: SpellName::from_authored("X"),
                key: None,
                glyph: None,
                inputs: Vec::new(),
                steps,
            },
            answers: Vec::new(),
            context: CastContext {
                project: None,
                legacy: crate::spell::SpellContext::default(),
                inherited: BTreeMap::new(),
                spells_dir: PathBuf::from("/spells"),
            },
            words: Words::Necromancer,
        })
    }

    fn ran(pane: u64, hosted: bool) -> StepReport {
        StepReport::Ran {
            results: vec![(key("pane"), pane.to_string())],
            line: "opened".to_owned(),
            made: vec![if hosted {
                LeftoverKind::HostedPane {
                    pane: PaneId::new(pane),
                    folder: PathBuf::from("/w/x"),
                }
            } else {
                LeftoverKind::Pane {
                    pane: PaneId::new(pane),
                    harness: HarnessKind::ClaudeCode,
                    folder: PathBuf::from("/w/x"),
                }
            }],
        }
    }

    #[test]
    fn a_split_opens_beside_its_anchors_published_pane_and_a_tab_takes_the_spells_name() {
        let mut run = layout_spell(false, None, "claude");
        let (one, start) = started(&mut run);
        let StepStart::Summon(agent) = start else {
            panic!("a summon")
        };
        assert_eq!(agent.layout, Some(LayoutStart::Tab));
        assert_eq!(
            agent.title,
            TitleStart::Default {
                spell: SpellName::from_authored("X")
            }
        );
        assert_eq!(agent.prompt, None);
        assert!(run.settle(one, ran(7, false)));
        let (two, start) = started(&mut run);
        let StepStart::Pane(pane) = start else {
            panic!("a pane")
        };
        assert_eq!(
            pane.layout,
            LayoutStart::Split {
                anchor: PaneId::new(7),
                anchor_step: id("agent"),
                direction: SplitDirection::Right,
                percent: SplitPercent::new(40),
            }
        );
        assert_eq!(
            pane.title,
            TitleStart::None,
            "a split keeps its anchor's tab"
        );
        assert_eq!(
            pane.cwd,
            PathBuf::from("/spells"),
            "the spells folder by default"
        );
        assert_eq!(pane.then, PaneThen::KeepShell);
        assert!(run.settle(two, ran(8, true)));
    }

    #[test]
    fn the_final_focus_is_the_last_claim_else_the_last_agent_else_the_last_pane() {
        for (claim, target, step, why) in [
            (false, 7, 1, FocusWhy::LastAgent),
            (true, 8, 2, FocusWhy::Claimed),
        ] {
            let mut run = layout_spell(claim, None, "omp");
            let (one, _) = started(&mut run);
            run.settle(one, ran(7, false));
            let (two, _) = started(&mut run);
            run.settle(two, ran(8, true));
            let NextStep::Focus { target: found } = run.next_step() else {
                panic!("a finished Spell with a pane focuses one")
            };
            assert_eq!(
                (found.pane, found.step, found.why),
                (PaneId::new(target), StepIndex::new(step), why)
            );
            assert_eq!(run.next_step(), NextStep::Waiting, "the focus is awaited");
            run.focused(FocusOutcome::Focused);
            assert_eq!(
                run.next_step(),
                NextStep::Settled(StepsOutcome::Finished { steps: 2 })
            );
            let line = run.account().focus.as_ref().map(FocusRecord::line);
            assert_eq!(
                line,
                Some(format!(
                    "focus: pane {target} (step {step}, {}) is its tab's active pane",
                    why.words()
                ))
            );
        }
        // No agent: the last pane opened.
        let steps = vec![StepDeclaration {
            index: StepIndex::new(1),
            id: None,
            line: SourceLine::new(5),
            body: StepBody::Pane {
                command: Located::new("true".to_owned(), SourceLine::new(6)),
                cwd: None,
                layout: StepLayout::Window,
                title: None,
                then: PaneThen::Close,
                focus: false,
            },
        }];
        let mut run = layout_spell(false, None, "omp");
        run = StepsRun::new(AnsweredSpell {
            definition: SpellDefinition {
                steps,
                ..run.spell.definition.clone()
            },
            ..run.spell.clone()
        });
        let (one, _) = started(&mut run);
        run.settle(one, ran(3, true));
        let NextStep::Focus { target } = run.next_step() else {
            panic!("the last pane is focused")
        };
        assert_eq!(target.why, FocusWhy::LastPane);
    }

    #[test]
    fn a_stop_asked_while_the_last_step_ran_applies_no_focus_and_keeps_the_steps_facts() {
        let mut run = layout_spell(true, None, "omp");
        let (one, _) = started(&mut run);
        run.settle(one, ran(7, false));
        let (two, _) = started(&mut run);
        run.request_stop();
        run.settle(two, ran(8, true));
        let NextStep::Observe { survivors } = run.next_step() else {
            panic!("a stop after the last Step observes what was made, and focuses nothing")
        };
        assert_eq!(survivors.len(), 2);
        run.observed(
            survivors
                .into_iter()
                .map(|what| Leftover {
                    what,
                    standing: Standing::Held,
                })
                .collect(),
            &[],
        );
        assert_eq!(
            run.next_step(),
            NextStep::Settled(StepsOutcome::Stopped {
                at: StepIndex::new(2),
                of: 2
            })
        );
        assert!(run.account().focus.is_none(), "no activation was applied");
        assert!(
            run.account()
                .steps
                .iter()
                .all(|entry| entry.status == StepStatus::Ran),
            "both Steps keep their settled facts"
        );
    }

    #[test]
    fn a_spell_that_opened_no_pane_focuses_nothing() {
        let mut run = spell();
        for _ in 0..3 {
            let (index, _) = started(&mut run);
            run.settle(
                index,
                StepReport::Ran {
                    results: vec![
                        (key("branch"), "b".to_owned()),
                        (key("path"), "/w/p".to_owned()),
                    ],
                    line: "ok".to_owned(),
                    made: Vec::new(),
                },
            );
        }
        assert_eq!(
            run.next_step(),
            NextStep::Settled(StepsOutcome::Finished { steps: 3 })
        );
        assert!(run.account().focus.is_none());
    }

    #[test]
    fn focus_is_said_done_only_for_an_accepted_activation_and_an_active_readback() {
        let other = Readback::Inactive {
            active: Some(PaneId::new(2)),
        };
        assert_eq!(
            focus_outcome(Ok(()), Readback::Active),
            FocusOutcome::Focused
        );
        for readback in [
            other.clone(),
            Readback::Inactive { active: None },
            Readback::Gone,
            Readback::Unreadable("why".to_owned()),
        ] {
            assert_eq!(
                focus_outcome(Ok(()), readback.clone()),
                FocusOutcome::NotFocused {
                    error: FocusError::Accepted,
                    readback
                }
            );
        }
        for readback in [
            Readback::Active,
            other,
            Readback::Inactive { active: None },
            Readback::Gone,
            Readback::Unreadable("why".to_owned()),
        ] {
            assert_eq!(
                focus_outcome(Err("activate-tab refused".to_owned()), readback.clone()),
                FocusOutcome::NotFocused {
                    error: FocusError::Refused("activate-tab refused".to_owned()),
                    readback
                }
            );
        }
    }

    #[test]
    fn an_unfocused_finish_says_what_was_asked_and_what_the_listing_shows() {
        let target = FinalFocus {
            pane: PaneId::new(7),
            step: StepIndex::new(2),
            why: FocusWhy::LastAgent,
        };
        let line = |activation: Result<(), String>, readback: Readback| {
            FocusRecord {
                target: target.clone(),
                outcome: focus_outcome(activation, readback),
            }
            .line()
        };
        let head = "focus: pane 7 (step 2, the last agent) was not focused: ";
        assert_eq!(
            line(
                Ok(()),
                Readback::Inactive {
                    active: Some(PaneId::new(9))
                }
            ),
            format!(
                "{head}WezTerm accepted the request, but the read-back does not show it done; pane 9 is its tab's active pane"
            )
        );
        assert_eq!(
            line(Err("no such tab".to_owned()), Readback::Active),
            format!(
                "{head}WezTerm refused to bring the pane to the front: no such tab; it is its tab's active pane, which does not show its tab in front"
            )
        );
        assert_eq!(
            line(Ok(()), Readback::Gone),
            format!(
                "{head}WezTerm accepted the request, but the read-back does not show it done; it is no longer listed"
            )
        );
        assert_eq!(
            line(Ok(()), Readback::Unreadable("list failed".to_owned())),
            format!(
                "{head}WezTerm accepted the request, but the read-back does not show it done; which pane is active is unknown: list failed"
            )
        );
    }

    #[test]
    fn a_not_focused_finish_is_a_partial_finish_in_the_footer_and_the_account_keeps_every_step() {
        let mut run = layout_spell(false, None, "omp");
        let (one, _) = started(&mut run);
        run.settle(one, ran(7, false));
        let (two, _) = started(&mut run);
        run.settle(two, ran(8, true));
        let NextStep::Focus { .. } = run.next_step() else {
            panic!("focus")
        };
        run.focused(focus_outcome(Ok(()), Readback::Gone));
        run.next_step();
        let record = run.account();
        assert_eq!(
            record.outcome_line(Words::Necromancer, true).as_deref(),
            Some(
                "Spell 'X' finished: all 2 steps ran, but pane 7 was not focused — S shows the transcript"
            )
        );
        assert_eq!(
            record.outcome_line(Words::Plain, false).as_deref(),
            Some("script 'X' finished — pane 7 not focused")
        );
        assert!(
            record
                .steps
                .iter()
                .all(|entry| entry.status == StepStatus::Ran)
        );
    }

    /// A Spell of exactly one hosted-pane Step.
    fn one_step_spell() -> StepsRun {
        StepsRun::new(AnsweredSpell {
            definition: SpellDefinition {
                source: SpellId::new(PathBuf::from("/spells/x.toml")),
                name: SpellName::from_authored("X"),
                key: None,
                glyph: None,
                inputs: Vec::new(),
                steps: vec![StepDeclaration {
                    index: StepIndex::new(1),
                    id: None,
                    line: SourceLine::new(5),
                    body: StepBody::Pane {
                        command: Located::new("make build".to_owned(), SourceLine::new(6)),
                        cwd: None,
                        layout: StepLayout::Tab,
                        title: None,
                        then: PaneThen::KeepShell,
                        focus: true,
                    },
                }],
            },
            answers: Vec::new(),
            context: CastContext {
                project: None,
                legacy: crate::spell::SpellContext::default(),
                inherited: BTreeMap::new(),
                spells_dir: PathBuf::from("/spells"),
            },
            words: Words::Necromancer,
        })
    }

    #[test]
    fn a_one_step_spell_says_its_one_step_ran_and_two_steps_keep_all_n() {
        let mut run = one_step_spell();
        let (one, _) = started(&mut run);
        run.settle(one, ran(7, true));
        let NextStep::Focus { .. } = run.next_step() else {
            panic!("focus")
        };
        run.focused(focus_outcome(Ok(()), Readback::Gone));
        run.next_step();
        let record = run.account();
        assert_eq!(
            record.outcome_line(Words::Necromancer, true).as_deref(),
            Some(
                "Spell 'X' finished: its one step ran, but pane 7 was not focused — S shows the transcript"
            )
        );
        assert_eq!(
            record.outcome_line(Words::Plain, false).as_deref(),
            Some("script 'X' finished — pane 7 not focused"),
            "the compact forms are unchanged"
        );
        let mut run = one_step_spell();
        let (one, _) = started(&mut run);
        run.settle(one, ran(7, true));
        let NextStep::Focus { .. } = run.next_step() else {
            panic!("focus")
        };
        run.focused(focus_outcome(Ok(()), Readback::Active));
        run.next_step();
        let record = run.account();
        assert_eq!(
            record.outcome_line(Words::Plain, true).as_deref(),
            Some("script 'X' finished: its one step ran")
        );
        assert_eq!(
            record.outcome_line(Words::Necromancer, false).as_deref(),
            Some("Spell 'X' finished")
        );
    }

    #[test]
    fn a_stopped_spell_reports_each_arrivals_observed_focus_and_applies_none() {
        let mut run = layout_spell(false, None, "omp");
        let (one, _) = started(&mut run);
        run.settle(one, ran(7, false));
        let (two, _) = started(&mut run);
        run.settle(
            two,
            StepReport::Failed {
                reason: "WezTerm did not start the pane".to_owned(),
                made: vec![LeftoverKind::HostedPane {
                    pane: PaneId::new(8),
                    folder: PathBuf::from("/w/x"),
                }],
            },
        );
        let NextStep::Observe { survivors } = run.next_step() else {
            panic!("two arrivals are observed")
        };
        assert_eq!(survivors.len(), 2);
        run.observed(
            survivors
                .into_iter()
                .map(|what| Leftover {
                    what,
                    standing: Standing::Held,
                })
                .collect(),
            &[
                (PaneId::new(8), PaneFocus::Active),
                (PaneId::new(7), PaneFocus::Inactive),
            ],
        );
        let NextStep::Settled(StepsOutcome::Failed { .. }) = run.next_step() else {
            panic!("failed")
        };
        let summary = run.account().summary_lines();
        let focus: Vec<&String> = summary
            .iter()
            .filter(|line| line.starts_with("focus:"))
            .collect();
        assert_eq!(
            focus,
            [
                "focus: not applied — the Spell did not finish; pane 7 (step 1) is not its tab's active pane",
                "focus: not applied — the Spell did not finish; pane 8 (step 2) is its tab's active pane"
            ],
            "step order, one per arrival: {summary:?}"
        );
        assert!(
            summary
                .iter()
                .any(|line| line == "left behind: pane 8 (its command in /w/x)")
        );
        assert!(run.account().focus.is_none(), "nothing was focused");
    }

    #[test]
    fn an_unreadable_observation_says_unknown_for_every_arrival() {
        let observed = ObservedFocus {
            step: StepIndex::new(1),
            pane: PaneId::new(7),
            focus: PaneFocus::Unknown("list failed".to_owned()),
        };
        assert_eq!(
            observed.words(),
            "focus: not applied — the Spell did not finish; pane 7 (step 1) — which pane is active is unknown: list failed"
        );
        let gone = ObservedFocus {
            focus: PaneFocus::NotListed,
            ..observed
        };
        assert!(
            gone.words()
                .ends_with("pane 7 (step 1) is no longer listed")
        );
    }

    fn claude_judge(kind: HarnessKind, prompt: &str) -> Option<crate::ports::PromptRefusal> {
        (kind == HarnessKind::ClaudeCode && prompt == "update")
            .then_some(crate::ports::PromptRefusal::CommandName)
    }

    #[test]
    fn the_consumer_judges_the_harness_and_prompt_pair_before_the_step_starts() {
        let mut run = layout_spell(false, Some("update"), "claude").with_prompt_judge(claude_judge);
        let NextStep::Refused { index, reason } = run.next_step() else {
            panic!("a refused pair is not started")
        };
        assert_eq!(index, StepIndex::new(1));
        assert_eq!(
            reason,
            "x.toml:8: `prompt` \"update\" is the name of a claude command, which claude would run instead of starting a session — write more than that name, or remove prompt; this value came from an earlier step's results and was checked only now"
        );
        let mut fine =
            layout_spell(false, Some("update please"), "claude").with_prompt_judge(claude_judge);
        let (_, start) = started(&mut fine);
        let StepStart::Summon(agent) = start else {
            panic!("a summon")
        };
        assert_eq!(
            agent.prompt.as_ref().map(SummonPrompt::as_str),
            Some("update please")
        );
    }

    use std::path::PathBuf;

    // ── the Final focus read-back (ADR-0057) ─────────────────────────────────────────────────────

    use crate::domain::{TabId, WindowId};

    /// A pane of the listing: `active` in its own tab.
    fn listed(pane: u64, tab: u64, window: u64, active: bool) -> PaneObservation {
        PaneObservation {
            pane: PaneId::new(pane),
            tab: TabId::new(tab),
            window: WindowId::new(window),
            workspace: crate::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: None,
            tty: None,
            tab_title: None,
            is_active: active,
            is_zoomed: false,
            pane_title: None,
        }
    }

    const TARGET: PaneId = PaneId::new(12);

    #[test]
    fn a_sample_is_shown_only_when_the_pane_is_active_and_no_client_names_another_pane_of_its_window()
     {
        // Target 12 in tab 2 of window 1; pane 11 shares the window (tab 1); pane 30 is another window's.
        let listing = Ok(vec![
            listed(11, 1, 1, true),
            listed(12, 2, 1, true),
            listed(30, 5, 2, true),
        ]);
        let classify = |client| classify_sample(TARGET, &listing, &client);
        assert_eq!(classify(FocusReading::Known(TARGET)), Sample::Shown);
        for quiet in [
            FocusReading::NoClients,
            FocusReading::NoFocusField,
            FocusReading::Ambiguous,
            FocusReading::Unreachable,
        ] {
            assert_eq!(
                classify(quiet),
                Sample::Shown,
                "{quiet:?} rules nothing out"
            );
        }
        assert_eq!(
            classify(FocusReading::Known(PaneId::new(11))),
            Sample::ClientElsewhere(PaneId::new(11)),
            "a client showing another pane of the target's own window: the focus was lost"
        );
        assert_eq!(
            classify(FocusReading::Known(PaneId::new(30))),
            Sample::Shown,
            "another window's pane is the cross-window state the raise exists to change"
        );
        assert_eq!(
            classify(FocusReading::Known(PaneId::new(99))),
            Sample::Shown,
            "a pane the listing does not hold rules nothing out"
        );
    }

    #[test]
    fn a_sample_not_active_gone_or_unread_says_which() {
        let hidden = Ok(vec![listed(7, 2, 1, true), listed(12, 2, 1, false)]);
        assert_eq!(
            classify_sample(TARGET, &hidden, &FocusReading::Known(TARGET)),
            Sample::Hidden {
                active: Some(PaneId::new(7))
            }
        );
        let none_active = Ok(vec![listed(12, 2, 1, false)]);
        assert_eq!(
            classify_sample(TARGET, &none_active, &FocusReading::NoClients),
            Sample::Hidden { active: None }
        );
        let gone = Ok(vec![listed(7, 2, 1, true)]);
        assert_eq!(
            classify_sample(TARGET, &gone, &FocusReading::NoClients),
            Sample::Gone
        );
        let failed: Result<Vec<PaneObservation>, String> = Err("list timed out".to_owned());
        assert_eq!(
            classify_sample(TARGET, &failed, &FocusReading::NoClients),
            Sample::Unreadable("list timed out".to_owned())
        );
    }

    fn shown(count: usize) -> Vec<Sample> {
        vec![Sample::Shown; count]
    }

    fn away() -> Sample {
        Sample::Hidden {
            active: Some(PaneId::new(11)),
        }
    }

    #[test]
    fn the_read_backs_aggregate_in_the_designs_order() {
        let n = FOCUS_SAMPLES as usize;
        assert_eq!(readback_of(&shown(n)), Readback::Active);
        assert_eq!(
            readback_of(&shown(9)),
            Readback::Incomplete { taken: 9, of: 15 },
            "all shown but too few begun in time"
        );
        assert_eq!(readback_of(&[]), Readback::Incomplete { taken: 0, of: 15 });
        assert_eq!(
            readback_of(&vec![away(); 4]),
            Readback::Inactive {
                active: Some(PaneId::new(11))
            },
            "none shown: the last one's reading"
        );
        let mut lost = shown(6);
        lost.extend(vec![away(); 9]);
        assert_eq!(
            readback_of(&lost),
            Readback::Lost {
                held: 6,
                of: 15,
                then: Box::new(Readback::Inactive {
                    active: Some(PaneId::new(11))
                })
            }
        );
        let mut late = vec![away(); 3];
        late.extend(shown(12));
        assert_eq!(readback_of(&late), Readback::Late { from: 4, of: 15 });
        let mut flicker = shown(5);
        flicker.extend(vec![away(); 2]);
        flicker.extend(shown(8));
        assert_eq!(
            readback_of(&flicker),
            Readback::Flickered {
                shown: 13,
                of: 15,
                changes: 2
            }
        );
        let mut elsewhere = shown(2);
        elsewhere.extend(vec![Sample::ClientElsewhere(PaneId::new(11)); 3]);
        elsewhere.push(Sample::Gone);
        assert_eq!(
            readback_of(&elsewhere),
            Readback::Lost {
                held: 5,
                of: 6,
                then: Box::new(Readback::Gone)
            },
            "a client reading is not the listing: listed active for five, then gone"
        );
    }

    #[test]
    fn only_fifteen_agreeing_read_backs_and_an_accepted_activation_are_focused() {
        let n = FOCUS_SAMPLES as usize;
        assert_eq!(
            focus_outcome(Ok(()), readback_of(&shown(n))),
            FocusOutcome::Focused
        );
        let mut lost = shown(14);
        lost.push(away());
        assert!(matches!(
            focus_outcome(Ok(()), readback_of(&lost)),
            FocusOutcome::NotFocused {
                error: FocusError::Accepted,
                readback: Readback::Lost {
                    held: 14,
                    of: 15,
                    ..
                }
            }
        ));
    }

    #[test]
    fn a_not_held_final_focus_names_how_it_was_lost_in_the_transcripts_words() {
        let target = FinalFocus {
            pane: TARGET,
            step: StepIndex::new(2),
            why: FocusWhy::LastPane,
        };
        let line = |samples: &[Sample]| {
            FocusRecord {
                target: target.clone(),
                outcome: focus_outcome(Ok(()), readback_of(samples)),
            }
            .line()
        };
        let head = "focus: pane 12 (step 2, the last pane) was not focused: WezTerm accepted the request, but the read-back does not show it done; ";
        let then = |tail: Sample| {
            let mut samples = shown(5);
            samples.extend(vec![tail; 10]);
            line(&samples)
        };
        assert_eq!(
            then(away()),
            format!(
                "{head}it was its tab's active pane in the first 5 of 15 read-backs, then pane 11 was"
            )
        );
        assert_eq!(
            then(Sample::Hidden { active: None }),
            format!(
                "{head}it was its tab's active pane in the first 5 of 15 read-backs, then its tab had no active pane"
            )
        );
        assert_eq!(
            then(Sample::Gone),
            format!(
                "{head}it was its tab's active pane in the first 5 of 15 read-backs, then it was no longer listed"
            )
        );
        assert_eq!(
            then(Sample::ClientElsewhere(PaneId::new(11))),
            format!(
                "{head}it was its tab's active pane in all 15 read-backs, but its client showed pane 11 of its window from read-back 6 to the last"
            )
        );
        assert_eq!(
            then(Sample::Unreadable("list failed".to_owned())),
            format!(
                "{head}every one of the 5 of 15 read-backs that could be read showed it its tab's active pane, but 10 could not be read: list failed"
            )
        );
        let mut late = vec![away(); 3];
        late.extend(shown(12));
        assert_eq!(
            line(&late),
            format!("{head}it was not its tab's active pane until read-back 4 of 15")
        );
        let mut flicker = shown(5);
        flicker.extend(vec![away(); 2]);
        flicker.extend(shown(8));
        assert_eq!(
            line(&flicker),
            format!(
                "{head}it was its tab's active pane in 13 of 15 read-backs and changed 2 times"
            )
        );
        assert_eq!(
            line(&vec![Sample::ClientElsewhere(PaneId::new(11)); 3]),
            format!(
                "{head}it was its tab's active pane in all 3 read-backs, but its client showed pane 11 of its window in every one"
            )
        );
        assert_eq!(
            line(&shown(9)),
            format!("{head}only 9 of 15 read-backs were begun in time")
        );
    }

    fn elsewhere(pane: u64) -> Sample {
        Sample::ClientElsewhere(PaneId::new(pane))
    }

    #[test]
    fn a_client_that_caught_up_and_stayed_is_focused() {
        // The issue's recorded sequence: sample 1 the client in the cockpit's pane of the same window, 2–15 shown.
        let mut recorded = vec![elsewhere(2)];
        recorded.extend(shown(14));
        assert_eq!(readback_of(&recorded), Readback::Active);
        assert_eq!(
            focus_outcome(Ok(()), readback_of(&recorded)),
            FocusOutcome::Focused
        );
        // A leading run of several panes, then agreement to the last.
        let mut leading = vec![elsewhere(2), elsewhere(3), elsewhere(2)];
        leading.extend(shown(12));
        assert_eq!(readback_of(&leading), Readback::Active);
        // Agreement that is too short is incomplete, not focused.
        let mut short = vec![elsewhere(2)];
        short.extend(shown(5));
        assert_eq!(
            readback_of(&short),
            Readback::Incomplete { taken: 6, of: 15 }
        );
    }

    #[test]
    fn a_client_that_persists_rules_the_focus_out_and_is_named() {
        assert_eq!(
            readback_of(&vec![elsewhere(2); 15]),
            Readback::ClientStayed {
                pane: PaneId::new(2),
                from: 1,
                of: 15
            }
        );
        let mut late_client = shown(5);
        late_client.extend(vec![elsewhere(9); 10]);
        assert_eq!(
            readback_of(&late_client),
            Readback::ClientStayed {
                pane: PaneId::new(9),
                from: 6,
                of: 15
            },
            "from some sample to the last"
        );
        let mut changed_pane = vec![elsewhere(2); 4];
        changed_pane.extend(vec![elsewhere(9); 4]);
        assert!(matches!(
            readback_of(&changed_pane),
            Readback::ClientStayed { from: 5, of: 8, .. }
        ));
        let mut wavered = shown(3);
        wavered.extend([elsewhere(2), elsewhere(2)]);
        wavered.extend(shown(10));
        assert_eq!(
            readback_of(&wavered),
            Readback::ClientWavered {
                elsewhere: 2,
                of: 15,
                changes: 2
            }
        );
        let mut hidden_first = vec![away()];
        hidden_first.extend(vec![elsewhere(2); 2]);
        assert_eq!(
            readback_of(&hidden_first),
            Readback::Late { from: 2, of: 3 },
            "a listing that did not show it active decides before any client"
        );
    }

    #[test]
    fn unreadable_listings_are_counted_aside_and_never_a_change() {
        let unread = |why: &str| Sample::Unreadable(why.to_owned());
        assert_eq!(
            readback_of(&[unread("a"), Sample::Shown]),
            Readback::Partial {
                unread: 1,
                of: 2,
                why: "a".to_owned(),
                rest: None
            }
        );
        assert_eq!(
            readback_of(&[Sample::Shown, unread("a"), Sample::Shown]),
            Readback::Partial {
                unread: 1,
                of: 3,
                why: "a".to_owned(),
                rest: None
            },
            "a gap in the middle is no flicker"
        );
        assert_eq!(
            readback_of(&[away(), unread("b")]),
            Readback::Partial {
                unread: 1,
                of: 2,
                why: "b".to_owned(),
                rest: Some(Box::new(Readback::Inactive {
                    active: Some(PaneId::new(11))
                }))
            }
        );
        let mut suffix = shown(14);
        suffix.push(unread("last"));
        assert_eq!(
            readback_of(&suffix),
            Readback::Partial {
                unread: 1,
                of: 15,
                why: "last".to_owned(),
                rest: None
            },
            "fourteen agreeing read-backs and one unread are never Active"
        );
        assert_eq!(
            readback_of(&[unread("x"), unread("y")]),
            Readback::Unreadable("y".to_owned())
        );
        // Counts are over the readable ones: shown, gap, gone, gap.
        assert_eq!(
            readback_of(&[Sample::Shown, unread("x"), Sample::Gone, unread("y")]),
            Readback::Partial {
                unread: 2,
                of: 4,
                why: "y".to_owned(),
                rest: Some(Box::new(Readback::Lost {
                    held: 1,
                    of: 2,
                    then: Box::new(Readback::Gone)
                }))
            }
        );
    }

    #[test]
    fn a_refused_activation_is_not_focused_whatever_the_read_back() {
        let mut recorded = vec![elsewhere(2)];
        recorded.extend(shown(14));
        for samples in [recorded, shown(15), vec![elsewhere(2); 15], Vec::new()] {
            let outcome = focus_outcome(Err("refused".to_owned()), readback_of(&samples));
            assert!(matches!(
                outcome,
                FocusOutcome::NotFocused {
                    error: FocusError::Refused(_),
                    ..
                }
            ));
        }
    }

    /// Which claim of a not-focused clause each sample can witness (the words never say what no sample observed).
    #[test]
    fn every_clause_is_witnessed_by_the_samples_it_came_from() {
        let alphabet = [
            Sample::Shown,
            elsewhere(2),
            elsewhere(9),
            away(),
            Sample::Hidden { active: None },
            Sample::Gone,
            Sample::Unreadable("why".to_owned()),
        ];
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut sequences: Vec<Vec<Sample>> = Vec::new();
        for length in 1..=4_usize {
            let mut index = vec![0_usize; length];
            loop {
                sequences.push(index.iter().map(|i| alphabet[*i].clone()).collect());
                let mut at = 0;
                while at < length {
                    index[at] += 1;
                    if index[at] < alphabet.len() {
                        break;
                    }
                    index[at] = 0;
                    at += 1;
                }
                if at == length {
                    break;
                }
            }
        }
        for _ in 0..256 {
            let samples = (0..15)
                .map(|_| {
                    let pick = usize::try_from(next() % 11).unwrap_or(0);
                    alphabet[pick.min(alphabet.len() - 1)].clone()
                })
                .collect();
            sequences.push(samples);
        }
        for samples in sequences {
            let words = readback_of(&samples).words();
            let readable_not_active = samples
                .iter()
                .any(|s| matches!(s, Sample::Hidden { .. } | Sample::Gone));
            let client = samples
                .iter()
                .any(|s| matches!(s, Sample::ClientElsewhere(_)));
            let unread = samples.iter().any(|s| matches!(s, Sample::Unreadable(_)));
            let context = format!("{samples:?}: {words}");
            if words.contains("not its tab's active pane") || words.contains("in the first") {
                assert!(readable_not_active || client, "{context}");
            }
            if words.contains("until read-back") {
                assert!(readable_not_active, "{context}");
            }
            if words.contains("no longer listed") {
                assert!(samples.contains(&Sample::Gone), "{context}");
            }
            if words.contains("no active pane") || words.contains("had no active pane") {
                assert!(
                    samples.contains(&Sample::Hidden { active: None }),
                    "{context}"
                );
            }
            if words.contains("could not be read")
                || words.contains("which pane is active is unknown")
            {
                assert!(unread, "{context}");
            }
            if words.contains("its client show") {
                assert!(client, "{context}");
            }
            if !readable_not_active {
                assert!(!words.contains("not its tab's active pane"), "{context}");
                assert!(!words.contains("in the first"), "{context}");
            }
        }
    }
}

//! `gentle summon <harness> <folder> [--tab]` — a Harness's agent started in a folder, landing with
//! its worktree (`ADR-0042`, rulings L7 and L23).
//!
//! The cockpit's Summon from the command line: the Harness's own `summon_argv` with the
//! `[programs]` paths, through the login-shell wrapper (`ADR-0010`), placed by
//! [`agentlemancer_core::landing`]: no place → a new tab at the folder (titled `ψ <short name>` for a
//! worktree); one place → a split beside it; several → beside the pane this ran in when it is
//! one of them, else the first in tab order; `--tab` → a new tab. The new pane is activated, and
//! when it landed in another window the `WezTerm` bridge is asked to raise it (`ADR-0036`).
//!
//! Nothing is typed into any pane, no agent is replaced, and nothing is written to the data dir:
//! the events root is only named. **The outcome rule** (`ADR-0042`): a spawn that did not end
//! cleanly is never read as "nothing was started" from its error alone — the panes are listed
//! again and what that shows is reported; a listing that fails is reported as unknown.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use agentlemancer_agents::hook;
use agentlemancer_core::domain::{HarnessKind, InertText, PaneId, Placement};
use agentlemancer_core::landing::{
    Chosen, Landing, LandingPane, PlaceScope, places, summon_landing, worktree_tab_title,
};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::ports::{
    LayoutAt, LayoutProgram, LayoutSpawn, MuxError, PaneObservation, SpawnProgram, SpawnSpec,
    SplitDirection, SplitPlacement, SummonPrompt,
};
use agentlemancer_core::reconcile::crypt_title;
use agentlemancer_core::short_name::{short_name, worktree_prefix};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_system::wezterm::WEZTERM_PANE_VAR;
use agentlemancer_system::worktree_probe::WorktreeProbe;

use crate::{config, paths, project};

/// The instant stamped on the probe's failures: this command runs no lanes.
const AT: ElapsedMillis = ElapsedMillis::new(0);

/// A foreign value minted inert at its interpolation.
fn inert(value: &str) -> String {
    InertText::from_untrusted(value).as_str().to_owned()
}

/// A path, lossy first, then inert.
fn shown(path: &Path) -> String {
    inert(&path.to_string_lossy())
}

/// Runs `gentle summon`.
///
/// # Errors
///
/// Every refusal before the spawn (each says nothing was started), a spawn that did not end
/// cleanly (reported from a fresh listing), and a summon that started an agent but was not
/// activated or not titled.
pub(crate) fn run(harness: HarnessKind, folder: &Path, new_tab: bool) -> anyhow::Result<()> {
    let loaded = config::load(&paths::config_path()?)?;
    let folder = resolve_folder(folder)?;
    let invoking = invoking_pane(std::env::var(WEZTERM_PANE_VAR).ok().as_deref())?;
    let mux = crate::wezterm_mux();
    let panes = mux.list_panes().map_err(|error| {
        anyhow::anyhow!(
            "could not reach WezTerm ({}) — gentle summon runs inside WezTerm; nothing was started",
            inert(&error.to_string())
        )
    })?;
    let Some(invoker) = panes.iter().find(|pane| pane.pane == invoking) else {
        anyhow::bail!(
            "pane {} (from ${WEZTERM_PANE_VAR}) is not among WezTerm's panes — nothing was started",
            invoking.as_u64()
        );
    };
    let token = hook::harness_token(harness);
    let events_root = paths::data_dir()
        .map(|data_dir| paths::events_root_in(&data_dir))
        .map_err(|error| prepare_failed(token, &error.to_string()))?;
    let adapter = crate::harnesses::adapter_for(harness, &events_root, &loaded.config.programs)
        .map_err(|error| prepare_failed(token, &format!("{error:#}")))?;
    let landed = land(
        &LandRequest {
            cancel: None,
            mux: mux.as_ref(),
            adapter: adapter.as_ref(),
            token,
            folder: &folder,
            panes: &panes,
            hide: &loaded.hide,
            preferred: Some(invoking),
            new_tab,
            words: loaded.config.words(),
            prompt: None,
            default_title: None,
        },
        &mut || {},
    );
    match landed {
        Landed::Refused(error) => Err(error),
        Landed::SpawnFailed { line, .. } => anyhow::bail!("{line}"),
        Landed::Stopped => {
            anyhow::bail!("stopped before the pane was started — nothing was started")
        }
        Landed::Started {
            head,
            faults,
            beside_window,
            newcomer,
        } => {
            if !faults.is_empty() {
                anyhow::bail!("{head} — but {}", faults.join("; and "));
            }
            let raise = match beside_window {
                Some(window) if window != invoker.window => {
                    raise_words(raise_other_window(newcomer))
                }
                Some(_) | None => String::new(),
            };
            let _ = writeln!(crate::terminal::stdout(), "agentlemancer: {head}{raise}");
            Ok(())
        }
    }
}

/// What [`land`] needs, all of it already in hand: nothing here is read or created.
pub(crate) struct LandRequest<'a> {
    /// The mux the spawn goes through.
    pub(crate) mux: &'a dyn agentlemancer_core::ports::Mux,
    /// The Harness's adapter (its `summon_argv` is the command).
    pub(crate) adapter: &'a dyn agentlemancer_core::ports::HarnessAdapter,
    /// The Harness's frozen token, for the words.
    pub(crate) token: &'static str,
    /// The folder, absolute.
    pub(crate) folder: &'a Path,
    /// The mux's listing taken just before.
    pub(crate) panes: &'a [PaneObservation],
    /// `[worktrees] hide`.
    pub(crate) hide: &'a crate::hide::HideSet,
    /// The pane to land beside when it is one of the places.
    pub(crate) preferred: Option<PaneId>,
    /// `--tab`: a new tab whatever the places.
    pub(crate) new_tab: bool,
    /// The configured vocabulary.
    pub(crate) words: Words,
    /// A Spell's stop request, checked immediately before the spawn; `gentle summon` has none.
    pub(crate) cancel: Option<&'a agentlemancer_core::ports::CancelRequest>,
    /// A Spell's `summon` prompt, owned: the adapter builds its argument; `gentle summon` has none.
    pub(crate) prompt: Option<SummonPrompt>,
    /// The title of a new tab outside a worktree: the Spell's name; `gentle summon` and the cockpit
    /// have none.
    pub(crate) default_title: Option<InertText>,
}

/// How a landing ended (`ADR-0042`'s outcome rule, `ADR-0057`).
pub(crate) enum Landed {
    /// Refused before the spawn: nothing was started (the scope could not be read).
    Refused(anyhow::Error),
    /// The spawn was attempted and did not end cleanly: told from a fresh listing.
    SpawnFailed {
        /// The line, with what the listing shows.
        line: String,
        /// What appeared since, split by whether its cwd is known to lie inside the folder; the
        /// listing's failure (raw, to be made inert by its consumer) when it could not be read
        /// (what appeared is then unknown, never none).
        appeared: Result<Appeared, String>,
    },
    /// A stop was requested before the spawn was issued: nothing was started and nothing was
    /// attempted (`ADR-0057`).
    Stopped,
    /// A pane started.
    Started {
        /// `summoned claude in <folder>: pane 7, <where>`.
        head: String,
        /// Activation and title faults, read back; empty when it landed cleanly.
        faults: Vec<String>,
        /// The window of the place it landed beside, when it landed beside one.
        beside_window: Option<agentlemancer_core::domain::WindowId>,
        /// The new pane.
        newcomer: PaneId,
    },
}

/// What [`plan_landing`] decided — everything a landing needs that is pure of the spawn.
pub(crate) struct LandingPlan {
    /// The spawn the plan asks for.
    spec: SpawnSpec,
    /// Where it lands, from L7's places.
    landing: Landing,
    /// The new tab's title: `ψ <short>` in a worktree, else the request's default.
    title: Option<InertText>,
    /// The words every outcome line opens with.
    summary: Summary,
    /// Where the new pane goes, in words.
    place: String,
}

/// `gentle summon`'s first half, shared with a Spell's `summon` Step: the scope and title, L7's
/// places and the spawn of the Harness's own `summon_argv` (with the request's prompt). Nothing
/// is spawned.
///
/// # Errors
///
/// The scope could not be read: nothing was started.
pub(crate) fn plan_landing(request: &LandRequest<'_>) -> anyhow::Result<LandingPlan> {
    let (scope, title) = scope_of(request.folder, request.hide)?;
    let observed: Vec<LandingPane> = request.panes.iter().map(LandingPane::observed).collect();
    let landing = summon_landing(
        &places(&scope, &observed),
        request.preferred,
        request.new_tab,
    );
    let spec = SpawnSpec {
        cwd: request.folder.to_path_buf(),
        program: SpawnProgram::Argv(request.adapter.summon_argv(request.prompt.as_ref())),
        placement: match landing {
            Landing::NewTab => Placement::NewTab,
            Landing::Beside { pane, .. } => Placement::AtPane(pane),
        },
    };
    let title = title.or_else(|| request.default_title.clone());
    let summary = Summary {
        verb: match request.words {
            Words::Necromancer => "summoned",
            Words::Plain => "started",
        },
        harness: request.token,
        folder: shown(request.folder),
        prompt_characters: request
            .prompt
            .as_ref()
            .map(|prompt| prompt.as_str().chars().count()),
    };
    let place = where_words(landing, title.as_ref());
    Ok(LandingPlan {
        spec,
        landing,
        title,
        summary,
        place,
    })
}

/// How the spawn is issued: `gentle summon`, the cockpit's Summon and Resurrect's `follow` the
/// pane to the front; a Spell's Step opens it quietly (its one activation is the final focus).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    /// `Mux::spawn`, which activates the arrival.
    Activating,
    /// `Mux::spawn_layout`, which activates nothing.
    Quiet,
}

/// `gentle summon`'s middle, shared with the cockpit: [`plan_landing`], the spawn of the Harness's
/// own `summon_argv`, [`settle_landing`] — the spawn's outcome rule, the activation and the title
/// read back. `attempt` is called immediately before the spawn is issued.
pub(crate) fn land(request: &LandRequest<'_>, attempt: &mut dyn FnMut()) -> Landed {
    land_by(request, attempt, Route::Activating)
}

/// [`land`] for a Spell's `summon` Step without `at`: the same plan and outcome rule, but the
/// arrival is opened with `spawn_layout` — nothing is activated and no window is raised before the
/// Spell's final focus.
pub(crate) fn land_quietly(request: &LandRequest<'_>, attempt: &mut dyn FnMut()) -> Landed {
    land_by(request, attempt, Route::Quiet)
}

fn land_by(request: &LandRequest<'_>, attempt: &mut dyn FnMut(), route: Route) -> Landed {
    let plan = match plan_landing(request) {
        Ok(plan) => plan,
        Err(error) => return Landed::Refused(error),
    };
    // A stop asked for before the effect (a Spell's `esc`) prevents the spawn; nothing was started.
    if request
        .cancel
        .is_some_and(agentlemancer_core::ports::CancelRequest::is_requested)
    {
        return Landed::Stopped;
    }
    attempt();
    let spawned = match route {
        Route::Activating => request.mux.spawn(&plan.spec),
        Route::Quiet => request.mux.spawn_layout(&LayoutSpawn {
            cwd: plan.spec.cwd.clone(),
            program: LayoutProgram::Agent(request.adapter.summon_argv(request.prompt.as_ref())),
            at: match plan.landing {
                Landing::NewTab => LayoutAt::NewTab,
                Landing::Beside { pane, .. } => LayoutAt::Split(SplitPlacement {
                    anchor: pane,
                    direction: SplitDirection::Right,
                    percent: None,
                }),
            },
        }),
    };
    settle_landing(request, &plan, spawned)
}

/// `gentle summon`'s second half: the spawn's outcome rule (a spawn that did not end cleanly is told
/// from a fresh listing), the activation fault and the title, read back.
pub(crate) fn settle_landing(
    request: &LandRequest<'_>,
    plan: &LandingPlan,
    spawned: Result<PaneId, MuxError>,
) -> Landed {
    let (spawned, not_activated) = match spawned {
        Ok(pane) => (pane, None),
        Err(MuxError::ArrivedButNotActivated { newcomer, reason }) => {
            (PaneId::new(newcomer), Some(reason))
        }
        Err(error) => {
            let appeared = request
                .mux
                .list_panes()
                .map(|after| appeared_since(request.folder, request.panes, &after));
            let line =
                failed_spawn_line(&error, &plan.summary.folder, &appeared, SpawnSubject::Agent);
            let appeared = appeared.map_err(|error| error.to_string());
            return Landed::SpawnFailed { line, appeared };
        }
    };
    let head = plan.summary.head(spawned, &plan.place);
    let mut faults = Vec::new();
    if let Some(reason) = not_activated
        && let Some(fault) = activation_fault(spawned, &reason, &request.mux.list_panes())
    {
        faults.push(fault);
    }
    if let (Landing::NewTab, Some(title)) = (plan.landing, &plan.title)
        && let Err(error) = request.mux.set_tab_title(spawned, title)
    {
        let titled = request.mux.list_panes().map(|after| {
            after.iter().any(|pane| {
                pane.pane == spawned && pane.tab_title.as_deref() == Some(title.as_str())
            })
        });
        if let Some(fault) = title_fault(title, &error, &titled) {
            faults.push(fault);
        }
    }
    let beside_window = match plan.landing {
        Landing::Beside { pane, .. } => request
            .panes
            .iter()
            .find(|found| found.pane == pane)
            .map(|found| found.window),
        Landing::NewTab => None,
    };
    Landed::Started {
        head,
        faults,
        beside_window,
        newcomer: spawned,
    }
}

/// The words every outcome line opens with.
struct Summary {
    /// `summoned` or `started`.
    verb: &'static str,
    /// The Harness's token.
    harness: &'static str,
    /// The folder, inert.
    folder: String,
    /// The characters of the prompt passed on the command line, when there is one.
    prompt_characters: Option<usize>,
}

impl Summary {
    /// `{verb} {harness} in {folder}: pane {n}, {where}[; its prompt (<k> characters) was passed
    /// on its command line]`.
    fn head(&self, pane: PaneId, place: &str) -> String {
        let prompt = self
            .prompt_characters
            .map_or_else(String::new, |characters| {
                format!("; its prompt ({characters} characters) was passed on its command line")
            });
        format!(
            "{} {} in {}: pane {}, {place}{prompt}",
            self.verb,
            self.harness,
            self.folder,
            pane.as_u64()
        )
    }
}

/// "could not prepare …" — the Harness's command line could not be composed.
fn prepare_failed(token: &str, error: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "could not prepare {token}: {} — nothing was started",
        inert(error)
    )
}

/// The folder, absolute and symlink-resolved; checked before `WezTerm` so a typo is named first.
fn resolve_folder(folder: &Path) -> anyhow::Result<PathBuf> {
    match std::fs::canonicalize(folder) {
        Ok(resolved) if resolved.is_dir() => Ok(resolved),
        Ok(resolved) => anyhow::bail!("{} is not a folder — nothing was started", shown(&resolved)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            anyhow::bail!("{} does not exist — nothing was started", shown(folder))
        }
        Err(error) => anyhow::bail!(
            "{} cannot be read ({}) — nothing was started",
            shown(folder),
            inert(&error.to_string())
        ),
    }
}

/// The pane this ran in, from `$WEZTERM_PANE`.
fn invoking_pane(raw: Option<&str>) -> anyhow::Result<PaneId> {
    let Some(raw) = raw else {
        anyhow::bail!(
            "gentle summon runs inside WezTerm, and ${WEZTERM_PANE_VAR} is not set — run it in a \
             WezTerm pane; nothing was started"
        );
    };
    raw.parse::<u64>().map(PaneId::new).map_err(|_| {
        anyhow::anyhow!(
            "${WEZTERM_PANE_VAR} holds \"{}\", which is not a pane id — nothing was started",
            inert(raw)
        )
    })
}

/// Whose places count, and the new tab's title when the folder is in a worktree.
pub(crate) fn scope_of(
    folder: &Path,
    hide: &crate::hide::HideSet,
) -> anyhow::Result<(PlaceScope, Option<InertText>)> {
    let unreadable = |repository: &str| {
        anyhow::anyhow!(
            "{} is inside the repository at {repository}, which git could not read — nothing was \
             started",
            shown(folder)
        )
    };
    let probe = WorktreeProbe::for_process();
    match RepoProbe::on_path().resolve(folder) {
        Ok(Some(info)) => {
            let entries = probe.list_worktrees(&info.root, AT).map_err(|failure| {
                anyhow::anyhow!(
                    "could not list the worktrees of {}: {} — nothing was started",
                    shown(&info.root),
                    inert(&failure.found)
                )
            })?;
            let listed: Vec<PathBuf> = entries
                .iter()
                .filter(|entry| !entry.bare)
                .map(|entry| entry.path.clone())
                .collect();
            let root_is_bare = entries
                .iter()
                .any(|entry| entry.path == info.root && entry.bare);
            let home = paths::home().ok();
            let prefix = worktree_prefix(
                (!root_is_bare).then_some(info.root.as_path()),
                entries
                    .iter()
                    .filter(|entry| {
                        !entry.bare && entry.path != info.root && !hide.matches(&entry.path)
                    })
                    .map(|entry| entry.path.as_path()),
                home.as_deref(),
            );
            let short = short_name(
                &crypt_title(&info.toplevel, home.as_deref()),
                info.toplevel == info.root,
                &prefix,
            );
            Ok((
                PlaceScope::Worktree {
                    toplevel: info.toplevel,
                    listed,
                },
                Some(worktree_tab_title(&short)),
            ))
        }
        Ok(None) => match project::enclosing_git_entry(folder) {
            Some(repository) if !matches!(probe.is_bare_hub(folder, AT), Ok(true)) => {
                Err(unreadable(&shown(repository)))
            }
            Some(_) | None => Ok((PlaceScope::Folder(folder.to_path_buf()), None)),
        },
        Err(error) => Err(unreadable(&format!(
            "{} ({})",
            shown(folder),
            inert(&error.to_string())
        ))),
    }
}

/// Where the new pane went, in words.
pub(crate) fn where_words(landing: Landing, title: Option<&InertText>) -> String {
    match landing {
        Landing::NewTab => match title {
            Some(title) => format!("a new tab titled \"{}\"", title.as_str()),
            None => "a new tab".to_owned(),
        },
        Landing::Beside { pane, chosen } => {
            let beside = format!("beside pane {} in its tab", pane.as_u64());
            match chosen {
                Chosen::OnlyPlace => beside,
                Chosen::Preferred { places } => {
                    format!("{beside} — the pane this ran in, of {places} places")
                }
                Chosen::FirstInTabOrder { places } => format!(
                    "{beside} — the first in tab order of {places} places; --tab opens a new tab"
                ),
            }
        }
    }
}

/// The panes a fresh listing shows that the listing before the spawn did not have.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Appeared {
    /// New panes whose cwd lies inside the folder.
    pub(crate) inside: Vec<PaneId>,
    /// New panes whose cwd is unknown or lies outside the folder — a startup `chdir` or a
    /// `cwd: null` row can be the agent's pane as well as anyone's.
    pub(crate) unplaced: Vec<PaneId>,
}

/// Splits the panes in `after` that `before` did not have by whether their cwd is known to lie
/// inside `folder`.
pub(crate) fn appeared_since(
    folder: &Path,
    before: &[PaneObservation],
    after: &[PaneObservation],
) -> Appeared {
    let mut appeared = Appeared {
        inside: Vec::new(),
        unplaced: Vec::new(),
    };
    for pane in after
        .iter()
        .filter(|pane| !before.iter().any(|known| known.pane == pane.pane))
    {
        if pane
            .cwd
            .as_deref()
            .is_some_and(|cwd| cwd.starts_with(folder))
        {
            appeared.inside.push(pane.pane);
        } else {
            appeared.unplaced.push(pane.pane);
        }
    }
    appeared
}

/// `pane 7` or `panes 7, 8`, with the verb agreeing.
fn panes_have(panes: &[PaneId]) -> String {
    let ids = panes
        .iter()
        .map(|pane| pane.as_u64().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    match panes {
        [_] => format!("pane {ids} has"),
        _ => format!("panes {ids} have"),
    }
}

/// What a spawn opened, for the nouns of its outcome words: an agent (Summon) or a `pane` Step's
/// Hosted command (a Spell's `pane`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpawnSubject {
    /// A Harness's agent: "the agent", "summoning".
    Agent,
    /// A Hosted command: "its command", "casting".
    Command,
}

impl SpawnSubject {
    /// The thing that may be running, and the verb of the next attempt.
    const fn nouns(self) -> (&'static str, &'static str) {
        match self {
            Self::Agent => ("the agent", "summoning"),
            Self::Command => ("its command", "casting"),
        }
    }
}

/// A spawn that did not end cleanly, told from what a fresh listing shows (`ADR-0042`'s outcome
/// rule): `WezTerm`'s own refusal or an unconfirmed spawn, then the panes that appeared since.
/// Only `WezTerm`'s own refusal with no new pane at all says nothing was started; an unconfirmed
/// spawn's outcome stays unknown whatever the listing shows.
pub(crate) fn failed_spawn_line(
    error: &MuxError,
    folder: &str,
    appeared: &Result<Appeared, MuxError>,
    subject: SpawnSubject,
) -> String {
    let refused = match error {
        MuxError::CommandFailed { .. } => true,
        MuxError::Unavailable { .. }
        | MuxError::Timeout { .. }
        | MuxError::Unparseable { .. }
        | MuxError::BanishFailedAfterArrival { .. }
        | MuxError::MoveTargetUnresolved { .. }
        | MuxError::MoveWithinOneTab { .. }
        | MuxError::ArrivedButNotActivated { .. }
        | MuxError::ArgvUnquotable { .. } => false,
    };
    let head = if refused {
        format!(
            "WezTerm did not start the pane: {}",
            inert(&error.to_string())
        )
    } else {
        format!(
            "WezTerm did not confirm the pane: {}",
            inert(&error.to_string())
        )
    };
    let appeared = match appeared {
        Ok(appeared) => appeared,
        Err(listing) => {
            return format!(
                "{head} — whether a pane was started is unknown: WezTerm could not be listed \
                 again ({}); look for a new pane in {folder}",
                inert(&listing.to_string())
            );
        }
    };
    let (thing, again) = subject.nouns();
    let mut tail = Vec::new();
    if !appeared.inside.is_empty() {
        tail.push(format!(
            "{} appeared in {folder} since, so {thing} may be running there",
            panes_have(&appeared.inside)
        ));
    }
    if !appeared.unplaced.is_empty() {
        tail.push(format!(
            "{} appeared since in a folder that is unknown or not {folder}, so whether {thing} \
             is running there is unknown",
            panes_have(&appeared.unplaced)
        ));
    }
    if !tail.is_empty() {
        return format!(
            "{head} — but {}: look before {again} again",
            tail.join("; ")
        );
    }
    if refused {
        format!("{head} — no new pane has appeared; nothing was started")
    } else {
        format!(
            "{head} — no new pane is listed, but whether {thing} was started is unknown: look \
             for it in {folder} before {again} again"
        )
    }
}

/// A title that did not take, told from a fresh listing: `None` when the listing shows the tab
/// titled after all.
pub(crate) fn title_fault(
    title: &InertText,
    error: &MuxError,
    titled: &Result<bool, MuxError>,
) -> Option<String> {
    let fault = format!(
        "WezTerm did not title it \"{}\": {}",
        title.as_str(),
        inert(&error.to_string())
    );
    match titled {
        Ok(true) => None,
        Ok(false) => Some(fault),
        Err(listing) => Some(format!(
            "{fault} (whether the tab is titled now is unknown: WezTerm could not be listed again: \
             {})",
            inert(&listing.to_string())
        )),
    }
}

/// An activation that reported a failure, told from a fresh listing (the outcome rule): `None`
/// when the listing shows the newcomer as its tab's active pane after all.
pub(crate) fn activation_fault(
    newcomer: PaneId,
    reason: &str,
    after: &Result<Vec<PaneObservation>, MuxError>,
) -> Option<String> {
    let fault = format!("WezTerm did not bring it to the front: {}", inert(reason));
    match after {
        Ok(panes) => match panes.iter().find(|pane| pane.pane == newcomer) {
            Some(pane) if pane.is_active => None,
            Some(_) => Some(format!(
                "{fault} (WezTerm lists it, not as its tab's active pane)"
            )),
            None => Some(format!(
                "{fault} (WezTerm no longer lists pane {})",
                newcomer.as_u64()
            )),
        },
        Err(listing) => Some(format!(
            "{fault} (whether it is in front is unknown: WezTerm could not be listed again: {})",
            inert(&listing.to_string())
        )),
    }
}

/// What asking for another window's raise came to.
#[derive(Debug)]
enum Raise {
    /// The request reached the bridge's terminal.
    Asked,
    /// No installed bridge answers a focus request.
    NoBridge,
    /// Neither stdout nor stderr is a terminal.
    NoTerminal,
    /// Writing the request failed.
    Unwritten(std::io::Error),
}

/// Asks the `WezTerm` bridge to raise `pane`'s window (`ADR-0036`'s focus request), when an
/// installed module answers one — it carries a focus token — and a terminal reaches it.
fn raise_other_window(pane: PaneId) -> Raise {
    let token = paths::config_dir().ok().and_then(|config_dir| {
        agentlemancer_system::bridge::installed_focus_token(
            &agentlemancer_system::bridge::BridgeIntegration::new(config_dir).module_path(),
        )
    });
    let Some(token) = token else {
        return Raise::NoBridge;
    };
    match crate::terminal::request_window_raise_from_cli(&token, pane) {
        Ok(true) => Raise::Asked,
        Ok(false) => Raise::NoTerminal,
        Err(error) => Raise::Unwritten(error),
    }
}

/// The raise's words, appended to the success line; never a claim that a window rose.
fn raise_words(raise: Raise) -> String {
    let other = "; it is in another window";
    match raise {
        Raise::Asked => format!("{other}, and the WezTerm bridge was asked to raise it"),
        Raise::NoBridge => format!(
            "{other}, which was not raised: no installed WezTerm bridge raises windows (`gentle \
             integration install wezterm`)"
        ),
        Raise::NoTerminal => format!(
            "{other}, which was not raised: this command has no terminal to send the bridge's \
             request through"
        ),
        Raise::Unwritten(error) => format!(
            "{other}, which was not raised: the request could not be written ({})",
            inert(&error.to_string())
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Appeared, Raise, SpawnSubject, Summary, activation_fault, appeared_since,
        failed_spawn_line, invoking_pane, raise_words, title_fault, where_words,
    };
    use agentlemancer_core::domain::{InertText, PaneId, TabId, WindowId};
    use agentlemancer_core::landing::{Chosen, Landing};
    use agentlemancer_core::ports::{MuxError, PaneObservation};
    use std::path::{Path, PathBuf};

    fn pane(id: u64, cwd: Option<&str>) -> PaneObservation {
        PaneObservation {
            pane: PaneId::new(id),
            tab: TabId::new(0),
            window: WindowId::new(0),
            workspace: "default".to_owned(),
            cwd: cwd.map(PathBuf::from),
            tty: None,
            tab_title: None,
            is_active: false,
            is_zoomed: false,
            pane_title: None,
        }
    }

    fn refused() -> MuxError {
        MuxError::CommandFailed {
            argv: vec!["spawn".to_owned()],
            stderr: "no \u{1b}[2J".to_owned(),
        }
    }

    fn timed_out() -> MuxError {
        MuxError::Timeout {
            argv: vec!["spawn".to_owned()],
            after_millis: 5,
        }
    }

    #[test]
    fn the_landing_reads_as_its_place() {
        let title = InertText::from_untrusted("ψ alpha");
        assert_eq!(
            where_words(Landing::NewTab, Some(&title)),
            "a new tab titled \"ψ alpha\""
        );
        assert_eq!(where_words(Landing::NewTab, None), "a new tab");
        let beside = |chosen| Landing::Beside {
            pane: PaneId::new(4),
            chosen,
        };
        assert_eq!(
            where_words(beside(Chosen::OnlyPlace), None),
            "beside pane 4 in its tab"
        );
        assert_eq!(
            where_words(beside(Chosen::Preferred { places: 3 }), None),
            "beside pane 4 in its tab — the pane this ran in, of 3 places"
        );
        assert_eq!(
            where_words(beside(Chosen::FirstInTabOrder { places: 2 }), None),
            "beside pane 4 in its tab — the first in tab order of 2 places; --tab opens a new tab"
        );
        let summary = Summary {
            verb: "summoned",
            harness: "claude",
            folder: "/w/a".to_owned(),
            prompt_characters: None,
        };
        assert_eq!(
            summary.head(PaneId::new(9), "a new tab"),
            "summoned claude in /w/a: pane 9, a new tab"
        );
        let prompted = Summary {
            prompt_characters: Some(18),
            ..summary
        };
        assert_eq!(
            prompted.head(PaneId::new(9), "a new tab"),
            "summoned claude in /w/a: pane 9, a new tab; its prompt (18 characters) was passed on its command line"
        );
    }

    #[test]
    fn new_panes_split_by_whether_their_cwd_is_known_inside_the_folder() {
        let before = [pane(1, Some("/w/a"))];
        let after = [
            pane(1, Some("/w/a")),
            pane(2, Some("/w/a/sub")),
            pane(3, Some("/w/ab")),
            pane(4, None),
        ];
        assert_eq!(
            appeared_since(Path::new("/w/a"), &before, &after),
            Appeared {
                inside: vec![PaneId::new(2)],
                unplaced: vec![PaneId::new(3), PaneId::new(4)],
            }
        );
    }

    fn none_appeared() -> Appeared {
        Appeared {
            inside: Vec::new(),
            unplaced: Vec::new(),
        }
    }

    fn unparseable() -> MuxError {
        MuxError::Unparseable {
            argv: vec!["spawn".to_owned()],
            expected: "the new pane's decimal id on stdout".to_owned(),
            found: "not-a-pane-id".to_owned(),
        }
    }

    #[test]
    fn a_failed_spawn_says_nothing_started_only_when_wezterm_refused_and_no_pane_appeared() {
        let line = failed_spawn_line(
            &refused(),
            "/w/a",
            &Ok(none_appeared()),
            SpawnSubject::Agent,
        );
        assert!(
            line.starts_with("WezTerm did not start the pane: "),
            "{line}"
        );
        assert!(
            line.ends_with("no new pane has appeared; nothing was started"),
            "{line}"
        );
        assert!(!line.contains('\u{1b}'), "{line}");

        let line = failed_spawn_line(
            &timed_out(),
            "/w/a",
            &Ok(Appeared {
                inside: vec![PaneId::new(7)],
                unplaced: Vec::new(),
            }),
            SpawnSubject::Agent,
        );
        assert!(
            line.starts_with("WezTerm did not confirm the pane: "),
            "{line}"
        );
        assert!(line.contains("pane 7 has appeared in /w/a"), "{line}");
        assert!(!line.contains("nothing was started"), "{line}");

        let line = failed_spawn_line(&refused(), "/w/a", &Err(timed_out()), SpawnSubject::Agent);
        assert!(
            line.contains("whether a pane was started is unknown"),
            "{line}"
        );
        assert!(line.contains("look for a new pane in /w/a"), "{line}");
        assert!(!line.contains("nothing was started"), "{line}");

        let line = failed_spawn_line(
            &refused(),
            "/w/a",
            &Ok(Appeared {
                inside: vec![PaneId::new(7), PaneId::new(8)],
                unplaced: Vec::new(),
            }),
            SpawnSubject::Agent,
        );
        assert!(line.contains("panes 7, 8 have appeared"), "{line}");
        assert!(!line.contains("nothing was started"), "{line}");
    }

    #[test]
    fn an_unconfirmed_spawn_is_never_said_to_have_started_nothing() {
        // The review's reproduction: spawn answered `not-a-pane-id`, and the fresh listing holds
        // a new pane whose cwd is null.
        let line = failed_spawn_line(
            &unparseable(),
            "/w/a",
            &Ok(Appeared {
                inside: Vec::new(),
                unplaced: vec![PaneId::new(1)],
            }),
            SpawnSubject::Agent,
        );
        assert!(
            line.starts_with("WezTerm did not confirm the pane: "),
            "{line}"
        );
        assert!(line.contains("pane 1 has appeared since"), "{line}");
        assert!(line.contains("is unknown"), "{line}");
        assert!(!line.contains("nothing was started"), "{line}");

        // No new pane at all still proves nothing for a spawn WezTerm did not answer.
        for error in [unparseable(), timed_out()] {
            let line = failed_spawn_line(&error, "/w/a", &Ok(none_appeared()), SpawnSubject::Agent);
            assert!(
                line.contains("whether the agent was started is unknown"),
                "{line}"
            );
            assert!(!line.contains("nothing was started"), "{line}");
        }

        // WezTerm's own refusal beside a new pane elsewhere is not proof of nothing either.
        let line = failed_spawn_line(
            &refused(),
            "/w/a",
            &Ok(Appeared {
                inside: Vec::new(),
                unplaced: vec![PaneId::new(5)],
            }),
            SpawnSubject::Agent,
        );
        assert!(line.contains("pane 5 has appeared since"), "{line}");
        assert!(!line.contains("nothing was started"), "{line}");
    }

    #[test]
    fn a_title_error_is_a_fault_unless_the_listing_shows_it_titled() {
        let title = InertText::from_untrusted("ψ beta");
        assert_eq!(title_fault(&title, &refused(), &Ok(true)), None);
        let fault = title_fault(&title, &refused(), &Ok(false));
        assert!(
            fault
                .as_deref()
                .is_some_and(|fault| fault.starts_with("WezTerm did not title it \"ψ beta\": ")),
            "{fault:?}"
        );
        let fault = title_fault(&title, &refused(), &Err(timed_out()));
        assert!(
            fault
                .as_deref()
                .is_some_and(|fault| fault.contains("is unknown")),
            "{fault:?}"
        );
    }

    #[test]
    fn an_activation_error_is_judged_by_whether_the_newcomer_is_listed_active() {
        let newcomer = PaneId::new(7);
        let mut active = pane(7, None);
        active.is_active = true;
        // Another pane active in the same listing proves nothing about the newcomer.
        let mut other = pane(3, None);
        other.is_active = true;
        assert_eq!(
            activation_fault(newcomer, "x", &Ok(vec![other.clone(), active])),
            None,
            "the newcomer listed active: no fault"
        );
        let fault = activation_fault(newcomer, "x", &Ok(vec![other, pane(7, None)]));
        assert!(
            fault.as_deref().is_some_and(|fault| fault
                .starts_with("WezTerm did not bring it to the front: x")
                && fault.contains("not as its tab's active pane")),
            "{fault:?}"
        );
        let fault = activation_fault(newcomer, "\u{1b}[2J", &Err(timed_out()));
        assert!(
            fault
                .as_deref()
                .is_some_and(|fault| fault.contains("whether it is in front is unknown")
                    && !fault.contains('\u{1b}')),
            "{fault:?}"
        );
    }

    #[test]
    fn a_raise_is_only_ever_said_to_be_asked_for_never_done() {
        assert!(raise_words(Raise::Asked).ends_with("the WezTerm bridge was asked to raise it"));
        for raise in [
            Raise::NoBridge,
            Raise::NoTerminal,
            Raise::Unwritten(std::io::Error::other("closed")),
        ] {
            let words = raise_words(raise);
            assert!(words.contains("which was not raised: "), "{words}");
        }
    }

    #[test]
    fn the_invoking_pane_is_a_decimal_id() {
        assert_eq!(
            invoking_pane(Some("12"))
                .map_err(|error| error.to_string())
                .ok(),
            Some(PaneId::new(12))
        );
        let unset = invoking_pane(None).map_err(|error| error.to_string());
        assert!(
            unset
                .as_ref()
                .is_err_and(|error| error.contains("$WEZTERM_PANE is not set")
                    && error.contains("nothing was started")),
            "{unset:?}"
        );
        let bad = invoking_pane(Some("x\u{1b}")).map_err(|error| error.to_string());
        assert!(
            bad.as_ref()
                .is_err_and(|error| error.contains("\"x<U+001B>\", which is not a pane id")),
            "{bad:?}"
        );
    }
    #[test]
    fn a_stop_requested_before_the_spawn_starts_nothing_and_attempts_nothing() {
        use agentlemancer_core::domain::HarnessKind;
        use agentlemancer_core::lexicon::Words;
        use agentlemancer_core::ports::CancelRequest;
        use agentlemancer_core::ports::fakes::{FakeMux, MuxCall};

        let Ok(dir) = tempfile::TempDir::new() else {
            panic!("a temp dir")
        };
        let mux = FakeMux::new();
        let adapter = crate::test_doubles::StubAdapter::new(HarnessKind::Omp);
        let hide = crate::hide::HideSet::empty();
        let cancel = CancelRequest::new();
        cancel.request();
        let mut attempts = 0_usize;
        let landed = super::land(
            &super::LandRequest {
                mux: &mux,
                adapter: &adapter,
                token: "omp",
                folder: dir.path(),
                panes: &[],
                hide: &hide,
                preferred: None,
                new_tab: false,
                words: Words::Necromancer,
                cancel: Some(&cancel),
                prompt: None,
                default_title: None,
            },
            &mut || attempts += 1,
        );
        assert!(matches!(landed, super::Landed::Stopped));
        assert_eq!(attempts, 0, "no effect was announced");
        assert!(
            !mux.calls()
                .iter()
                .any(|call| matches!(call, MuxCall::Spawn(_))),
            "the mux was never asked to spawn"
        );
    }

    /// F-4: a failed spawn whose follow-up listing cannot be read does not know what appeared —
    /// that is carried as the read's failure, never as "no pane appeared".
    #[test]
    fn a_failed_spawn_whose_listing_cannot_be_read_does_not_claim_no_pane_appeared() {
        use agentlemancer_core::domain::HarnessKind;
        use agentlemancer_core::lexicon::Words;
        use agentlemancer_core::ports::fakes::FakeMux;

        let Ok(dir) = tempfile::TempDir::new() else {
            panic!("a temp dir")
        };
        let mux = FakeMux::new();
        mux.fail_next_spawn(timed_out());
        mux.fail_next_list_panes(unparseable());
        let adapter = crate::test_doubles::StubAdapter::new(HarnessKind::Omp);
        let hide = crate::hide::HideSet::empty();
        let landed = super::land(
            &super::LandRequest {
                mux: &mux,
                adapter: &adapter,
                token: "omp",
                folder: dir.path(),
                panes: &[],
                hide: &hide,
                preferred: None,
                new_tab: false,
                words: Words::Necromancer,
                cancel: None,
                prompt: None,
                default_title: None,
            },
            &mut || {},
        );
        let super::Landed::SpawnFailed { appeared, .. } = landed else {
            panic!("the spawn failed")
        };
        assert!(appeared.is_err(), "{appeared:?}");
    }
}

//! `agentlemancer doctor [--explain <session-id-prefix>] [--full]`: one headless gather → fold →
//! reconcile tick, printed to stdout.
//!
//! # Why this exists
//!
//! The TUI cannot be driven or observed by automated tooling, and a live-run question — "why
//! is this card `Waiting`?", "why can't I `Jump`?" — needs a headless way to see every input
//! and every verdict of one tick. This is that: the same production ports `run` uses
//! ([`crate::gather::gather`], [`crate::harnesses::adapters`], [`crate::harnesses::hook_event`]), crossed
//! exactly once, with nothing decided here that `reconcile` did not already decide.
//!
//! # Degradation is the point
//!
//! A `wezterm` that will not answer, an unreadable harness store, a `state.json` that will
//! not parse — every one of these is printed as a finding, never treated as a reason to
//! refuse the report. Exit code stays `0` for all of it (`main::dispatch`'s `report` maps a
//! `Result::Err` from [`run`] to exit `1`, so only a data dir that cannot be resolved at all —
//! `$HOME` unset, the data dir uncreatable — takes that path).
//!
//! # Two layers
//!
//! [`gather_tick`] is the only impure part: it opens the real ports, the real store, the real
//! event log, and bundles everything observed into an owned [`DoctorTick`] with no trait
//! objects and no borrows. [`render`] is pure and total over that value — the whole report is
//! one function of data, which is what makes it unit-testable against fabricated ticks rather
//! than a live machine.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use agentlemancer_agents::opencode::Opencode;
use agentlemancer_core::calendar::civil_from_days;
use agentlemancer_core::domain::{
    Card, CardId, CardState, Chamber, HarnessKind, InertText, PaneId, SessionId, SessionListing,
    TickId, Timestamp, TrackingState,
};
use agentlemancer_core::events_fold::{
    EventDetail, FoldedEvents, HookEventKind, HydratedLevel, TransitionKind,
};
use agentlemancer_core::github::{
    GH_CALL_TIMEOUT_MILLIS, GH_TTL_MILLIS, GITHUB_COM, GithubHosts, PrApplicability,
    PrInapplicable, pr_applicability,
};
use agentlemancer_core::lexicon::{Term, Words};
use agentlemancer_core::pane_identity::{PaneIdentity, session_in_pane};
use agentlemancer_core::ports::{HarnessReach, Mux};
use agentlemancer_core::reconcile::{
    ATTENTION_VALIDITY_MILLIS, PANE_LINK_VALIDITY_MILLIS, PortReach, Reconciled, RefusalReading,
    RuleTrVerdict, STATE_SIGNAL_VALIDITY_MILLIS, TickSnapshot, is_fresh, reconcile,
};
use agentlemancer_core::screen::{self, NotProbed, ScreenProbePlan};
use agentlemancer_core::tick_schedule::ProbeCosts;
use agentlemancer_event_log::{DeliveredEvent, EventLog, HookEventV1, SkippedLine};
use agentlemancer_store::Store;
use agentlemancer_system::github::{GhCli, GhVersion};
use agentlemancer_system::login_shell;
use agentlemancer_system::niri::{NiriCli, NiriWindowsError, WindowMarks};
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_system::wezterm::{self, WeztermCli};
use agentlemancer_system::worktree_probe::{GitRunner, WorktreeProbe};
use agentlemancer_ui::theme::state_label;
use agentlemancer_ui::{Notice, NoticeScope, NoticeSeverity, PaneFocus, UiState};

use crate::config::{
    self, ArrivalMode, Config, GithubConfig, HarnessesConfig, HintMode, PortalConfig,
};
use crate::gather::{self, Ports};
use crate::harnesses::{adapters, hook_event};
use crate::portal::{ValidatedPortal, portal_gone_notice, validate_portal};
use crate::terminal::scrub_path_prose;
use crate::{clock, paths};
use agentlemancer_ui::{GlyphTier, Glyphs, PerState, ThemeChoice, load_design};

/// Runs one headless tick and prints its report to stdout.
///
/// `explain` is the raw `--explain` value, if any — a session id prefix matched
/// case-insensitively against every session id this tick observed. `full` is whether `--full`
/// was given: without it, the Catalog and event-file sections print summary counts instead of
/// one line per session or file (`--explain` still expands to the matching sessions either way
/// — see [`render`]).
///
/// # Errors
///
/// Only when doctor itself cannot start: `$HOME` is unset (so no data dir, event root, or
/// Harness directory can be resolved), or agentlemancer's own data dir or event root cannot
/// be created. Every other degradation — an unreadable `wezterm`, process table, harness
/// store, event log, or `state.json` — is a finding in the printed report, not a `Result::Err`
/// here.
pub fn run(explain: Option<&str>, full: bool) -> anyhow::Result<()> {
    let tick = gather_tick()?;
    let mut report = render(&tick, explain, full);
    report.push_str(&omp_integration_section(&tick.binary, &tick.events_root));
    // Each Spell file goes through the one checker the cast and `gentle spell check` use, read once by
    // the one scan that also finds every key claimed twice; none is run.
    let scanned = crate::spell_catalog::scan(
        &paths::spells_dir()?,
        tick.config.words(),
        agentlemancer_core::spell::catalog::CatalogGeneration::ZERO.next(),
    );
    let mut checked = std::collections::BTreeMap::new();
    for (id, read) in &scanned.read {
        if let Some(record) = scanned.catalog.files.get(id) {
            let file = id
                .file_name()
                .map(agentlemancer_core::spell::doctor_escape)
                .unwrap_or_default();
            checked.insert(
                id.clone(),
                crate::spell_check::check_scanned(
                    id.as_path(),
                    read,
                    record,
                    &crate::spell_check::ProcessGit,
                )
                .summary(&file),
            );
        }
    }
    report.push_str(&agentlemancer_system::spell::doctor_section_with(
        &scanned.catalog.snapshot,
        &checked,
        tick.config.words(),
    ));
    let _ = std::io::Write::write_all(&mut crate::terminal::stdout(), report.as_bytes());
    Ok(())
}

/// Everything one doctor tick observed, owned and borrow-free — the pure input [`render`]
/// formats.
///
/// Deliberately reuses core's own [`TickSnapshot`] and [`Reconciled`] rather than mirroring
/// their fields: the report must show exactly what `gather` and `reconcile` produced, and a
/// parallel struct could drift from what those two functions actually return.
struct DoctorTick {
    /// The wall clock this tick was stamped with.
    now: Timestamp,
    /// Wall-millisecond costs measured around this production gather's probe classes.
    tick_cost: ProbeCosts,
    /// What the worktree lanes cost this tick (`ADR-0032`), beside `tick_cost`.
    worktree_costs: gather::WorktreeCosts,
    /// The `git version` the worktree probe read this tick, `None` when no repository needed it.
    git_version: Option<agentlemancer_system::worktree_probe::GitVersion>,
    /// `config.toml`'s compiled `[worktrees] hide` patterns.
    hide: crate::hide::HideSet,
    /// The tick's one `wezterm cli list-clients` crossing: what it cost and, when it failed, the
    /// mux's own words — the reading itself is `snapshot.focus` (`ADR-0029`).
    focus_crossing: gather::FocusCrossing,
    /// agentlemancer's own data directory.
    data_dir: PathBuf,
    /// agentlemancer's own configuration directory — the parent of [`Self::config_path`].
    config_dir: PathBuf,
    /// The hook event log's root, inside `data_dir`.
    events_root: PathBuf,
    /// This binary's own resolved path, or the reason it could not be resolved.
    binary: Result<PathBuf, String>,
    /// `config.toml`'s resolved path, whether or not the file is there.
    config_path: PathBuf,
    /// Whether `config.toml` existed at `config_path`. `false` means every field in `config` is
    /// a default, never a value read from disk (`config::Loaded::existed`).
    config_existed: bool,
    /// `config.toml`, parsed — `Config::default()` when the file did not exist.
    config: Config,
    /// Every key in `config.toml` this build does not recognize (`config::Loaded::unknown_keys`).
    config_unknown_keys: Vec<String>,
    /// What the Portal sidecar remembers, verbatim — the raw bytes, never presented as
    /// current truth (`ADR-0007`). Printed labelled "remembered"; [`Self::portal_validated`] is
    /// what a reader should trust. Section 2 lists every pane this tick *did* see, which is what
    /// a reader needs to check either one's id against.
    portal: crate::sidecar::Portal,
    /// [`Self::portal`], validated against this tick's own pane list by
    /// [`crate::portal::validate_portal`] — the same function, and the same one-validation-per-tick
    /// discipline, the sidebar itself runs (`ADR-0007`: "`gentle doctor` reports the Portal it
    /// validated, never the bytes in the sidecar"). Computed once here in [`gather_tick`], not
    /// re-derived per section, so every place this report speaks about the Portal agrees
    /// with every other.
    portal_validated: ValidatedPortal,
    /// Every port's answer, crossed once by [`gather::gather`].
    snapshot: TickSnapshot,
    /// Every session's event file, as read directly from the event log (the fold does not
    /// keep individual events, only their maxima, so this is read separately).
    event_files: Vec<SessionEvents>,
    /// Why the event log's backfill read could not be completed, if it could not.
    log_read_error: Option<String>,
    /// The user's tracking data, exactly as `Store::load` returned it — before `reconcile`
    /// mutates a copy of it.
    tracking: TrackingState,
    /// Why `state.json` could not be loaded, if it could not. `tracking` is then
    /// `TrackingState::default()`, exactly as a fresh install would show — recorded here so
    /// the report never presents a substituted value as if it were read from disk.
    tracking_load_error: Option<String>,
    /// This tick's `reconcile` output: the same tracking data reconciled, whether it changed,
    /// and the renderable truth.
    reconciled: Reconciled,
    /// Every degradation this tick's reaches imply, in the vocabulary the sidebar itself uses.
    notices: Vec<Notice>,
    /// `WezTerm`'s own GUI log, scanned for the config-callback failure diagnostic
    /// [`render_wezterm_log`] reports — read-only, best-effort, and never a reason this tick
    /// fails (see that function's docs for why this section exists at all).
    wezterm_log: WeztermLogFinding,
    /// Both halves of opencode's Integration (`ADR-0011`): the server plugin, the generated TUI
    /// package, and whether `tui.json`/`tui.jsonc` names it — read directly off disk, never
    /// through `snapshot.programs` (which only ever asks opencode's `SQLite` catalog, not its
    /// Integration files).
    opencode_integration: OpencodeIntegrationTick,
    /// The generated module's finding (and niri's, on niri), independent of host liveness.
    wezterm_integration: WeztermIntegrationTick,
    /// Claude Code's `settings.json` hook commands, reduced to the binary each names (ADR-0046
    /// door 1): one row per distinct binary, or why none could be read. `Err` when `$HOME` is
    /// unset, in [`paths::HomeUnknown`]'s words.
    claude_hooks: Result<(PathBuf, Vec<HookBinaryRow>), String>,
    /// The hook events whose agentlemancer entry in that `settings.json` is not under the matcher
    /// this version installs ([`agentlemancer_agents::claude_code::events_off_their_matcher`]) —
    /// an older install `gentle integration install claude` corrects. Empty when the file could not
    /// be read: the binary rows already say why.
    claude_off_matcher: Vec<&'static str>,
    /// The binary opencode's server plugin and TUI entry spawn, read out of their `ARGV` lines
    /// (ADR-0046 door 1). Empty when opencode's roots could not be resolved — the block says so
    /// before these rows would be reached.
    opencode_hook_binaries: Vec<HookBinaryRow>,
    /// **Screen corroboration**'s whole cost decision for this tick (`ADR-0013`): which Cards'
    /// panes were worth a `wezterm cli get-text`, and the reason every other Card was passed
    /// over. Computed from the *first* reconcile pass, exactly as the sidebar computes it.
    screen_plan: ScreenProbePlan,
    /// What the probes in [`Self::screen_plan`] read, and which of them the mux refused —
    /// the failures nothing but this report ever shows.
    screens_read: gather::ScreensRead,
    /// The `== GitHub ==` section, rendered by [`render_github`] while gathering: its `gh:` and
    /// `this folder:` rows are the answers of local processes (`gh --version`, two git calls),
    /// and only the gather starts processes — [`render`] stays pure and prints it as it is.
    github_section: String,
    /// The `== Ledger ==` section (ADR-0049), gathered with the tick: one source row per harness
    /// and one compact row per tracked Claude Code Session. No transcript text, ever.
    ledger_section: String,
}

/// One session's raw event file, exactly as delivered — kept separately from [`FoldedEvents`]
/// because the fold only remembers each session's *maxima*, never its individual events.
struct SessionEvents {
    /// The event file's `harness` field, verbatim — a wire name this build recognizes, or an
    /// unrecognized one, exactly as written.
    label: String,
    /// The session this harness's events belong to.
    session: SessionId,
    /// This session's `CardId`, when `label` names a harness this build recognizes. `None`
    /// for an unrecognized harness: its events belong to no Card, exactly as `agentlemancer-core`'s
    /// fold treats them.
    card: Option<CardId>,
    /// The event file's path inside the event root.
    path: PathBuf,
    /// The highest line number seen this read in the **newest generation present** — delivered
    /// or skipped. An honest lower bound on that file's own line count: a trailing,
    /// not-yet-newline-terminated write in flight is deferred by the reader rather than counted
    /// (`EventLogRead`'s own contract). Line numbers restart in each generation, so the older
    /// generations' lines are not counted here.
    ///
    /// Known limit: when the live file holds nothing yet, the newest generation present is an
    /// archive. `DeliveredEvent` carries no path and `SkippedLine` no generation, so the count
    /// cannot be pinned to the live file; on a group spanning generations the rendered `lines:`
    /// names the generation it counted ([`Self::newest_generation`]).
    line_count: u64,
    /// The generation [`Self::line_count`] counted: the highest among [`Self::events`].
    newest_generation: u64,
    /// Every event delivered for this session, ascending by `(generation, line)` — the raw,
    /// physical listing: an archive's lines before the live file's.
    events: Vec<ListedEvent>,
    /// Which of [`Self::events`] is the session's newest by the delivered order key — line
    /// order, corrected within a spawn run (omp's or opencode's) by the reporter's pid (ADR-0039) — the event
    /// the fold's location facts come from. The last entry except inside a reordered run;
    /// `None` only when there are no events.
    newest: Option<usize>,
}

/// One delivered event in a [`SessionEvents`] listing, with its physical position.
struct ListedEvent {
    /// The rotation generation of the file the event was read from (archives first, the live
    /// file highest).
    generation: u64,
    /// The event's 1-based line within that generation's file.
    line: u64,
    /// The event, verbatim.
    event: HookEventV1,
}

impl SessionEvents {
    /// Whether the listing holds events of more than one generation — then every line, and the
    /// line count, names its generation.
    fn spans_generations(&self) -> bool {
        self.events
            .iter()
            .any(|listed| listed.generation != self.newest_generation)
    }
}

/// Screen corroboration for `doctor`'s one tick (`ADR-0013`), run exactly as the sidebar runs it.
///
/// Plan from the truth the first pass produced, spend at most
/// [`SCREEN_PROBES_PER_TICK`](agentlemancer_core::screen::SCREEN_PROBES_PER_TICK) process spawns, then
/// reconcile **again** over the same snapshot plus the screens — so what this report prints under
/// `== Derived ==` is the answer the sidebar would be showing, rather than the answer a report
/// that never looked would have invented.
///
/// The rotation starts at the top (`after: None`): `doctor` runs one tick and has no previous one
/// to be fair to.
///
/// Answers with the snapshot to keep — the one carrying the screens, when there were any — so
/// every later section reads the same tick the states were derived from.
fn corroborate_screens(
    ports: &Ports,
    measured: &mut gather::MeasuredGather,
    reconciled: Reconciled,
    folded: &FoldedEvents,
    tracking: &TrackingState,
    now: Timestamp,
) -> (Reconciled, ScreenProbePlan, gather::ScreensRead) {
    let plan = screen::plan_probes(&reconciled.derived, None, screen::SCREEN_PROBES_PER_TICK);
    let read = measured.probe_screens(ports.mux.as_ref(), &plan.probe, now);
    if read.screens.is_empty() {
        return (reconciled, plan, read);
    }
    measured.snapshot.screens.clone_from(&read.screens);
    let second = reconcile(
        &measured.snapshot,
        folded,
        tracking.clone(),
        &crate::rules::shared_manifest().rules,
    );
    (second, plan, read)
}

/// Opens every real port and store, and crosses them exactly once.
///
/// # Errors
///
/// See [`run`].
#[expect(
    clippy::too_many_lines,
    reason = "one composition: every real port and store opened and crossed once"
)]
fn gather_tick() -> anyhow::Result<DoctorTick> {
    let now = clock::now();

    let data_dir = paths::data_dir()?;
    let store = Store::open(data_dir.clone())?;
    let events_root = store.events_root();
    let log = EventLog::open(events_root.clone())?;
    let binary = paths::agentlemancer_bin().map_err(|error| error.to_string());
    let config_dir = paths::config_dir()?;
    let config_path = paths::config_path_in(&config_dir);
    let loaded_config = config::load(&config_path)?;

    let mux: Box<dyn Mux> = match WeztermCli::on_path() {
        Ok(found) => Box::new(found),
        Err(_not_found) => Box::new(WeztermCli::at(PathBuf::from(wezterm::WEZTERM_BIN))),
    };
    let ports = Ports {
        mux,
        processes: Box::new(agentlemancer_system::ps::PsShellOut::new()),
        adapters: adapters(log.root(), &loaded_config.config.programs)?,
        repos: RepoProbe::on_path(),
        fd_probe: agentlemancer_system::open_files::platform_open_file_probe(),
        omp_agent_dir: paths::omp_agent_dir().ok(),
        worktrees: crate::gather::production_worktree_probe(),
        worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
    };

    let (delivered, skipped, log_read_error) = match log.read_all() {
        Ok(read) => (read.events, read.skipped, None),
        Err(error) => (Vec::new(), Vec::new(), Some(error.to_string())),
    };

    let mut folded = FoldedEvents::new();
    folded.absorb_all(delivered.iter().map(hook_event));

    let (tracking, tracking_load_error) = match store.load() {
        Ok(tracking) => (tracking, None),
        Err(error) => (TrackingState::default(), Some(error.to_string())),
    };
    let mut folders: Vec<PathBuf> = folded
        .sessions()
        .map(|(_card, session)| session.cwd().to_path_buf())
        .collect();
    folders.extend(gather::tracked_project_paths(&tracking));
    let mut discovery = agentlemancer_core::tick_schedule::SuccessfulCadence::new(
        agentlemancer_core::tick_schedule::DISCOVERY_INTERVAL_MILLIS,
    );
    let mut repo_cache = agentlemancer_system::repo_cache::RepoCache::new(ports.repos.clone());
    let mut cadences = gather::GatherCadences {
        elapsed: agentlemancer_core::tick_schedule::ElapsedMillis::new(0),
        discovery: &mut discovery,
        repos: &mut repo_cache,
    };
    // `doctor` runs one headless tick with no spawn receipts: that is per-run shell state only
    // the running sidebar mints, so this report remembers no spawn of its own rather than
    // guessing at one. The Shadowrealm badge needs nothing remembered any more (`ADR-0009`) — Rule
    // W reads it straight off this same tick's own `snapshot.panes`.
    let mut measured = gather::gather_measured(
        &ports,
        &mut cadences,
        TickId::new(1),
        now,
        &folders,
        &[],
        paths::home().ok(),
        None,
        None,
    );
    // The doctor folds **every** event on the machine (a full re-fold of the Catalog, `ADR-0006`),
    // so its watermark is this process's own high-water point rather than the sidebar's, and it is
    // read off that fold and stamped onto the snapshot **before** either reconcile reads it: Rule Q's
    // Done badge is decided by the fold-to-Cards step that follows (`ADR-0029`, Q6 seq 3 — the fold
    // sets the mark, the snapshot carries it, reconcile decides, in that order and no other).
    measured.snapshot.delivery_watermark = Some(folded.delivery_watermark());

    // The worktree lanes, uncached, exactly as the sidebar's worker runs them (`ADR-0032`); no
    // row was drawn on a previous frame here, so the fact lane plans every drawn row.
    let generation = repo_cache.generation();
    let rules = &crate::rules::shared_manifest().rules;
    let planned: Vec<agentlemancer_core::domain::ChamberId> =
        reconcile(&measured.snapshot, &folded, tracking.clone(), rules)
            .derived
            .crypts
            .iter()
            .flat_map(|crypt| crypt.chambers.iter().map(|chamber| chamber.id.clone()))
            .collect();
    let worktree_costs = gather::observe_worktrees(
        &ports,
        &mut agentlemancer_system::worktree_lanes::WorktreeLaneState::default(),
        generation,
        agentlemancer_core::tick_schedule::ElapsedMillis::new(0),
        &mut measured.snapshot,
        &gather::WorktreeRequest {
            tracking: &tracking,
            folded: &folded,
            rules,
            hide: &loaded_config.hide,
            planned: &planned,
            fact_lane: std::time::Duration::from_millis(
                agentlemancer_system::worktree_lanes::FACT_LANE_DEADLINE_MILLIS,
            ),
        },
    );

    let git_version = ports.worktrees.cached_git_version();

    // Read after the tick, so a sidecar that cannot be read degrades this one line rather than
    // the whole report (the same best-effort stance every other reading here takes).
    let portal =
        crate::sidecar::load_portal(&crate::sidecar::portal_path_in(&data_dir)).unwrap_or_default();
    // The one validation this report performs, against this same tick's own `snapshot.panes` —
    // never the bytes just read above (`ADR-0007`).
    let portal_validated =
        validate_portal(&portal, &measured.snapshot.panes, measured.snapshot.tick);

    let reconciled = reconcile(
        &measured.snapshot,
        &folded,
        tracking.clone(),
        &crate::rules::shared_manifest().rules,
    );
    let (reconciled, screen_plan, screens_read) =
        corroborate_screens(&ports, &mut measured, reconciled, &folded, &tracking, now);
    let focus_crossing = measured.focus.clone();
    let (snapshot, tick_cost) = measured.finish();
    let event_files = group_event_files(&log, &delivered, &skipped);
    // Best-effort, and deliberately never joined to `notices`: an absent or unreadable WezTerm
    // GUI log is not a degradation of anything agentlemancer itself owns — it is WezTerm's own log,
    // read on a best-effort basis, and `render_wezterm_log` already says "(no GUI log found)"
    // plainly rather than needing a second, differently-worded notice for the same fact.
    let wezterm_log = gather_wezterm_log();
    let opencode_integration = gather_opencode_integration(&binary, &events_root);
    let wezterm_integration = gather_wezterm_integration(
        &config_dir,
        agentlemancer_system::niri::niri_socket_from_environment(),
    );
    let claude_hooks = gather_claude_hooks();
    let claude_off_matcher = gather_claude_off_matcher();
    let opencode_hook_binaries = gather_opencode_hook_binaries();
    let mut notices = notices_for(&snapshot, loaded_config.config.words());
    if let Some(error) = &focus_crossing.error {
        // Mapped to `FocusReading::Unreachable` on the snapshot and **recorded** here in the mux's
        // own words, minted inert at the interpolation (`ADR-0026`) — a failure the footer's
        // vocabulary can name, never a reading of `NoClients` nobody made.
        notices.push(Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Mux,
            summary: "focus unreadable".to_owned(),
            detail: format!(
                "expected `wezterm cli list-clients` to list the clients, found: {}; focus \
                 reads Unreachable this tick",
                InertText::from_untrusted(error.trim_end()).as_str()
            ),
        });
    }
    if let Some(error) = &log_read_error {
        notices.push(Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::EventLog,
            summary: "event log unreadable".to_owned(),
            detail: format!(
                "expected to read {}, found: {}",
                log.root().display(),
                InertText::from_untrusted(error).as_str()
            ),
        });
    }
    if let Some(error) = &tracking_load_error {
        notices.push(Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Store,
            summary: "tracking not loaded".to_owned(),
            detail: format!(
                "expected to read {}, found: {error}; showing TrackingState::default()",
                store.state_path().display()
            ),
        });
    }

    // The `== GitHub ==` rows, from the Chamber holding the folder doctor runs in, as this tick
    // drew it. Local processes only (R18).
    let mut github_section = String::new();
    let cwd = std::env::current_dir().ok();
    let probe = WorktreeProbe::for_process();
    let here = if loaded_config.config.github.pull_requests {
        observe_here(
            &reconciled.derived,
            &RepoProbe::on_path(),
            &probe,
            cwd.as_deref(),
        )
    } else {
        // Off: the row reads `not asked (off)`, and nothing is run for it.
        Here::Unknown(String::new())
    };
    render_github(
        &mut github_section,
        loaded_config.config.github.pull_requests,
        &GhCli::on_path(),
        &probe,
        &loaded_config.config.github.known_hosts(),
        &here,
    );

    let ledger_section = ledger_section(
        &tracking,
        &reconciled.derived,
        paths::claude_home(),
        paths::opencode_ledger_roots(),
        paths::omp_agent_dir(),
        (&events_root, loaded_config.config.words()),
    );

    Ok(DoctorTick {
        now,
        tick_cost,
        worktree_costs,
        git_version,
        hide: loaded_config.hide,
        focus_crossing,
        data_dir,
        config_dir,
        events_root,
        config_path,
        config_existed: loaded_config.existed,
        config: loaded_config.config,
        config_unknown_keys: loaded_config.unknown_keys,
        portal,
        portal_validated,
        binary,
        snapshot,
        event_files,
        log_read_error,
        tracking,
        tracking_load_error,
        reconciled,
        notices,
        wezterm_log,
        opencode_integration,
        wezterm_integration,
        claude_hooks,
        claude_off_matcher,
        opencode_hook_binaries,
        screen_plan,
        screens_read,
        github_section,
        ledger_section,
    })
}

/// This tick's degradations, in the sidebar's own vocabulary — the same `Notice::from_*`
/// constructors `crate::run::Shell::notices_for` folds into the footer, minus the standing
/// notices and action outcomes that only exist across a run of ticks.
fn notices_for(snapshot: &TickSnapshot, words: Words) -> Vec<Notice> {
    let mut notices = Vec::new();
    if let Some(notice) = Notice::from_port_reach(NoticeScope::Mux, &snapshot.panes_reach, words) {
        notices.push(notice);
    }
    if let Some(notice) =
        Notice::from_port_reach(NoticeScope::Processes, &snapshot.processes_reach, words)
    {
        notices.push(notice);
    }
    for observation in &snapshot.programs {
        if let Some(notice) = Notice::from_harness_reach(observation.harness, &observation.reach) {
            notices.push(notice);
        }
        for skipped in &observation.skipped {
            notices.push(Notice::from_skipped(skipped));
        }
    }
    for resolution in &snapshot.repos {
        if let Some(notice) = Notice::from_repo_outcome(resolution) {
            notices.push(notice);
        }
    }
    notices
}

/// Groups every delivered event by the `(harness, session)` its file names, in the same order
/// `EventLog::event_file` would derive that file's path.
fn group_event_files(
    log: &EventLog,
    delivered: &[DeliveredEvent],
    skipped: &[SkippedLine],
) -> Vec<SessionEvents> {
    let mut groups: BTreeMap<(String, SessionId), Vec<&DeliveredEvent>> = BTreeMap::new();
    for item in delivered {
        groups
            .entry((item.event.program.clone(), item.event.session.clone()))
            .or_default()
            .push(item);
    }

    let mut out = Vec::new();
    for ((label, session), mut items) in groups {
        // Physical order: line numbers restart in each generation, so the generation leads.
        items.sort_by_key(|item| (item.generation, item.line));
        let newest = items
            .iter()
            .enumerate()
            .max_by_key(|(_, item)| item.order_key())
            .map(|(index, _)| index);
        let events: Vec<ListedEvent> = items
            .into_iter()
            .map(|item| ListedEvent {
                generation: item.generation,
                line: item.line,
                event: item.event.clone(),
            })
            .collect();
        let newest_generation = events.last().map_or(0, |listed| listed.generation);
        let path = log.event_file(&label, &session);
        let skipped_max = skipped
            .iter()
            .filter(|line| line.path == path)
            .map(|line| line.line)
            .max();
        let delivered_max = events
            .iter()
            .filter(|listed| listed.generation == newest_generation)
            .map(|listed| listed.line)
            .max();
        let line_count = delivered_max
            .into_iter()
            .chain(skipped_max)
            .max()
            .unwrap_or(0);
        let card = HarnessKind::from_wire(&label).map(|harness| CardId {
            harness,
            session: session.clone(),
        });
        out.push(SessionEvents {
            label,
            session,
            card,
            path,
            line_count,
            newest_generation,
            events,
            newest,
        });
    }
    out
}

/// What `doctor`'s `WezTerm` GUI-log scan found, or why it found nothing —
/// [`gather_wezterm_log`] fills this in, best-effort and never as a reason this tick fails;
/// [`render_wezterm_log`] is the one place it renders, labelling every line of the section a
/// heuristic.
struct WeztermLogFinding {
    /// The log file this tick picked, when `WezTerm`'s own data directory
    /// ([`paths::wezterm_data_dir`]) held at least one `wezterm-gui-log-*.txt` file to choose
    /// from. `None` covers every reason there was nothing to pick — the directory absent,
    /// unreadable, or holding no such file, `$HOME` unset — which [`render_wezterm_log`] reports
    /// as one honest `(no GUI log found)` line rather than distinguishing why.
    path: Option<PathBuf>,
    /// Every qualifying entry this tick's bounded tail read found, oldest first and already
    /// bounded to [`WEZTERM_LOG_MAX_ENTRIES`] — an entry is one `ERROR` line plus whatever
    /// non-timestamped lines (typically a Lua stack traceback) immediately followed it in the
    /// log, kept together because the traceback is where a `.wezterm.lua` line reference
    /// actually lives ([`matching_wezterm_entries`]).
    entries: Vec<String>,
}

/// Bytes read from the tail of a `WezTerm` GUI log file — never the whole file, however large
/// it has grown. A GUI log is a live process's own append-only log, and reading it in full on
/// every `doctor` tick would make this section's cost grow without bound over a long-running
/// `WezTerm` session; the diagnostic this section exists for (a config-callback failure firing
/// on every keypress) always shows up well within the last few dozen kilobytes.
const WEZTERM_LOG_TAIL_BYTES: u64 = 64 * 1024;

/// The most entries [`render_wezterm_log`] prints — oldest dropped first. Bounded output for a
/// bounded read: a runaway callback can log the same failure hundreds of times in one tail read,
/// and only the most recent few are needed to recognize the pattern.
const WEZTERM_LOG_MAX_ENTRIES: usize = 5;

/// The `wezterm-gui-log-` file-name prefix [`pick_wezterm_gui_log`] looks for — `WezTerm`'s own
/// naming, `wezterm-gui-log-<pid>.txt`, distinct from its `wezterm-log-*` (CLI) and
/// `wezterm-mux-server-log-*` files, which this scan is not about.
const WEZTERM_GUI_LOG_PREFIX: &str = "wezterm-gui-log-";

/// This tick's `WezTerm` GUI-log finding, resolved from the real environment
/// ([`paths::wezterm_data_dir`]) — the impure half of the scan. [`HomeUnknown`] (`$HOME` unset)
/// degrades to the same "nothing found" [`WeztermLogFinding`] every other absence does, per this
/// section's own "never a startup dependency" rule.
///
/// [`HomeUnknown`]: crate::paths::HomeUnknown
fn gather_wezterm_log() -> WeztermLogFinding {
    match paths::wezterm_data_dir() {
        Ok(dir) => wezterm_log_in(&dir),
        Err(_home_unknown) => WeztermLogFinding {
            path: None,
            entries: Vec::new(),
        },
    }
}

/// [`gather_wezterm_log`]'s pure half: picks a log file out of `dir`, reads its bounded tail,
/// and filters it down to the entries worth printing. Split out so a test can point it at a
/// fixture directory instead of the real `$HOME` (this file's other `_in` functions follow the
/// same split, for the same reason: `std::env::set_var` is `unsafe` and forbidden workspace-wide,
/// so a real environment variable can never be the thing under test).
fn wezterm_log_in(dir: &Path) -> WeztermLogFinding {
    let path = pick_wezterm_gui_log(dir);
    let entries = path
        .as_ref()
        .and_then(|path| read_log_tail(path))
        .map(|tail| bounded_entries(matching_wezterm_entries(&tail)))
        .unwrap_or_default();
    WeztermLogFinding { path, entries }
}

/// Picks the `wezterm-gui-log-*.txt` file in `dir` this tick treats as belonging to the running
/// GUI: the most recently modified one.
///
/// A heuristic, not a certainty — `doctor` has no way to ask `WezTerm` which pid is its own
/// current foreground GUI process, so "whichever file was written to most recently" is the best
/// a single read-only tick can do. [`render_wezterm_log`]'s section heading says so every time
/// this renders, so a reader is never left thinking this is a certain match.
///
/// `None` when `dir` cannot be read at all (absent, permissions) or holds no matching file —
/// both collapse to the same absence at the call site; a caller does not need to know which.
fn pick_wezterm_gui_log(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut newest: Option<(SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_match = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.starts_with(WEZTERM_GUI_LOG_PREFIX)
                    && path
                        .extension()
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("txt"))
            });
        if !is_match {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        let is_newer = match &newest {
            Some((when, _)) => modified > *when,
            None => true,
        };
        if is_newer {
            newest = Some((modified, path));
        }
    }
    newest.map(|(_, path)| path)
}

/// Reads the last [`WEZTERM_LOG_TAIL_BYTES`] of `path`, lossily decoded (a `WezTerm` log is
/// plain text, but a bounded byte read can split a multi-byte character at the boundary — lossy
/// decoding degrades that one character rather than refusing the whole read).
///
/// `None` on any read error — an unreadable file is exactly as best-effort as an absent one to
/// this section (module docs, "Read-only, best-effort").
fn read_log_tail(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(WEZTERM_LOG_TAIL_BYTES);
    if start > 0 {
        file.seek(SeekFrom::Start(start)).ok()?;
    }
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Whether `line` starts a new `WezTerm` log entry — `HH:MM:SS.mmm  LEVEL  ...`, the timestamp
/// shape verified live against this project's own development machine
/// (`~/.local/share/wezterm/wezterm-gui-log-*.txt`, `paths::wezterm_data_dir`'s doc comment).
/// A stack traceback line (the part this scan actually needs — see
/// [`matching_wezterm_entries`]) carries no timestamp of its own, which is what lets this tell
/// "a new entry starts here" from "this line continues the previous one".
fn is_entry_start(line: &str) -> bool {
    let bytes = line.as_bytes();
    bytes.len() > 8
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[2] == b':'
        && bytes[3].is_ascii_digit()
        && bytes[4].is_ascii_digit()
        && bytes[5] == b':'
        && bytes[6].is_ascii_digit()
        && bytes[7].is_ascii_digit()
        && bytes[8] == b'.'
}

/// Every qualifying entry in `tail`, oldest first — an `ERROR` entry that names a
/// `user-defined-N` event or a Lua source location (`[string "<path>.lua"]:<line>:`), which is
/// what a `WezTerm` config-callback failure leaves behind: the exact shape of the diagnostic
/// that motivated this section — `wezterm_gui::termwindow > while processing user-defined-1
/// event: pane id 13 not found in mux`, followed by a stack traceback naming the `.wezterm.lua`
/// line that triggered it.
///
/// Config-path matching is deliberately generic — `.lua"]` rather than one specific path — so it
/// still catches a config kept somewhere other than `~/.wezterm.lua`.
fn matching_wezterm_entries(tail: &str) -> Vec<String> {
    let mut entries = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in tail.lines() {
        if is_entry_start(line) && !current.is_empty() {
            push_if_matching(&mut current, &mut entries);
        }
        current.push(line);
    }
    push_if_matching(&mut current, &mut entries);
    entries
}

/// Joins and pushes `current` onto `entries` when it qualifies (module docs on
/// [`matching_wezterm_entries`]), then always clears it — the shared tail end of both the
/// mid-scan flush and the final one, so the two call sites cannot drift on what "qualifies"
/// means.
fn push_if_matching(current: &mut Vec<&str>, entries: &mut Vec<String>) {
    let qualifies = current.first().is_some_and(|first| first.contains("ERROR"))
        && current
            .iter()
            .any(|line| line.contains("user-defined-") || line.contains(".lua\"]"));
    if qualifies {
        entries.push(current.join("\n"));
    }
    current.clear();
}

/// Keeps only the last [`WEZTERM_LOG_MAX_ENTRIES`] of `entries`, oldest dropped first.
fn bounded_entries(mut entries: Vec<String>) -> Vec<String> {
    if entries.len() > WEZTERM_LOG_MAX_ENTRIES {
        entries.drain(0..entries.len() - WEZTERM_LOG_MAX_ENTRIES);
    }
    entries
}

/// Whether `session` starts with `prefix`, case-insensitively. `prefix` is expected already
/// lower-cased by the caller, so a match never re-lowers it once per candidate.
fn session_matches(session: &SessionId, prefix: Option<&str>) -> bool {
    match prefix {
        Some(prefix) => session.as_str().to_lowercase().starts_with(prefix),
        None => true,
    }
}

/// Every session id this tick observed anywhere — the Catalog, the event files, the Cards
/// `reconcile` produced, and the user's own tracking data — for the `--explain` "unknown
/// prefix" report.
fn known_session_ids(tick: &DoctorTick) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for observation in &tick.snapshot.programs {
        for listing in &observation.sessions {
            ids.insert(listing.id.session.as_str().to_owned());
        }
    }
    for group in &tick.event_files {
        ids.insert(group.session.as_str().to_owned());
    }
    for card in &tick.reconciled.derived.cards {
        ids.insert(card.id.session.as_str().to_owned());
    }
    for id in tick
        .tracking
        .tracked()
        .iter()
        .chain(tick.tracking.buried().iter())
    {
        ids.insert(id.session.as_str().to_owned());
    }
    ids
}

/// The whole report: total and pure over one gathered tick.
///
/// `explain` is matched case-insensitively against every session id [`known_session_ids`]
/// finds. A prefix that matches nothing replaces sections 4-7 with the "unknown prefix"
/// report (`docs/acceptance/doctor.feature`); a prefix that matches something filters those
/// sections to it and expands sections 5 and 7, as documented on [`run`] — regardless of
/// `full`, since `--explain` already names exactly the sessions the caller wants to see in
/// full.
///
/// `full` governs sections 4 and 5 (`== Programs ==`, `== Events ==`) when `explain` is
/// `None`: `true` prints one line per Catalog session and one block per event file, exactly as
/// this report always has; `false` prints summary counts instead
/// ([`render_programs`]/[`render_events`]). Every other section is unaffected by `full`.
fn render(tick: &DoctorTick, explain: Option<&str>, full: bool) -> String {
    let mut out = String::new();
    render_environment(&mut out, tick);
    render_tick_cost(
        &mut out,
        tick.tick_cost,
        tick.focus_crossing.millis,
        tick.worktree_costs,
    );
    render_client_focus(&mut out, &tick.snapshot.focus, &tick.focus_crossing);
    render_config(&mut out, tick);
    render_panes(&mut out, tick);
    render_processes(&mut out, tick);
    render_wezterm_log(&mut out, tick);
    render_claude_integration(&mut out, tick);
    render_opencode_integration(&mut out, tick);
    render_wezterm_integration(&mut out, tick);
    render_worktrees(&mut out, tick);
    out.push_str(&tick.github_section);
    out.push_str(&tick.ledger_section);

    let prefix = explain.map(str::to_lowercase);
    let known_ids = known_session_ids(tick);
    let unknown_prefix = prefix.as_deref().is_some_and(|prefix| {
        !known_ids
            .iter()
            .any(|id| id.to_lowercase().starts_with(prefix))
    });
    // `--explain` already names exactly the sessions of interest, so it expands sections 4-5 to
    // full detail regardless of `--full`; only the unfiltered default report is ever summarized.
    let detailed = full || prefix.is_some();

    if unknown_prefix {
        render_unknown_prefix(&mut out, explain.unwrap_or(""), &known_ids);
    } else {
        render_programs(&mut out, tick, prefix.as_deref(), detailed);
        render_events(&mut out, tick, prefix.as_deref(), detailed);
        render_store(&mut out, tick, prefix.as_deref());
        render_derived(&mut out, tick, prefix.as_deref());
        render_lineage(&mut out, tick, prefix.as_deref());
        render_engine(&mut out, tick, prefix.as_deref());
    }
    render_notices(&mut out, tick);
    out
}

/// `== Worktrees ==` (`ADR-0031`, `ADR-0032`): git's version gate, the hide patterns and what they
/// matched, the added and hidden projects, every known repository's base, listing state, counts
/// and drawn state, and the other drawn projects' kinds. Every path and git string is another program's text, minted inert at the
/// interpolation (`ADR-0026`).
fn render_worktrees(out: &mut String, tick: &DoctorTick) {
    use agentlemancer_system::worktree_probe::BLOB_SAFE_GIT;

    let inert_path = |path: &Path| {
        InertText::from_untrusted(&path.to_string_lossy())
            .as_str()
            .to_owned()
    };
    let inert = |text: &str| InertText::from_untrusted(text).as_str().to_owned();
    let _ = writeln!(out, "== Worktrees ==");
    match tick.git_version {
        Some(version) => {
            let gate = if version >= BLOB_SAFE_GIT {
                "met"
            } else {
                "NOT met: blob-reading facts read Unknown"
            };
            let _ = writeln!(
                out,
                "git: {}.{} (worktree facts need >= {}.{}: {gate})",
                version.major, version.minor, BLOB_SAFE_GIT.major, BLOB_SAFE_GIT.minor
            );
        }
        // The probe reads the version only when a blob-reading fact needs it, and keeps only a
        // successful reading: absent says neither that nothing was asked nor that a read failed.
        None => {
            let _ = writeln!(
                out,
                "git: version unknown this tick (not read, or the read failed); worktree facts \
                 need >= {}.{}",
                BLOB_SAFE_GIT.major, BLOB_SAFE_GIT.minor
            );
        }
    }

    // Pattern counts are over what git's listings name (fresh, or the last successful one), never
    // over rows proven only by a Card or a live agent: those were not listed.
    let listed: Vec<&Path> = tick
        .snapshot
        .crypts
        .iter()
        .flat_map(|crypt| {
            crypt
                .listing
                .entries()
                .iter()
                .map(|entry| entry.path.as_path())
        })
        .collect();
    if tick.hide.patterns().is_empty() {
        let _ = writeln!(out, "hide patterns: (none)");
    } else {
        let _ = writeln!(out, "hide patterns:");
        let counts = tick.hide.match_counts(listed.iter().copied());
        for (pattern, count) in tick.hide.patterns().iter().zip(counts) {
            let _ = writeln!(
                out,
                "  {:?}: {count} of {} listed worktrees",
                inert(pattern),
                listed.len()
            );
        }
    }
    render_project_sets(out, tick);

    // Every known repository, drawn or not (Q1: Raised, added, sticky), from this
    // tick's own observation — a hidden one keeps its diagnostics.
    let derived = &tick.reconciled.derived;
    let _ = writeln!(out, "known repositories:");
    if tick.snapshot.crypts.is_empty() {
        let _ = writeln!(out, "  (none)");
    }
    for observation in &tick.snapshot.crypts {
        let _ = writeln!(
            out,
            "  {}: {}",
            inert_path(observation.root.as_path()),
            repository_detail(observation, tick)
        );
    }
    let _ = writeln!(out, "other projects drawn:");
    let others: Vec<&agentlemancer_core::domain::Crypt> = derived
        .crypts
        .iter()
        .filter(|crypt| {
            !tick
                .snapshot
                .crypts
                .iter()
                .any(|observation| observation.root == crypt.id)
        })
        .collect();
    if others.is_empty() {
        let _ = writeln!(out, "  (none)");
    }
    for crypt in others {
        let name = if crypt.id.as_path().as_os_str().is_empty() {
            "(no folder)".to_owned()
        } else {
            inert_path(crypt.id.as_path())
        };
        let _ = writeln!(out, "  {name}: {}", other_project_detail(crypt));
    }
    render_unobserved_projects(out, tick);
    let _ = writeln!(out);
}

/// The added and hidden identities neither observed as a repository nor drawn this tick
/// (slice4-r2 F-3): an added-then-hidden plain folder, or a root git could not resolve. Their kind
/// is what this tick resolved for the path, else unknown — never a probe run for the report.
fn render_unobserved_projects(out: &mut String, tick: &DoctorTick) {
    use agentlemancer_core::domain::CryptKindTag;
    let derived = &tick.reconciled.derived;
    let covered = |crypt: &agentlemancer_core::domain::CryptId| {
        tick.snapshot
            .crypts
            .iter()
            .any(|observation| observation.root == *crypt)
            || derived.crypts.iter().any(|drawn| drawn.id == *crypt)
    };
    let unobserved: Vec<&agentlemancer_core::domain::CryptId> = tick
        .tracking
        .crypts_added()
        .union(tick.tracking.crypts_hidden())
        .filter(|crypt| !covered(crypt))
        .collect();
    let _ = writeln!(out, "other known projects, not drawn:");
    if unobserved.is_empty() {
        let _ = writeln!(out, "  (none)");
    }
    for crypt in unobserved {
        let kind = match derived
            .hidden_crypts
            .iter()
            .find(|hidden| hidden.id == *crypt)
            .and_then(|hidden| hidden.kind)
        {
            Some(CryptKindTag::Repository) => "repository, not observed this tick",
            // This tick's "plain folder" is git's "not a working tree", which a repository git
            // cannot read answers too: a `.git` at or above the path, or a git directory's shape
            // at it (a bare hub), says which (slice4-r3 F-1, slice4-r4 F-1).
            Some(CryptKindTag::Folder) if crate::project::has_git_evidence(crypt.as_path()) => {
                "kind unknown this tick (git data is there, but git could not read it)"
            }
            Some(CryptKindTag::Folder) => "folder",
            Some(CryptKindTag::Home) => "home",
            Some(CryptKindTag::NoFolder) => "no folder",
            None => "kind unknown this tick",
        };
        let hidden = if tick.tracking.crypts_hidden().contains(crypt) {
            "; hidden"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "  {}: {kind}{hidden}",
            InertText::from_untrusted(&crypt.as_path().to_string_lossy()).as_str()
        );
    }
}

/// The added and hidden project paths, each minted inert (`ADR-0026`).
fn render_project_sets(out: &mut String, tick: &DoctorTick) {
    for (label, set) in [
        ("added projects", tick.tracking.crypts_added()),
        ("hidden projects", tick.tracking.crypts_hidden()),
    ] {
        if set.is_empty() {
            let _ = writeln!(out, "{label}: (none)");
            continue;
        }
        let _ = writeln!(out, "{label}:");
        for crypt in set {
            let _ = writeln!(
                out,
                "  {}",
                InertText::from_untrusted(&crypt.as_path().to_string_lossy()).as_str()
            );
        }
    }
}

/// The drawn Chamber whose worktree holds `cwd` (the longest path prefix), if any.
fn chamber_containing<'a>(
    derived: &'a agentlemancer_core::reconcile::Derived,
    cwd: &Path,
) -> Option<&'a Chamber> {
    derived
        .crypts
        .iter()
        .flat_map(|crypt| crypt.chambers.iter())
        .filter(|chamber| {
            let root = chamber.id.as_path();
            !root.as_os_str().is_empty() && cwd.starts_with(root)
        })
        .max_by_key(|chamber| chamber.id.as_path().components().count())
}

/// Where the folder doctor runs in stands, as far as local evidence says (slice 6 r1 F-4): never
/// a guess — a folder no drawn worktree holds is asked of git itself, and a question git could
/// not answer reads Unknown, never "not in a repository".
pub(crate) enum Here<'a> {
    /// A worktree this tick draws, and its folder.
    Drawn(&'a Chamber, &'a Path),
    /// A working tree no tick draws — a repository agentlemancer has not catalogued — with its
    /// branch as git's own worktree listing names it (`Ok(None)`: listed with no branch,
    /// detached), or why the listing could not say.
    Uncatalogued {
        /// The working tree's folder (`git rev-parse --show-toplevel`).
        worktree: PathBuf,
        /// Its branch, from the guarded `git worktree list`.
        branch: Result<Option<agentlemancer_core::git_facts::BranchName>, String>,
    },
    /// git positively says the folder is in no working tree.
    NotARepository,
    /// The folder could not be read, or git could not say (the reason, foreign text).
    Unknown(String),
}

/// [`Here`] for `cwd`: the drawn Chamber holding it, else what git itself says of the folder
/// — `repos` resolves its working tree, and `probe`'s guarded listing of that repository names
/// the worktree's branch. Local, read-only calls only (R18); no `gh`.
pub(crate) fn observe_here<'a, R: GitRunner>(
    derived: &'a agentlemancer_core::reconcile::Derived,
    repos: &RepoProbe,
    probe: &WorktreeProbe<R>,
    cwd: Option<&Path>,
) -> Here<'a> {
    let Some(cwd) = cwd else {
        return Here::Unknown("the current folder could not be read".to_owned());
    };
    if let Some(chamber) = chamber_containing(derived, cwd) {
        return Here::Drawn(chamber, chamber.id.as_path());
    }
    let info = match repos.resolve(cwd) {
        Ok(Some(info)) => info,
        Ok(None) => return Here::NotARepository,
        Err(error) => return Here::Unknown(error.to_string()),
    };
    let branch = match probe
        .probe_refs(
            &info.root,
            agentlemancer_core::tick_schedule::ElapsedMillis::new(0),
        )
        .listing
    {
        Ok(entries) => entries
            .into_iter()
            .find(|entry| entry.path == info.toplevel)
            .map(|entry| entry.branch)
            .ok_or_else(|| "git's worktree listing does not name this folder".to_owned()),
        Err(failure) => Err(failure.found),
    };
    Here::Uncatalogued {
        worktree: info.toplevel,
        branch,
    }
}

/// The ledger reader's name and format version, as `== Ledger ==` prints them.
const CLAUDE_LEDGER_READER_ROW: &str = "reader claude-transcript 1";

/// opencode's ledger reader's name and format version.
const OPENCODE_LEDGER_READER_ROW: &str = "reader opencode-sqlite 1";

/// omp's ledger reader's name and format version.
const OMP_LEDGER_READER_ROW: &str = "reader omp-session 1";

/// One Session's compact ledger facts, in the words of `ledger::words` (ADR-0049): `?` with
/// its reason for what is unknown, `~` before an estimate, `*` after Claude's assumed context.
fn compact_row(reading: &agentlemancer_core::ledger::LedgerReading, words: Words) -> String {
    use agentlemancer_core::ledger::words::{
        busy_compact, count_full, fact_compact, percent, time_compact, tokens_compact, usd,
    };
    use agentlemancer_core::ledger::{ContextLeft, Fact, Tokens};
    use agentlemancer_core::lexicon::Term;
    let inert = |text: &str| InertText::from_untrusted(text).as_str().to_owned();
    let f = &reading.facts;
    let count = |fact: &Fact<u64>| fact_compact(fact, |n| count_full(*n), "");
    let token = |fact: &Fact<Tokens>| fact_compact(fact, |t| tokens_compact(*t), "");
    let star = if matches!(f.window.fact, Fact::Assumed(_)) {
        "*"
    } else {
        ""
    };
    let left = match f.context_left() {
        Fact::Exact(l) | Fact::Estimated(l) | Fact::Assumed(l) | Fact::Partial(l) => match l {
            ContextLeft::Within { percent: p, .. } => format!("{}{star}", percent(p)),
            ContextLeft::Over { by } => format!("over by {}{star}", tokens_compact(by)),
        },
        other => fact_compact(&other, |_: &ContextLeft| String::new(), ""),
    };
    format!(
        "turns {} · tool calls {} · input {} · output {} · cache read {} · cache write {} \
         · reasoning {} · cached {} · context left {left} · cost {} · model {} \
         · {} {} · {} {} · {} {} · {} {} · read {} bytes",
        count(&f.turns.fact),
        count(&f.tool_calls.fact),
        token(&f.input.fact),
        token(&f.output.fact),
        token(&f.cache_read.fact),
        token(&f.cache_write.fact),
        token(&f.reasoning.fact),
        fact_compact(&f.cached(), |r| percent(r.percent()), ""),
        fact_compact(&f.cost.fact, |u| usd(*u), ""),
        fact_compact(&f.model.fact, |m| inert(&m.model), ""),
        Term::TurnTime.display(words),
        time_compact(&f.turn_time.wall),
        Term::ModelTime.display(words),
        busy_compact(&f.model_time),
        Term::ToolTime.display(words),
        busy_compact(&f.tool_time),
        Term::WaitingTime.display(words),
        time_compact(&f.waiting_time.wall),
        count_full(reading.coverage.bytes),
    )
}

/// How many steps doctor drives one Session's read before saying it could not finish.
const DOCTOR_LEDGER_STEPS: usize = 4096;

/// One tracked Session read through `reader` to a settled answer, as one compact row (or `?` with
/// the reason). `budget` is each step's budget; a step that cannot finish (a file replaced while
/// read) is asked again, and then said honestly.
fn ledger_row(
    reader: &mut dyn agentlemancer_core::ports::LedgerReader,
    card: &Card,
    budget: u64,
    steps: usize,
    words: Words,
) -> String {
    use agentlemancer_core::ports::{LedgerRequest, LedgerStep, ReadBudget};

    let inert = |text: &str| InertText::from_untrusted(text).as_str().to_owned();
    let request = LedgerRequest {
        session: card.id.session.clone(),
        folder: card.folder.clone(),
        budget: ReadBudget::new(budget),
    };
    let who = format!(
        "{} ({})",
        inert(card.id.session.as_str()),
        inert(&card.title)
    );
    for _ in 0..steps {
        match reader.read(&request) {
            Ok(LedgerStep::Complete { reading, .. }) => {
                let mut row = format!("  {who}: {}", compact_row(&reading, words));
                // Every distinct reason, with the components it holds for: the same notes `I` lists.
                for note in agentlemancer_core::ledger::words::timing_notes(words, &reading.facts) {
                    row.push_str("\n    ");
                    row.push_str(&note);
                }
                // What the window lookup saw beside the window it used (ADR-0049, amended
                // 2026-12-06): doctor's alone, `I` shows only the window.
                if let Some(note) = &reading.facts.window_note {
                    row.push_str("\n    note: ");
                    row.push_str(&agentlemancer_core::ledger::words::window_note_words(note));
                }
                return row;
            }
            Ok(LedgerStep::InProgress { .. }) => {}
            Err(error) => return format!("  {who}: ? ({})", error.reason().words()),
        }
    }
    let reason = agentlemancer_core::ledger::Reason::UnreadableSource;
    format!("  {who}: ? ({})", reason.words())
}

/// `== Ledger ==` (ADR-0049): one source row per harness — Claude
/// Code with its price-table version and transcript root, opencode with its database and catalog
/// cache, omp with its sessions root, custom models file and model cache — and, under each, one compact row per
/// **tracked** Session present this tick (bounded by what the operator tracks), each read whole
/// through a fresh reader: the compact words of `ledger::words`, `?` with its reason for what is
/// unknown, `~` before an estimate. Local files only: no transcript text, no credential, no
/// network. The roots, the Session id, the title and the model are foreign text, minted inert at
/// their interpolation (`ADR-0026`).
fn ledger_section(
    tracking: &TrackingState,
    derived: &agentlemancer_core::reconcile::Derived,
    claude_home: Result<PathBuf, paths::HomeUnknown>,
    opencode_roots: Result<agentlemancer_agents::opencode::OpencodeLedgerRoots, paths::HomeUnknown>,
    omp_agent_dir: Result<PathBuf, paths::HomeUnknown>,
    timing: (&Path, Words),
) -> String {
    let mut out = String::from("== Ledger ==\n");
    claude_ledger_rows(&mut out, tracking, derived, claude_home, timing);
    opencode_ledger_rows(&mut out, tracking, derived, opencode_roots, timing);
    omp_ledger_rows(&mut out, tracking, derived, omp_agent_dir, timing);
    out.push('\n');
    out
}

fn tracked_cards<'a>(
    tracking: &TrackingState,
    derived: &'a agentlemancer_core::reconcile::Derived,
    harness: HarnessKind,
) -> Vec<&'a Card> {
    tracking
        .tracked()
        .iter()
        .filter(|id| id.harness == harness)
        .filter_map(|id| derived.cards.iter().find(|card| card.id == *id))
        .collect()
}

fn claude_ledger_rows(
    out: &mut String,
    tracking: &TrackingState,
    derived: &agentlemancer_core::reconcile::Derived,
    claude_home: Result<PathBuf, paths::HomeUnknown>,
    timing: (&Path, Words),
) {
    use agentlemancer_agents::claude_code::ClaudeLedgerReader;
    use agentlemancer_agents::prices::PRICE_TABLE_VERSION;
    use agentlemancer_core::ledger::CLAUDE_WINDOW_NOTE;

    let inert = |text: &str| InertText::from_untrusted(text).as_str().to_owned();
    let head = format!("Claude Code: {CLAUDE_LEDGER_READER_ROW}");
    let Ok(home) = claude_home else {
        let _ = writeln!(out, "{head} · unknown · unreadable source");
        return;
    };
    let root = home.join(agentlemancer_agents::claude_code::TRANSCRIPTS_DIR_NAME);
    match std::fs::metadata(&root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let _ = writeln!(
                out,
                "{head} · no transcripts at {}",
                inert(&root.to_string_lossy())
            );
            return;
        }
        Err(_) => {
            let _ = writeln!(out, "{head} · unknown · unreadable source");
            return;
        }
        Ok(_) => {}
    }
    let tracked = tracked_cards(tracking, derived, HarnessKind::ClaudeCode);
    let _ = writeln!(
        out,
        "{head} · prices {PRICE_TABLE_VERSION} · transcripts under {} · {} tracked",
        inert(&root.to_string_lossy()),
        tracked.len()
    );
    let _ = writeln!(out, "  note: {CLAUDE_WINDOW_NOTE}");
    let mut reader = crate::timing_input::TimedReader::new(
        Box::new(ClaudeLedgerReader::new(home)),
        timing.0.to_path_buf(),
        crate::timing_input::NativeDirty::default(),
    );
    for card in tracked {
        // One step reads everything within an unbounded budget; a step that cannot finish is
        // asked again a few times.
        let _ = writeln!(
            out,
            "{}",
            ledger_row(&mut reader, card, u64::MAX, 8, timing.1)
        );
    }
}

fn opencode_ledger_rows(
    out: &mut String,
    tracking: &TrackingState,
    derived: &agentlemancer_core::reconcile::Derived,
    roots: Result<agentlemancer_agents::opencode::OpencodeLedgerRoots, paths::HomeUnknown>,
    timing: (&Path, Words),
) {
    use agentlemancer_agents::opencode::{
        CATALOG_CACHE_FILE_NAME, DATABASE_FILE_NAME, OpencodeLedgerReader,
    };
    use agentlemancer_core::ports::LEDGER_CHUNK_BYTES;

    let inert = |text: &str| InertText::from_untrusted(text).as_str().to_owned();
    let head = format!("opencode: {OPENCODE_LEDGER_READER_ROW}");
    let Ok(roots) = roots else {
        let _ = writeln!(out, "{head} · unknown · unreadable source");
        return;
    };
    let database = roots.data_dir.join(DATABASE_FILE_NAME);
    match std::fs::metadata(&database) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let _ = writeln!(
                out,
                "{head} · no database at {}",
                inert(&database.to_string_lossy())
            );
            return;
        }
        Err(_) => {
            let _ = writeln!(out, "{head} · unknown · unreadable source");
            return;
        }
        Ok(_) => {}
    }
    let catalog = roots.cache_dir.join(CATALOG_CACHE_FILE_NAME);
    let catalog = match std::fs::metadata(&catalog) {
        Ok(_) => format!("catalog {}", inert(&catalog.to_string_lossy())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            format!("catalog absent at {}", inert(&catalog.to_string_lossy()))
        }
        Err(_) => format!("catalog {} unreadable", inert(&catalog.to_string_lossy())),
    };
    let tracked = tracked_cards(tracking, derived, HarnessKind::Opencode);
    let _ = writeln!(
        out,
        "{head} · database {} · {catalog} · {} tracked",
        inert(&database.to_string_lossy()),
        tracked.len()
    );
    let mut reader = crate::timing_input::TimedReader::new(
        Box::new(OpencodeLedgerReader::new(roots)),
        timing.0.to_path_buf(),
        crate::timing_input::NativeDirty::default(),
    );
    for card in tracked {
        // The lane's own step budget: a large Session is built in bounded steps here too.
        let _ = writeln!(
            out,
            "{}",
            ledger_row(
                &mut reader,
                card,
                LEDGER_CHUNK_BYTES,
                DOCTOR_LEDGER_STEPS,
                timing.1,
            )
        );
    }
}

fn omp_ledger_rows(
    out: &mut String,
    tracking: &TrackingState,
    derived: &agentlemancer_core::reconcile::Derived,
    agent_dir: Result<PathBuf, paths::HomeUnknown>,
    timing: (&Path, Words),
) {
    use agentlemancer_agents::omp::{
        MODEL_CACHE_FILE_NAME, MODELS_FILE_NAME, OmpLedgerReader, OmpLedgerRoots, SESSIONS_DIR_NAME,
    };
    use agentlemancer_core::ports::LEDGER_CHUNK_BYTES;

    let inert = |text: &str| InertText::from_untrusted(text).as_str().to_owned();
    let head = format!("omp: {OMP_LEDGER_READER_ROW}");
    let Ok(agent_dir) = agent_dir else {
        let _ = writeln!(out, "{head} · unknown · unreadable source");
        return;
    };
    let sessions = agent_dir.join(SESSIONS_DIR_NAME);
    match std::fs::metadata(&sessions) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let _ = writeln!(
                out,
                "{head} · no sessions at {}",
                inert(&sessions.to_string_lossy())
            );
            return;
        }
        Err(_) => {
            let _ = writeln!(out, "{head} · unknown · unreadable source");
            return;
        }
        Ok(_) => {}
    }
    let file = |name: &str| {
        let path = agent_dir.join(name);
        match std::fs::metadata(&path) {
            Ok(_) => inert(&path.to_string_lossy()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                format!("absent at {}", inert(&path.to_string_lossy()))
            }
            Err(_) => format!("{} unreadable", inert(&path.to_string_lossy())),
        }
    };
    let tracked = tracked_cards(tracking, derived, HarnessKind::Omp);
    let _ = writeln!(
        out,
        "{head} · sessions under {} · models file {} · model cache {} · {} tracked",
        inert(&sessions.to_string_lossy()),
        file(MODELS_FILE_NAME),
        file(MODEL_CACHE_FILE_NAME),
        tracked.len()
    );
    let mut reader = crate::timing_input::TimedReader::new(
        Box::new(OmpLedgerReader::new(OmpLedgerRoots { agent_dir })),
        timing.0.to_path_buf(),
        crate::timing_input::NativeDirty::default(),
    );
    for card in tracked {
        let _ = writeln!(
            out,
            "{}",
            ledger_row(
                &mut reader,
                card,
                LEDGER_CHUNK_BYTES,
                DOCTOR_LEDGER_STEPS,
                timing.1,
            )
        );
    }
}

/// `== GitHub ==` (`ADR-0034`): whether the lane is on, which `gh` it would
/// run, what it asks and how often, and what it would ask for the folder doctor runs in.
///
/// R18: nothing here queries GitHub. With the lane on, `gh` is started once, as `gh --version`
/// (a local answer); with it off, **no `gh` process is started** and the `gh:` row is skipped.
/// The `this folder:` row is local too: R25's applicability ([`pr_applicability`]) of the
/// Chamber in `here`, and for a branch R44's two read-only git calls inside its worktree
/// ([`WorktreeProbe::resolve_push`]), a push URL read as GitHub only on one of `hosts`
/// (`ADR-0048`). With the lane off that row is skipped as well and reads
/// `not asked (off)` — the lane would ask nothing, so there is no destination to show, and a
/// report about a lane that is off starts no process on its behalf.
///
/// `here` is where doctor's cwd stands ([`observe_here`]): a drawn worktree, a repository
/// agentlemancer has not catalogued (said so, with the same push destination git names for its
/// branch), a folder git says is in no repository (`not in a repository`), or Unknown with the
/// reason. Every foreign string (the `gh`
/// path and its first line, branch and repository names) is minted inert (`ADR-0026`); neither
/// gh's nor git's stderr is ever shown, only agentlemancer's fixed reason words
/// ([`agentlemancer_core::github::GhUnknown::words`]).
pub(crate) fn render_github<R: GitRunner>(
    out: &mut String,
    pull_requests: bool,
    gh: &GhCli,
    probe: &WorktreeProbe<R>,
    hosts: &GithubHosts,
    here: &Here<'_>,
) {
    let inert = |text: &str| InertText::from_untrusted(text).as_str().to_owned();
    let _ = writeln!(out, "== GitHub ==");
    if pull_requests {
        let _ = writeln!(
            out,
            "lane: on (default) — config.toml [github] pull_requests = false turns it off"
        );
        let row = match gh.version() {
            GhVersion::Found { path, first_line } => format!(
                "{} · {}",
                inert(&path.to_string_lossy()),
                first_line.as_str()
            ),
            GhVersion::NotInstalled => "not installed (no gh on PATH)".to_owned(),
            GhVersion::Failed { exit: Some(code) } => {
                format!("--version failed (exit {code}; its message is not shown)")
            }
            GhVersion::Failed { exit: None } => {
                "--version failed (no exit code; its message is not shown)".to_owned()
            }
        };
        let _ = writeln!(out, "gh: {row}");
    } else {
        let _ = writeln!(
            out,
            "lane: off — config.toml [github] pull_requests = false; no gh process is started"
        );
    }
    let _ = writeln!(
        out,
        "asks: PR and checks of every worktree row the list draws, in every layout, and of the \
         worktree the detail pane or i shows · at most every {} s per branch, at once after a \
         push or commit · {} s timeout · config.toml is read at start",
        GH_TTL_MILLIS / 1000,
        GH_CALL_TIMEOUT_MILLIS / 1000
    );
    let folder = if pull_requests {
        this_folder(probe, hosts, here)
    } else {
        "not asked (off)".to_owned()
    };
    let _ = writeln!(out, "this folder: {folder}");
    let _ = writeln!(out);
}

/// [`render_github`]'s `this folder:` value with the lane on: R25's applicability of a drawn
/// Chamber, or the branch git lists for an uncatalogued working tree, and for a branch git's own
/// push destination (R44), in agentlemancer's words — its host named when it is not github.com.
fn this_folder<R: GitRunner>(
    probe: &WorktreeProbe<R>,
    hosts: &GithubHosts,
    here: &Here<'_>,
) -> String {
    let inert = |text: &str| InertText::from_untrusted(text).as_str().to_owned();
    let destination =
        |worktree: &Path, branch: &agentlemancer_core::git_facts::BranchName| match probe
            .resolve_push(worktree, branch, hosts)
        {
            Ok(push) => format!(
                "{} → asks {}{}/{} for {}",
                inert(branch.as_str()),
                if push.repo.host.is_github_com() {
                    String::new()
                } else {
                    format!("{} ", inert(push.repo.host.as_str()))
                },
                inert(&push.repo.owner),
                inert(&push.repo.name),
                inert(push.pushed_branch.as_str())
            ),
            Err(reason) => format!("Unknown — {}", reason.words()),
        };
    let (chamber, worktree) = match here {
        Here::Drawn(chamber, worktree) => (*chamber, *worktree),
        Here::NotARepository => return "not in a repository".to_owned(),
        Here::Unknown(reason) => {
            return format!(
                "Unknown — the folder could not be observed: {}",
                inert(reason)
            );
        }
        Here::Uncatalogued { worktree, branch } => {
            let what = match branch {
                Ok(Some(branch)) => destination(worktree, branch),
                Ok(None) => "no branch (detached HEAD)".to_owned(),
                Err(reason) => format!("Unknown — the branch is not known: {}", inert(reason)),
            };
            return format!("a repository agentlemancer has not catalogued — {what}");
        }
    };
    match pr_applicability(chamber) {
        PrApplicability::Ask(branch) => destination(worktree, &branch),
        PrApplicability::Inapplicable(PrInapplicable::Detached) => {
            "no branch (detached HEAD)".to_owned()
        }
        PrApplicability::Inapplicable(PrInapplicable::BareRepository) => {
            "bare repository: no branch".to_owned()
        }
        PrApplicability::Inapplicable(PrInapplicable::PlainFolder) => {
            "no git facts: plain folder".to_owned()
        }
        PrApplicability::NotAsked => "not looked at yet".to_owned(),
        PrApplicability::Unknown(reason) => format!("Unknown — {}", reason.words()),
    }
}

/// One known repository's `== Worktrees ==` detail: base, listing state with what it lists, how
/// many of those the patterns hide, and whether and how it is drawn. Every git string is minted
/// inert (`ADR-0026`); nothing not obtained is printed as a count.
fn repository_detail(
    observation: &agentlemancer_core::git_facts::CryptObservation,
    tick: &DoctorTick,
) -> String {
    use agentlemancer_core::git_facts::{GitAnswer, Listing};

    let inert = |text: &str| InertText::from_untrusted(text).as_str().to_owned();
    let base = match &observation.base {
        GitAnswer::Known { value, .. } => inert(value.name.as_str()),
        GitAnswer::Unknown(failure) => format!("unknown ({})", inert(&failure.found)),
        GitAnswer::NotAsked => "not asked".to_owned(),
        GitAnswer::NotApplicable(reason) => format!("not applicable ({reason:?})"),
    };
    let glob_hidden = observation
        .listing
        .entries()
        .iter()
        .filter(|entry| tick.hide.matches(&entry.path))
        .count();
    let listing = match &observation.listing {
        Listing::Fresh { entries, sampled } => format!(
            "listing fresh (sampled at {} ms): {} worktrees listed, {glob_hidden} hidden by pattern",
            sampled.as_u64(),
            entries.len()
        ),
        Listing::Stale {
            last,
            last_sampled,
            failed,
        } => format!(
            "listing stale ({}): {} worktrees in the last listing, sampled at {} ms, \
             {glob_hidden} hidden by pattern",
            inert(&failed.found),
            last.len(),
            last_sampled.as_u64()
        ),
        Listing::Never { failed } => format!(
            "listing never succeeded ({}): no worktree count known",
            inert(&failed.found)
        ),
    };
    let hidden = tick.tracking.crypts_hidden().contains(&observation.root);
    let drawn = match tick
        .reconciled
        .derived
        .crypts
        .iter()
        .find(|crypt| crypt.id == observation.root)
    {
        Some(crypt) if crypt.hidden => format!(
            "hidden, drawn with {} worktrees holding a living agent",
            crypt.chambers.len()
        ),
        Some(crypt) => format!("{} worktrees drawn", crypt.chambers.len()),
        None if hidden => "hidden, not drawn".to_owned(),
        None => "not drawn".to_owned(),
    };
    format!("base {base}; {listing}; {drawn}")
}

/// A drawn project no repository observation covers: its kind.
fn other_project_detail(crypt: &agentlemancer_core::domain::Crypt) -> &'static str {
    use agentlemancer_core::domain::CryptKind;
    match (&crypt.kind, crypt.hidden) {
        (CryptKind::Repository { .. }, false) => "repository, not observed this tick",
        (CryptKind::Repository { .. }, true) => {
            "repository, not observed this tick; hidden but holding a living agent"
        }
        (CryptKind::Folder, false) => "folder",
        (CryptKind::Folder, true) => "folder, hidden but holding a living agent",
        (CryptKind::Home, false) => "home",
        (CryptKind::Home, true) => "home, hidden but holding a living agent",
        (CryptKind::NoFolder, _) => "no folder",
    }
}

/// The fixed-label diagnostic rows whose values are measured by the production gather.
///
/// `list_clients_ms` is the tick's one `wezterm cli list-clients` call (`ADR-0029`, criterion 26),
/// measured around that call by the same gather and carried beside [`ProbeCosts`] rather than in
/// it — that schema's literals are pinned — exactly as the tick trace's add-only `list_clients_ms`
/// field carries it.
fn render_tick_cost(
    out: &mut String,
    cost: ProbeCosts,
    list_clients_ms: u64,
    worktrees: gather::WorktreeCosts,
) {
    let _ = writeln!(out, "== Tick cost ==");
    let _ = writeln!(out, "wezterm cli list: {} ms", cost.wezterm_list_ms);
    let _ = writeln!(out, "per-pane ps:      {} ms", cost.per_tty_ps_ms);
    let _ = writeln!(out, "tty-less listing: {} ms", cost.ttyless_ps_ms);
    let _ = writeln!(out, "per-folder git:   {} ms", cost.repo_git_ms);
    let _ = writeln!(out, "screen probes:    {} ms", cost.screen_ms);
    let _ = writeln!(
        out,
        "wezterm cli list-clients: {list_clients_ms} ms (1 call; also inside the total below)"
    );
    // The two worktree lanes (`ADR-0032`), measured around their real calls and carried beside
    // the pinned schema like the focus call; the lane's time limit is printed so its overshoot
    // shows.
    let _ = writeln!(
        out,
        "per-project git:  {} ms (refs lane; also inside the total below)",
        worktrees.per_project_git_ms
    );
    let _ = writeln!(
        out,
        "worktree facts:   {} ms ({} of at most {} rows asked; {} ms allowed per gather)",
        worktrees.worktree_facts_ms,
        worktrees.fact_rows_probed,
        agentlemancer_system::worktree_lanes::FACT_ROWS_PER_GATHER,
        agentlemancer_system::worktree_lanes::FACT_LANE_DEADLINE_MILLIS
    );
    let _ = writeln!(out, "total:            {} ms", cost.total_ms);
    let _ = writeln!(out);
}

/// What `wezterm cli list-clients` said about focus this tick, and the one thing it can never say
/// (`ADR-0029`, arc 14 criteria 16 and 17).
///
/// **Why a section of its own.** Focus is the only signal that arrives from the *mux* rather than
/// from a harness, it costs one `list-clients` per tick ([`crate::gather`]'s single crossing,
/// [`render_tick_cost`]'s row), and its absence is load-bearing: only [`FocusReading::Known`] ever
/// clears a Card's badge, so the report has to show *which* of the five readings this tick got. The
/// words below are the variant names verbatim — a paraphrase would be a second vocabulary for one
/// value, which is what this report is built not to produce.
///
/// A failed call reads `Unreachable` **and** prints the mux's own words beside it (`crossing`),
/// minted inert at the interpolation (`ADR-0026`): the error is another program's text.
fn render_client_focus(
    out: &mut String,
    focus: &agentlemancer_core::ports::FocusReading,
    crossing: &gather::FocusCrossing,
) {
    use agentlemancer_core::ports::FocusReading;
    let _ = writeln!(out, "== Focus (list-clients) ==");
    match focus {
        FocusReading::Known(pane) => {
            let _ = writeln!(
                out,
                "  reading: Known — every client that named a focused pane named pane {}",
                pane.as_u64()
            );
        }
        FocusReading::NoClients => out.push_str(
            "  reading: NoClients — the mux listed no client at all (what a headless mux \
             answers; measured)\n",
        ),
        FocusReading::NoFocusField => out.push_str(
            "  reading: NoFocusField — clients were listed and none carried a focused-pane field, \
             so no pane is named\n",
        ),
        FocusReading::Ambiguous => out.push_str(
            "  reading: Ambiguous — the clients named distinct focused panes, and choosing one \
             would be a guess\n",
        ),
        FocusReading::Unreachable => out.push_str(
            "  reading: Unreachable — the listing could not be obtained or read this tick, so \
             nothing is claimed about focus\n",
        ),
    }
    if let Some(error) = &crossing.error {
        let _ = writeln!(
            out,
            "  error: {} — mapped to Unreachable, never to NoClients",
            InertText::from_untrusted(error.trim_end()).as_str()
        );
    }
    // One logical line, like every other row here: a `\n` inside a `\`-continued literal loses
    // the next line's indent, so the paragraph would fall out of its section.
    out.push_str(
        "  limit: `focused_pane_id` persists when WezTerm loses OS focus (measured on Linux \
         under niri, ADR-0029) and the listing carries nothing that marks the loss, so this \
         build cannot tell \"you are looking at this pane\" from \"WezTerm is the \
         unfocused window you left open\". That is why no focus reading clears a Done \
         (ADR-0041): only a Jump or a click on the Card's row does. The reading still ranks the \
         go-to picker's places. \
         How long the terminal has gone without a keystroke is deliberately not consulted: no \
         threshold is measured here.\n",
    );
    let _ = writeln!(out);
}

/// Section 1: data dir, config dir, events root, binary path, current time, and the `focus:` row
/// ([`render_focus`]).
fn render_environment(out: &mut String, tick: &DoctorTick) {
    let _ = writeln!(out, "== Environment ==");
    let _ = writeln!(out, "data dir:    {}", tick.data_dir.display());
    let _ = writeln!(out, "config dir:  {}", scrub_path_prose(&tick.config_dir));
    let _ = writeln!(out, "events root: {}", tick.events_root.display());
    match &tick.binary {
        Ok(path) => {
            let _ = writeln!(out, "binary path: {}", path.display());
        }
        Err(error) => {
            let _ = writeln!(out, "binary path: unresolvable ({error})");
        }
    }
    let _ = writeln!(
        out,
        "now:         {} ({} ms since epoch)",
        human_utc(tick.now),
        tick.now.as_millis()
    );
    render_focus(out);
    let _ = writeln!(out);
}

/// The `focus:` row (`ADR-0014`, "Focus is reported, not inferred"; QA round 2, "make focus
/// falsifiable").
///
/// A fresh, never-touched [`UiState`] is exactly what a running sidebar's `focus` field looks
/// like before its first `TerminalEvent::Focus` — and, structurally, the *only* thing this row
/// can ever show: `doctor` opens no terminal (this module's own doc, "The TUI cannot be driven or
/// observed by automated tooling"), sends no `EnableFocusChange`, and reads no
/// `Event::FocusGained`/`FocusLost`, so no report can ever reach it. That is worth stating in
/// full rather than leaving unsaid — a reader who sees `Focused` here and assumes doctor just
/// confirmed the sidebar is focused would be reading a claim this tick never made.
fn render_focus(out: &mut String) {
    let ui = UiState::new();
    let claim = match ui.focus() {
        PaneFocus::Focused => "Focused",
        PaneFocus::Unfocused => "Unfocused",
    };
    let basis = if ui.focus_reported() {
        "an explicit terminal report"
    } else {
        "the default — no report has arrived"
    };
    let _ = writeln!(
        out,
        "focus:       {claim} ({basis}); doctor's own tick opens no terminal and enables no \
         focus reporting, so this row can only ever show the untouched default — a running \
         sidebar's own claim can differ the moment its terminal reports a change"
    );
}

/// The `[github]` row of the "== Config ==" section (`ADR-0034`, `ADR-0048`): `github.pull_requests`
/// and its value, the Enterprise hosts `github.hosts` adds to github.com, under the sub-label
/// `github:` (the dotted key would run past this section's value column, as `portal:` and
/// `programs:` avoid too), and that `config.toml` is read once at start.
fn render_github_config_row(out: &mut String, tick: &DoctorTick) {
    let hosts: Vec<String> = std::iter::once(GITHUB_COM.to_owned())
        .chain(
            tick.config
                .github
                .hosts
                .iter()
                .map(|host| InertText::from_untrusted(host.as_str()).as_str().to_owned()),
        )
        .collect();
    let _ = writeln!(
        out,
        "github:           pull_requests = {} (accepted: {}) · hosts: {} — config.toml is read \
         at start; a change takes effect on the next start",
        tick.config.github.pull_requests,
        GithubConfig::accepted().join(", "),
        hosts.join(", ")
    );
}

/// The two `[theme]` rows of the "== Config ==" section (`ADR-0014`).
///
/// Its own function only because [`render_config`] is at its line budget; the rows belong to that
/// section and are printed in its column layout. They answer two different questions: "which
/// palette am I looking at", and "which glyph table is my font being asked to draw". The tier is
/// the one a reader is most likely to have to change, because it is the only setting in this file
/// that depends on a fact about their machine agentlemancer deliberately refuses to guess.
fn render_theme_rows(out: &mut String, tick: &DoctorTick) {
    let _ = writeln!(
        out,
        "theme.name:       {} (accepted: {})",
        tick.config.theme.name.key(),
        ThemeChoice::accepted().join(", ")
    );
    let _ = writeln!(
        out,
        "theme.tier:       {} (accepted: {})",
        tick.config.theme.tier.key(),
        GlyphTier::accepted().join(", ")
    );
    let _ = writeln!(
        out,
        "theme.per_state:  {} (true = distinct shapes, false = one dot for every state)",
        tick.config.theme.per_state == PerState::Distinct
    );
    render_theme_loaded(out, tick);
    render_glyph_probes(out);
    render_presentation_rows(out, tick);
}

/// One `== Config ==` presentation row, its label padded to the value column.
fn presentation_row(out: &mut String, label: &str, value: &str) {
    let _ = writeln!(
        out,
        "{label:<18}{}{value}",
        if label.len() >= 18 { " " } else { "" }
    );
}

/// One row per `Invalid` note of `theme` whose dotted path is exactly `path`: a table-level refusal
/// (`theme.harnesses`, `theme.harnesses.<h>`), its reason inert.
fn table_refusals(out: &mut String, theme: &crate::config::ThemeConfig, path: &str, label: &str) {
    for note in &theme.customization {
        if let crate::config::Customization::Invalid {
            path: found,
            reason,
        } = note
            && found == path
        {
            presentation_row(out, label, InertText::from_untrusted(reason).as_str());
        }
    }
}

/// The presentation rows of the "== Config ==" section (`ADR-0051`): the effective mode and the
/// words it speaks, each harness's effective class and avatar with the reason a field fell back
/// (and a malformed table's reason), and every startup theme notice.
///
/// This report's own labels are deliberately not translated (`agentlemancer_core::lexicon`'s module
/// doc, "What deliberately does not translate"): a `doctor` row is pasted into bug reports and read
/// by agents, so its left column is an interface. `class`/`avatar` rows say `(inactive in plain)`
/// while the mode is plain: reported, not drawn. Every foreign string — a class, a key, a reason —
/// is minted inert at its interpolation (`ADR-0026`).
fn render_presentation_rows(out: &mut String, tick: &DoctorTick) {
    let theme = &tick.config.theme;
    let row = presentation_row;
    row(out, "theme mode:", theme.mode.key());
    if let Some(refusal) = &theme.mode_refusal {
        row(
            out,
            "theme refusal:",
            InertText::from_untrusted(&refusal.message()).as_str(),
        );
    }
    row(out, "theme words:", theme.mode.words().key());
    let inactive = if theme.mode == agentlemancer_ui::ThemeMode::Plain {
        " (inactive in plain)"
    } else {
        ""
    };
    table_refusals(out, theme, "theme.harnesses", "harnesses refusal:");
    for (short, harness) in [
        ("cc", HarnessKind::ClaudeCode),
        ("oc", HarnessKind::Opencode),
        ("om", HarnessKind::Omp),
    ] {
        let decoration = theme.harnesses.get(harness);
        row(
            out,
            &format!("class {short}:"),
            &format!(
                "{}{inactive}",
                InertText::from_untrusted(&decoration.class).as_str()
            ),
        );
        let path = format!("theme.harnesses.{short}.");
        table_refusals(
            out,
            theme,
            &format!("theme.harnesses.{short}"),
            &format!("harness {short} refusal:"),
        );
        for field in ["class", "avatar"] {
            if field == "avatar" {
                row(
                    out,
                    &format!("avatar {short}:"),
                    &format!("{}{inactive}", decoration.avatar.key()),
                );
            }
            for note in &theme.customization {
                if let crate::config::Customization::Invalid {
                    path: found,
                    reason,
                } = note
                    && *found == format!("{path}{field}")
                {
                    row(
                        out,
                        &format!("{field} {short} refusal:"),
                        InertText::from_untrusted(reason).as_str(),
                    );
                }
            }
        }
    }
    for notice in tick.config.theme_notices() {
        row(out, "theme notice:", &notice.text);
    }
}

/// The `theme.setting`/`theme.loaded` rows: whether `tick.config.theme.name` actually loaded, or
/// was refused — at either of the two points a `[theme]` value can be refused, each under its own
/// label so a substituted setting and a failed theme file never blur into one fact
/// (`ADR-0014`, QA round 2; delta review).
///
/// Two independent sources, both printed in their own words, never re-summarized (the same
/// discipline [`render_engine`]'s rows follow for a different evidence channel — a rule id from the
/// manifest, never a paraphrase of it):
///
/// - [`Config::theme::refusals`](crate::config::ThemeConfig::refusals): a `name`, `tier`, or
///   `per_state` `config::load` could not even recognize, already folded to that key's default by
///   the time this tick's `tick.config` was built — one row per entry, in
///   [`config::CosmeticRefusal::message`]'s own words. This is the row that used to be dead:
///   before the carve-out, a value like this refused the whole process at startup, so `gentle doctor`
///   never ran to print it.
/// - [`load_design`], resolved fresh here — the same function `crate::run::Shell::open` draws
///   with, so this report can never disagree with what the sidebar is actually showing — for a
///   *recognized* theme whose file then failed its own contrast or uniqueness checks
///   (`ThemeError`'s `Display`).
fn render_theme_loaded(out: &mut String, tick: &DoctorTick) {
    for refusal in &tick.config.theme.refusals {
        let _ = writeln!(out, "theme.setting:    refused — {}", refusal.message());
    }

    let design = load_design(
        tick.config.theme.name,
        Glyphs::new(tick.config.theme.tier, tick.config.theme.per_state),
    );
    match design.refusal {
        None => {
            let _ = writeln!(
                out,
                "theme.loaded:     ok — {} loaded and passed every contrast and uniqueness check",
                tick.config.theme.name.key()
            );
        }
        Some(refusal) => {
            let _ = writeln!(
                out,
                "theme.loaded:     refused — {refusal}; drawing the built-in default instead"
            );
        }
    }
}

/// Every Card state's glyph in the state order [`state_label`] uses, in every tier — one line per
/// tier, in the order `gentle doctor` prints them ([`GlyphTier::ALL`]'s own doc): the escape hatch the
/// tier setting exists for is real only if a user can *see* what each tier actually draws on their
/// own font, rather than being told a codepoint is "probably fine" (`design/glyphs.toml`'s header).
/// A tier whose Busy glyph turns ([`GlyphTier::busy_frames`]) ends its line with every frame, so
/// the turning glyphs are probed too.
fn render_glyph_probes(out: &mut String) {
    const STATES: [CardState; 5] = [
        CardState::Dead,
        CardState::Busy,
        CardState::Waiting,
        CardState::Idle,
        CardState::Unknown,
    ];
    for tier in GlyphTier::ALL {
        let label = format!("glyphs.{}:", tier.key());
        let glyphs = STATES
            .into_iter()
            .map(|state| format!("{} {}", tier.state(state), state_label(state)))
            .collect::<Vec<_>>()
            .join("  ");
        let frames = tier.busy_frames();
        let turning = if frames.len() > 1 {
            format!("  {} turning", frames.concat())
        } else {
            String::new()
        };
        let _ = writeln!(out, "{label:<18}{glyphs}{turning}");
    }
}

/// `config.toml`: the resolved path, whether it existed, the effective values, and any
/// unknown-key warnings (`crate::config`'s own "Failure honesty" — an unreadable file, invalid
/// TOML, or an unrecognized value already stopped `gather_tick` before this ever renders, same
/// as an unresolvable data dir; what reaches here is always a successfully loaded config,
/// existing or defaulted).
///
/// Not one of the numbered sections `docs/acceptance/doctor.feature` enumerates — this section
/// was added after that list was written, and CONTEXT.md's instruction to fix the doc that
/// disagrees with the code applies to `crate::config`'s own module docs, not to renumbering an
/// acceptance scenario outside this change's scope.
fn render_config(out: &mut String, tick: &DoctorTick) {
    let _ = writeln!(out, "== Config ==");
    let _ = writeln!(
        out,
        "path:             {}",
        scrub_path_prose(&tick.config_path)
    );
    let _ = writeln!(out, "existed:          {}", tick.config_existed);
    let _ = writeln!(
        out,
        "arrivals.mode:    {} (accepted: {})",
        tick.config.arrivals.mode,
        ArrivalMode::accepted().join(", ")
    );
    let _ = writeln!(
        out,
        "hints:            {} (accepted: {})",
        tick.config.hints,
        HintMode::accepted().join(", ")
    );
    // Reported even though it changes no verdict in this report: it is the one setting that
    // makes agentlemancer *write* into a pane it does not own, so "is that on?" must be answerable
    // from the same read-only command as everything else.
    let _ = writeln!(
        out,
        "portal.animation: {} (accepted: {})",
        tick.config.portal.animation,
        PortalConfig::accepted().join(", ")
    );
    render_github_config_row(out, tick);
    render_theme_rows(out, tick);
    // What every Summon and Resurrect will actually exec (`ADR-0010`) — the two `[programs]` rows
    // and, beneath them, the shell that resolves them. Sub-labels rather than
    // `programs.opencode:`, for the same reason `portal:` uses them below: a row whose label ran
    // past this section's value column would break a report meant to be read line by line.
    //
    // The login-shell row reports availability rather than gating on it: there is no fallback
    // shell, so a machine without `/bin/zsh` is a machine where every spawn fails, and "why did
    // every Resurrect fail?" must be answerable from this read-only command.
    // One row per `HarnessKind::ALL` entry rather than two hand-written lines (H1/M9): a third
    // Harness gets its `[programs]` row for free instead of being silently left off the report.
    for harness in HarnessKind::ALL {
        let _ = writeln!(
            out,
            "programs:         {:<9}{}",
            agentlemancer_agents::hook::harness_token(harness),
            HarnessesConfig::describe(tick.config.programs.path(harness))
        );
    }
    let _ = writeln!(
        out,
        "programs:         via      {} {} ({})",
        login_shell::LOGIN_SHELL,
        login_shell::LOGIN_SHELL_FLAGS.join(" "),
        if login_shell::is_available() {
            "present"
        } else {
            match tick.config.words() {
                Words::Necromancer => {
                    "MISSING — every Summon and Resurrect will fail until it is installed"
                }
                Words::Plain => "MISSING — every Start and Resume will fail until it is installed",
            }
        }
    );
    // The sidecar's own bytes, never presented as current truth, labelled for exactly what they
    // are — and the validated result beside it, from the same `validate_portal` the sidebar itself
    // runs (`ADR-0007`). A reader who only reads one line should read the validated one.
    //
    // `remembered`/`validated` pad to the same 11 columns rather than the label growing past
    // this section's own value column (`path:`, `existed:`, `arrivals.mode:`, `hints:`,
    // `portal.animation:` — the widest, which is what sets it) — a report meant to be checked
    // line by line must not have one row that breaks the column.
    let _ = writeln!(out, "portal:           remembered {}", tick.portal);
    let _ = writeln!(
        out,
        "portal:           validated  {}",
        tick.portal_validated
    );
    // The Shadowrealm, from this same tick's own observation and nothing remembered
    // (`ADR-0009`'s 2026-08-10 addendum) — panes rather than Cards, deliberately: a banished pane
    // may hold no Session agentlemancer knows about, and a Card count would claim a join this row never
    // made.
    let census = wezterm::ShadowrealmCensus::of(&tick.snapshot.panes);
    let _ = writeln!(
        out,
        "realm:            {}",
        if census.is_empty() {
            "nothing banished".to_owned()
        } else {
            format!(
                "{} pane{} across {} window{}",
                census.panes().len(),
                if census.panes().len() == 1 { "" } else { "s" },
                census.windows().len(),
                if census.windows().len() == 1 { "" } else { "s" },
            )
        }
    );
    if tick.config.arrivals.mode == ArrivalMode::Portal {
        if tick.portal.pane.is_none() {
            // The same wording the sidebar shows for the same situation, from the same function,
            // so a user reading either learns the same remedy.
            let _ = writeln!(
                out,
                "                  {}",
                crate::execute::no_portal_designated_notice(tick.config.words()).detail
            );
        } else if let Some(notice) = portal_gone_notice(
            &tick.portal,
            &tick.portal_validated,
            tick.config.arrivals.mode,
            &tick.snapshot.panes,
            &[],
            tick.config.words(),
        ) {
            // The same notice the sidebar itself would show for this exact disagreement — never
            // a second, doctor-only spelling of the same remedy (`ADR-0007`).
            let _ = writeln!(out, "                  {}", notice.detail);
        }
    }
    if tick.config_unknown_keys.is_empty() {
        let _ = writeln!(out, "unknown keys:     (none)");
    } else {
        let _ = writeln!(out, "unknown keys:");
        for key in &tick.config_unknown_keys {
            let _ = writeln!(out, "  {key}");
        }
    }
    let _ = writeln!(out);
}

/// Section 2: every pane the Mux reported, or its error verbatim.
///
/// `PaneObservation` carries no title and no separate hostname field — a remote-host or
/// title-less pane is exactly the `cwd: None` / no-title case its own fields already record,
/// so nothing here is invented to fill a column the port does not have.
///
/// Each pane also gets an `identity:` line — exactly what `agentlemancer_core::pane_identity`'s
/// [`session_in_pane`] answers for that pane this same tick, the same decision `gentle raise
/// <pane-id>` (wave 28) makes before it writes anything. This is the one place that question is
/// answerable without actually running `gentle raise`: a user staring at a pane wondering "why won't
/// Raise work here" already knows to run `doctor`, and the honest word — `Identified`, or one of
/// `session_in_pane`'s refusals, worded exactly as `gentle raise` itself would word it — is right
/// beside the pane it is about.
fn render_panes(out: &mut String, tick: &DoctorTick) {
    let _ = writeln!(out, "== Panes ==");
    if let PortReach::Unreadable { expected, found } = &tick.snapshot.panes_reach {
        let _ = writeln!(
            out,
            "mux unreadable: expected {expected}, found: {}",
            InertText::from_untrusted(found).as_str()
        );
    }
    if tick.snapshot.panes.is_empty() {
        let _ = writeln!(out, "  (none observed)");
    }
    for pane in &tick.snapshot.panes {
        let _ = writeln!(
            out,
            "  pane {} (tab {}, window {}): tty={} cwd={}",
            pane.pane.as_u64(),
            pane.tab.as_u64(),
            pane.window.as_u64(),
            pane.tty
                .as_ref()
                .map_or("(none)".to_owned(), |tty| InertText::from_untrusted(
                    tty.as_str()
                )
                .as_str()
                .to_owned()),
            pane.cwd.as_ref().map_or(
                "(none — local pane with none reported, or a remote host)".to_owned(),
                |cwd| scrub_path_prose(cwd)
            ),
        );
        let _ = writeln!(
            out,
            "    identity: {}",
            describe_pane_identity(
                &session_in_pane(&tick.snapshot, pane.pane),
                pane.pane,
                tick.config.words(),
            )
        );
    }
    let _ = writeln!(out);
}

/// One line naming what [`session_in_pane`] answered for a pane — the accepted Session,
/// harness-qualified with the pid that named it, or the refusal `gentle raise` itself would print.
///
/// Never a second spelling of a refusal: every non-[`PaneIdentity::Identified`] outcome is
/// rendered through [`PaneIdentity::refusal_in`] itself, in the same vocabulary `gentle raise
/// <pane-id>` bails out with, so this report and that command can never disagree about why a
/// pane was refused, in either vocabulary.
fn describe_pane_identity(identity: &PaneIdentity, pane: PaneId, words: Words) -> String {
    match identity {
        PaneIdentity::Identified { session, pid } => {
            let noun = match words {
                Words::Necromancer => "Session",
                Words::Plain => "session",
            };
            format!(
                "{} {noun} {} (pid {})",
                session.harness.display_name(),
                InertText::from_untrusted(session.session.as_str()).as_str(),
                pid.as_u32(),
            )
        }
        other => other
            .refusal_in(pane, words)
            .unwrap_or_else(|| "unidentified".to_owned()),
    }
}

/// Section 3: every process the ports observed, or the process table's error verbatim.
///
/// `harness=` is the attribution the pass itself computed and stored on the observation
/// (`ProcessObservation::harness`, filled in `gather` from
/// `agentlemancer_agents::recognition::recognize_agent_process`) — printed rather than
/// re-derived, so what doctor shows is exactly what `reconcile` weighed. Not merely
/// informational any more: `reconcile`'s Rule L2 grants a pane-occupancy liveness claim only when
/// some process on that pane's tty is attributed to the Session's own Harness, so an
/// `unattributed` line here beside a Card that went `Dead` is the first thing to read when
/// liveness looks wrong.
fn render_processes(out: &mut String, tick: &DoctorTick) {
    let _ = writeln!(out, "== Processes ==");
    if let PortReach::Unreadable { expected, found } = &tick.snapshot.processes_reach {
        let _ = writeln!(
            out,
            "process table unreadable: expected {expected}, found: {}",
            InertText::from_untrusted(found).as_str()
        );
    }
    // Which ttys, and how many — never "the processes are unreadable" over every Card. The
    // per-tty listing is keyed by tty precisely so one pane's failure answers for one pane
    // (`R55-CORE-001`), and a report that folded them again would undo that here.
    let unreadable_ttys = tick.snapshot.tty_processes_reach.unreadable();
    if unreadable_ttys.is_empty() {
        let _ = writeln!(
            out,
            "per-tty listing: every tty this tick asked about answered"
        );
    } else {
        let _ = writeln!(
            out,
            "per-tty listing: {} of {} inspected ttys unreadable; every other tty answered",
            unreadable_ttys.len(),
            tick.snapshot
                .panes
                .iter()
                .filter_map(|pane| pane.tty.as_ref())
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        );
        for (tty, found) in &unreadable_ttys {
            let _ = writeln!(
                out,
                "  {} unreadable: {}",
                InertText::from_untrusted(tty.as_str()).as_str(),
                InertText::from_untrusted(found).as_str()
            );
        }
    }
    if tick.snapshot.processes.is_empty() {
        let _ = writeln!(out, "  (none observed)");
    }
    for process in &tick.snapshot.processes {
        let harness = process.harness.map_or_else(
            || "unattributed".to_owned(),
            |harness| harness.display_name().to_owned(),
        );
        // `tty=none` is a fact worth printing, not a gap: it is how a detached agent process
        // looks — observed, attributed, alive, and in nobody's pane (`gather`, "Which processes
        // are observed"; `reconcile` Rule L1).
        let tty = process
            .tty
            .as_ref()
            .map_or("none", agentlemancer_core::ports::TtyName::as_str);
        let _ = writeln!(
            out,
            "  pid {} tty={tty} command={:?} args={:?} harness={harness}",
            process.pid.as_u32(),
            process.command,
            process.args,
        );
    }
    let _ = writeln!(out);
}

/// Not one of the numbered sections `docs/acceptance/doctor.feature` enumerates, same as
/// `render_config` above — added after that list was written.
///
/// `WezTerm`'s own GUI log, scanned for the diagnostic that solved a real incident: a config
/// callback throwing on every keypress prints nothing to the sidebar or the pane it fired
/// in — the only trace is an `ERROR` line in `WezTerm`'s own log naming a `user-defined-N`
/// event, followed by a Lua stack traceback naming the exact `~/.wezterm.lua` line at fault
/// (`docs/wezterm-notes.md`, "A callback that throws fails silently"). That is a `WezTerm`
/// question, not an agentlemancer one — this build never installs or reads that config — but "a key
/// silently does nothing" is indistinguishable from an agentlemancer problem until *something* points
/// at the real cause, and this is the one place that can: `agentlemancer doctor` runs from the same
/// terminal a user already brings every other question to.
///
/// Read-only and best-effort by construction (`gather_wezterm_log`, `paths::wezterm_data_dir`):
/// an absent directory, an absent log, or an unreadable one all degrade to
/// `(no GUI log found)`, never to a reason this report fails to print. The file picked and every
/// line quoted are both heuristics — `pick_wezterm_gui_log`'s "most recently modified" guess at
/// which pid is the running GUI, and a fixed 64 KiB tail rather than the whole (possibly very
/// long-lived) file — and the section heading says so, so a reader never mistakes either for a
/// certainty.
fn render_wezterm_log(out: &mut String, tick: &DoctorTick) {
    if let Some(path) = &tick.wezterm_log.path {
        let _ = writeln!(
            out,
            "== WezTerm config callbacks (heuristic; read from {}) ==",
            scrub_path_prose(path)
        );
        if tick.wezterm_log.entries.is_empty() {
            let _ = writeln!(out, "(none found in the tail)");
        } else {
            // An entry is several log lines (an ERROR summary and its traceback): each line is
            // minted on its own and quoted behind `  | `, so the traceback keeps its shape and no
            // line of WezTerm's log can pass for a header or a row of this report.
            for entry in &tick.wezterm_log.entries {
                for line in entry.lines() {
                    let _ = writeln!(out, "  | {}", InertText::from_untrusted(line).as_str());
                }
            }
        }
    } else {
        let _ = writeln!(out, "== WezTerm config callbacks (heuristic) ==");
        let _ = writeln!(out, "(no GUI log found)");
    }
    let _ = writeln!(out);
}

/// Not one of the numbered sections `docs/acceptance/doctor.feature` enumerates, same as
/// `render_config`/`render_wezterm_log` above.
///
/// `agentlemancer doctor`'s answer to "did `gentle integration install opencode` actually take, both
/// halves?" (`ADR-0011`): the server plugin (`v4`), the generated TUI package (`tui-v4`), and
/// whether `tui.json`/`tui.jsonc` names that exact package — read straight off disk, independent
/// of `snapshot.programs` (which only ever asks opencode's `SQLite` catalog) and of
/// `tick.tracking` (which knows nothing about Integration files at all). Best-effort and never a
/// reason this tick fails: an unresolvable root degrades to one line naming why, exactly like
/// every other section's own reach.
struct OpencodeIntegrationTick {
    /// `Ok` once every opencode root this section needs resolved; `Err` naming why not — the
    /// same [`paths::HomeUnknown`] failure `render_environment`'s binary line already tolerates.
    status: Result<OpencodeIntegrationFindings, String>,
}

/// The three targets `ADR-0011`'s install plans, each checked independently.
struct OpencodeIntegrationFindings {
    server_plugin: (PathBuf, ArtifactMatch),
    tui_manifest: (PathBuf, ArtifactMatch),
    tui_entry: (PathBuf, ArtifactMatch),
    tui_config_entry: TuiConfigEntryFinding,
}

impl OpencodeIntegrationFindings {
    /// Each artifact's finding with this build's twin binary's findings (`twin`) taken into
    /// account ([`match_or_twin`]). The tui config entry names the package, not a binary, so it
    /// is this build's own finding unchanged.
    fn or_twin(self, twin: &Self) -> Self {
        let merge = |(path, own): (PathBuf, ArtifactMatch), twin: &(PathBuf, ArtifactMatch)| {
            (path, match_or_twin(own, Some(twin.1)))
        };
        Self {
            server_plugin: merge(self.server_plugin, &twin.server_plugin),
            tui_manifest: merge(self.tui_manifest, &twin.tui_manifest),
            tui_entry: merge(self.tui_entry, &twin.tui_entry),
            tui_config_entry: self.tui_config_entry,
        }
    }
}

/// Whether a generated file this build could have produced is there, matches exactly, is ours but
/// of another generation, or differs in a way this build cannot explain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtifactMatch {
    /// Nothing at that path.
    Absent,
    /// There, byte-for-byte what this build would write today — as either of its two binary
    /// names ([`paths::twin_bin`]): `gentle` and `agentlemancer` are one CLI.
    Matches,
    /// There, agentlemancer's own, and marked with a **different** agentlemancer marker than this build
    /// writes: an older agentlemancer installed it. Install recognizes it and rewrites it in place,
    /// which is the one difference from [`ArtifactMatch::Differs`] a user can act on.
    Outdated,
    /// There, but not byte-for-byte what this build would write — a hand edit over this build's
    /// marker, or a file agentlemancer never generated at all. Doctor cannot tell those apart from
    /// content alone, and says so rather than guessing which one it is.
    Differs,
}

/// Read-only findings for the host-terminal Integration.
struct WeztermIntegrationTick {
    /// Module path and byte match against this build's rendering.
    module: (PathBuf, BridgeModuleFinding),
    /// niri's window list reduced to marker counts (`ADR-0038` C4, design R14): `None` when
    /// agentlemancer's own environment has no non-empty `NIRI_SOCKET`, and then niri was not asked.
    raise: Option<Result<WindowMarks, NiriWindowsError>>,
}

/// The narrow claims doctor may make about the module file at the install path.
///
/// [`ArtifactMatch`]'s three answers plus the one it cannot make: a path that is *there* and
/// unreadable — a directory, a permission wall, a special file. Folding that into
/// [`ArtifactMatch::Absent`] (which is what a bare `Err(_)` arm does) is **false evidence**: the
/// user is told to install a file that is already in the way, and the remedy they are handed
/// cannot work. Its own variant so the row says what was found and why it could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
enum BridgeModuleFinding {
    /// Nothing at that path (`ENOENT`, and only `ENOENT`).
    Absent,
    /// There, byte-for-byte what this build would write today.
    Matches,
    /// There, not this build's bytes, and its version line names an **older** bridge version
    /// than this build writes (`ADR-0036`): an older agentlemancer installed it, and install rewrites
    /// it in place — the one difference from [`BridgeModuleFinding::Differs`] a user can act on.
    Outdated {
        /// The version the installed module's first line names.
        version: u32,
    },
    /// There, but not byte-for-byte what this build would write and not an older version — a
    /// hand edit, a newer agentlemancer's module, or a file agentlemancer never generated at all.
    Differs,
    /// There in some form, and unreadable: the operating system's own reason, verbatim.
    Unreadable {
        /// The OS error as reported, which names what is wrong (`Is a directory`, `Permission
        /// denied`) — never bytes read off the file, because none could be read.
        reason: String,
    },
}

/// Reads the module's bytes without claiming the handler is loaded, and — only when `niri_socket` is given —
/// niri's window list.
///
/// The module finding compares the file at the path install writes with what *this* build would write for the focus
/// token the file carries ([`agentlemancer_system::bridge::is_current_module`]). There is no feed finding: the module
/// writes no focus feed and the cockpit reads none (`ADR-0025`'s 2026-11-13 amendment); a feed an older module wrote
/// is left where it is and never mentioned. `niri_socket` is agentlemancer's own non-empty `NIRI_SOCKET`,
/// passed in so this function never reads the environment ([`gather_niri_raise`]).
fn gather_wezterm_integration(
    config_dir: &Path,
    niri_socket: Option<std::ffi::OsString>,
) -> WeztermIntegrationTick {
    let integration =
        agentlemancer_system::bridge::BridgeIntegration::new(config_dir.to_path_buf());
    let module_path = integration.module_path();
    let module = (module_path.clone(), bridge_module_finding(&module_path));
    WeztermIntegrationTick {
        module,
        raise: gather_niri_raise(niri_socket, NiriCli::for_socket),
    }
}

/// The `raise:` row's finding (`ADR-0038` C4, design R14): without a socket, nothing is run and
/// there is no finding; with one, exactly one read-only, time-bounded `niri msg --json windows`
/// through the [`NiriCli`] `niri` builds for it.
fn gather_niri_raise(
    niri_socket: Option<std::ffi::OsString>,
    niri: impl FnOnce(std::ffi::OsString) -> NiriCli,
) -> Option<Result<WindowMarks, NiriWindowsError>> {
    niri_socket.map(|socket| niri(socket).window_marks())
}

/// Renders the `WezTerm` Integration section in mechanism wording.
///
/// Two rows, plus a third on niri — `module` (the file at the install path, byte-compared against
/// this build's module; never a liveness claim — a matching file says nothing about whether the handler is running
/// right now, `D9`; there is no `feed` row since bridge v5, A29), `raise` (only when agentlemancer's own `NIRI_SOCKET` is set: how many `WezTerm`
/// windows niri lists and how many carry the title marker, never a title and never a claim that a
/// raise works — the handler runs in `WezTerm`'s environment, which doctor cannot see; step0-r3
/// F-3), and the fixed `polling: available` row. The module row may instead
/// report that the path is occupied by something that could not be read, in the operating
/// system's own words: `absent` is reserved for a path with nothing at it, because it is also a
/// remedy, and a remedy handed to a user whose path is already occupied is false evidence. The floating words `live`,
/// `active` and `loaded` never appear (`D9`); the only place the module's own file name is
/// mentioned is the module row's path, which is prose and therefore scrubbed.
fn render_wezterm_integration(out: &mut String, tick: &DoctorTick) {
    let _ = writeln!(out, "== Integration (wezterm) ==");
    let _ = writeln!(
        out,
        "  module: {}",
        describe_wezterm_module(&tick.wezterm_integration.module)
    );
    if let Some(raise) = &tick.wezterm_integration.raise {
        let _ = writeln!(out, "  raise: niri — {}", describe_niri_raise(raise));
    }
    let _ = writeln!(out, "  polling: available");
    let _ = writeln!(out);
}

/// What checking `tui.json`/`tui.jsonc` for agentlemancer's package found.
enum TuiConfigEntryFinding {
    /// Neither `tui.json` nor `tui.jsonc` exists.
    NoConfigFile,
    /// A file exists but is not valid UTF-8 or not valid JSON.
    Unreadable { path: PathBuf, reason: String },
    /// A file exists and parses, but its `plugin` key is present and is not a JSON array.
    WrongShape { path: PathBuf },
    /// A file exists and parses, but its `plugin` array (if any) does not name this package.
    Missing { path: PathBuf },
    /// A file exists, parses, and its `plugin` array names this exact package.
    Present { path: PathBuf },
    /// The package path itself is not valid UTF-8, so it could never have been written into (or
    /// found inside) a JSON string in the first place.
    PackageNotUtf8,
}

/// [`OpencodeIntegrationTick`]'s impure half: resolves opencode's roots exactly as
/// `crate::harnesses::adapters`/`crate::integrate` do, then reads whatever is on disk.
fn gather_opencode_integration(
    binary: &Result<PathBuf, String>,
    events_root: &Path,
) -> OpencodeIntegrationTick {
    let opencode_for = |bin: PathBuf| -> Result<Opencode, String> {
        Ok(Opencode::new(
            paths::opencode_data_dir().map_err(|error| error.to_string())?,
            paths::opencode_plugin_dir().map_err(|error| error.to_string())?,
            paths::opencode_config_dir().map_err(|error| error.to_string())?,
            paths::opencode_tui_package_dir().map_err(|error| error.to_string())?,
            bin,
            events_root.to_path_buf(),
        ))
    };
    let status = binary.clone().and_then(|bin| {
        let twin = present_twin(&bin)
            .and_then(|twin| opencode_for(twin).ok())
            .map(|opencode| opencode_integration_findings(&opencode));
        opencode_for(bin).map(|opencode| {
            let findings = opencode_integration_findings(&opencode);
            match twin {
                Some(twin) => findings.or_twin(&twin),
                None => findings,
            }
        })
    });
    OpencodeIntegrationTick { status }
}

/// This build's other binary ([`paths::twin_bin`]) when it is a file beside `binary`. A file
/// naming a twin that is not there would run nothing, so only a present twin is compared.
fn present_twin(binary: &Path) -> Option<PathBuf> {
    paths::twin_bin(binary).filter(|twin| twin.is_file())
}

/// An artifact's finding, taking this build's twin binary into account: a file that matches
/// what this build writes under its other name ([`paths::twin_bin`]) matches this build — `gentle`
/// and `agentlemancer` are one CLI, and an Integration names whichever one installed it.
fn match_or_twin(own: ArtifactMatch, twin: Option<ArtifactMatch>) -> ArtifactMatch {
    match twin {
        Some(ArtifactMatch::Matches) => ArtifactMatch::Matches,
        Some(ArtifactMatch::Absent | ArtifactMatch::Outdated | ArtifactMatch::Differs) | None => {
            own
        }
    }
}

/// The reporter binary one installed Integration artifact names, and whether that name is
/// this tool's.
///
/// Install recognises its own hook by the token pair, never by the binary path
/// (`agentlemancer_agents::hook::is_agentlemancer_command`), so a command an older, differently
/// located build wrote keeps being recognised and keeps running until the user deletes that
/// binary. This row is where the report says so: the binary named, whether it is there, and
/// whether its name is one of ours. Read-only; the remedy is always the same
/// `gentle integration install`.
struct HookBinaryRow {
    /// The artifact the binary was read out of — `settings.json`, a plugin, an extension.
    artifact: PathBuf,
    /// What was read.
    finding: HookBinaryFinding,
}

/// What reading the binary out of one artifact established.
#[derive(Debug, Clone, PartialEq, Eq)]
enum HookBinaryFinding {
    /// Nothing at the artifact's path (`ENOENT`): no Integration installed there.
    NoArtifact,
    /// The artifact is there and readable but carries no agentlemancer command.
    NoCommand,
    /// The artifact is there but the binary could not be read out of it — unreadable bytes, a
    /// shape this build does not parse, a command with no argv. The reason, minted inert where
    /// it was foreign text. Never folded into [`Self::NoArtifact`]: "install one" is the wrong
    /// remedy for a file that is in the way.
    Unknown { reason: String },
    /// The artifact names `binary`.
    Named {
        /// The first argv element, verbatim.
        binary: PathBuf,
        /// Whether a file is there — a plain `is_file`, nothing run.
        present: bool,
        /// Whose name the file name is.
        name: BinaryName,
    },
}

/// Whose name a binary's file name is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinaryName {
    /// `agentlemancer` or `gentle` — this build's names.
    Current,
    /// Neither — a wrapper, a rename, a stranger's file.
    Other,
}

impl BinaryName {
    /// Classifies `binary`'s file name — pure, so the row can be pinned without a file.
    fn of(binary: &Path) -> Self {
        if paths::is_current_bin_name(binary) {
            Self::Current
        } else {
            Self::Other
        }
    }
}

/// The row for an argv whose first element is `binary` — presence probed with `Path::is_file`,
/// nothing run (Boring Tech First).
fn named_binary_finding(binary: String) -> HookBinaryFinding {
    let binary = PathBuf::from(binary);
    HookBinaryFinding::Named {
        present: binary.is_file(),
        name: BinaryName::of(&binary),
        binary,
    }
}

/// Claude Code's hook binaries: `~/.claude/settings.json`, read once, reduced to one row per
/// distinct binary its agentlemancer hook commands name. `Err` when `$HOME` is unset.
fn gather_claude_hooks() -> Result<(PathBuf, Vec<HookBinaryRow>), String> {
    let settings = paths::claude_home()
        .map_err(|error| error.to_string())?
        .join(agentlemancer_agents::claude_code::SETTINGS_FILE_NAME);
    let rows = claude_hook_binary_rows(&settings);
    Ok((settings, rows))
}

/// The events whose agentlemancer entry in `~/.claude/settings.json` is off its installed matcher.
/// Unresolvable `$HOME`, an absent or unreadable file and non-JSON all read as none: the binary
/// rows of the same block already state those.
fn gather_claude_off_matcher() -> Vec<&'static str> {
    let Ok(home) = paths::claude_home() else {
        return Vec::new();
    };
    let settings = home.join(agentlemancer_agents::claude_code::SETTINGS_FILE_NAME);
    std::fs::read(&settings)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .map(|parsed| {
            agentlemancer_agents::claude_code::events_off_their_matcher(
                &parsed,
                HarnessKind::ClaudeCode,
            )
        })
        .unwrap_or_default()
}

/// The doctor's words for one event off its matcher: what it does to the user's session, and the
/// remedy.
fn describe_off_matcher(event: &str) -> String {
    match event {
        "PostToolUse" => {
            "PostToolUse is installed without its matcher, so Claude Code cannot move \
                          a running WebFetch or WebSearch to the background (\"send now\" cancels \
                          it instead); `gentle integration install claude` narrows it in place"
                .to_owned()
        }
        other => format!(
            "{other} is not under the matcher this version installs; `gentle integration install \
             claude` says how to correct it"
        ),
    }
}

/// The rows for one `settings.json`: every `command` entry under `hooks` that
/// [`agentlemancer_agents::hook::is_agentlemancer_command`] recognises as this tool's, reduced to
/// its first shell word ([`first_shell_word`]) and deduplicated — a healthy install names one
/// binary eight times, and one row says it once.
fn claude_hook_binary_rows(settings: &Path) -> Vec<HookBinaryRow> {
    use agentlemancer_agents::claude_code::{
        ENTRY_COMMAND_KEY, ENTRY_TYPE_COMMAND, ENTRY_TYPE_KEY, GROUP_HOOKS_KEY, HOOKS_KEY,
    };
    let row = |finding| HookBinaryRow {
        artifact: settings.to_path_buf(),
        finding,
    };
    let bytes = match std::fs::read(settings) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return vec![row(HookBinaryFinding::NoArtifact)];
        }
        Err(error) => {
            return vec![row(HookBinaryFinding::Unknown {
                reason: InertText::from_untrusted(&error.to_string())
                    .as_str()
                    .to_owned(),
            })];
        }
    };
    let parsed: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(parsed) => parsed,
        Err(error) => {
            return vec![row(HookBinaryFinding::Unknown {
                reason: format!(
                    "not JSON: {}",
                    InertText::from_untrusted(&error.to_string()).as_str()
                ),
            })];
        }
    };
    let commands = parsed
        .get(HOOKS_KEY)
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flat_map(|events| events.values())
        .filter_map(serde_json::Value::as_array)
        .flatten()
        .filter_map(|group| group.get(GROUP_HOOKS_KEY)?.as_array())
        .flatten()
        .filter(|entry| {
            entry
                .get(ENTRY_TYPE_KEY)
                .and_then(serde_json::Value::as_str)
                == Some(ENTRY_TYPE_COMMAND)
        })
        .filter_map(|entry| entry.get(ENTRY_COMMAND_KEY)?.as_str())
        .filter(|command| {
            agentlemancer_agents::hook::is_agentlemancer_command(command, HarnessKind::ClaudeCode)
        });
    let mut binaries: Vec<String> = Vec::new();
    let mut rows = Vec::new();
    for command in commands {
        match first_shell_word(command) {
            Some(binary) if binaries.contains(&binary) => {}
            Some(binary) => {
                binaries.push(binary.clone());
                rows.push(row(named_binary_finding(binary)));
            }
            None => rows.push(row(HookBinaryFinding::Unknown {
                reason: "a recognised hook command has no first word to read a binary from"
                    .to_owned(),
            })),
        }
    }
    if rows.is_empty() {
        rows.push(row(HookBinaryFinding::NoCommand));
    }
    rows
}

/// The first word of a POSIX shell command line, unquoted — the binary a `settings.json` hook
/// command runs.
///
/// Install writes every argument single-quoted with `'\''` for an embedded quote
/// (`agentlemancer_agents::hook::command_line`), and that is what this reads back; a
/// double-quoted or bare first word (a hand edit) is read up to its closing quote or the first
/// blank, without interpreting escapes. `None` when there is no word at all, or a quote never
/// closes — then the row reads unknown rather than naming half a path.
fn first_shell_word(command: &str) -> Option<String> {
    let command = command.trim_start();
    if let Some(mut rest) = command.strip_prefix('\'') {
        let mut word = String::new();
        loop {
            let end = rest.find('\'')?;
            word.push_str(&rest[..end]);
            rest = &rest[end + 1..];
            // `'\''` — a closing quote, an escaped quote, a reopening quote.
            match rest
                .strip_prefix("\\'")
                .and_then(|rest| rest.strip_prefix('\''))
            {
                Some(reopened) => {
                    word.push('\'');
                    rest = reopened;
                }
                None => return Some(word),
            }
        }
    }
    if let Some(rest) = command.strip_prefix('"') {
        let end = rest.find('"')?;
        return Some(rest[..end].to_owned());
    }
    command.split_whitespace().next().map(str::to_owned)
}

/// The row for a generated JavaScript artifact (opencode's plugin and TUI entry, omp's
/// extension) that spawns the reporter from a `const ARGV = [...];` line.
///
/// Reads exactly that one line — the first line starting `const ARGV = ` — as a JSON array of
/// strings, and nothing else from the file: the rest is the generator's JavaScript, and this
/// build parses no JavaScript. A file without that line, or whose array is not strings, or
/// whose array is empty, reads unknown.
fn argv_hook_binary_row(artifact: PathBuf) -> HookBinaryRow {
    const ARGV_PREFIX: &str = "const ARGV = ";
    let finding = match std::fs::read_to_string(&artifact) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => HookBinaryFinding::NoArtifact,
        Err(error) => HookBinaryFinding::Unknown {
            reason: InertText::from_untrusted(&error.to_string())
                .as_str()
                .to_owned(),
        },
        Ok(source) => match source
            .lines()
            .find_map(|line| line.strip_prefix(ARGV_PREFIX))
        {
            None => HookBinaryFinding::Unknown {
                reason: format!("no `{ARGV_PREFIX}[...]` line to read the binary from"),
            },
            Some(literal) => {
                let literal = literal.trim_end().trim_end_matches(';');
                match serde_json::from_str::<Vec<String>>(literal) {
                    Ok(argv) => match argv.into_iter().next() {
                        Some(binary) => named_binary_finding(binary),
                        None => HookBinaryFinding::Unknown {
                            reason: "the ARGV array is empty".to_owned(),
                        },
                    },
                    Err(error) => HookBinaryFinding::Unknown {
                        reason: format!(
                            "the ARGV line is not a JSON array of strings: {}",
                            InertText::from_untrusted(&error.to_string()).as_str()
                        ),
                    },
                }
            }
        },
    };
    HookBinaryRow { artifact, finding }
}

/// opencode's hook binaries: the server plugin in opencode's plugin
/// directory, and the TUI entry in agentlemancer's own package directory. Empty when opencode's
/// roots cannot be resolved; the block's own first row already says why.
fn gather_opencode_hook_binaries() -> Vec<HookBinaryRow> {
    let Ok(plugin_dir) = paths::opencode_plugin_dir() else {
        return Vec::new();
    };
    let Ok(tui_package_dir) = paths::opencode_tui_package_dir() else {
        return Vec::new();
    };
    let mut rows = vec![argv_hook_binary_row(
        plugin_dir.join(agentlemancer_agents::opencode::PLUGIN_FILE_NAME),
    )];
    rows.push(argv_hook_binary_row(
        tui_package_dir.join(agentlemancer_agents::opencode::TUI_ENTRY_FILE_NAME),
    ));
    rows
}

/// omp's hook binaries: the extension in omp's `extensions/` directory.
fn omp_hook_binary_rows(agent_dir: &Path) -> Vec<HookBinaryRow> {
    vec![argv_hook_binary_row(
        agent_dir
            .join(agentlemancer_agents::omp::EXTENSIONS_DIR_NAME)
            .join(agentlemancer_agents::omp::EXTENSION_FILE_NAME),
    )]
}

/// `== Integration (claude) ==`: the binary every installed `settings.json` hook names, beside
/// the `(opencode)`, `(wezterm)` and `(omp)` blocks (ADR-0046 door 1). Claude Code's
/// Integration had no block of its own before the rename, because its install is a merge into
/// the user's own file and there is no generated artifact to compare bytes against; the binary
/// row is the one fact about it this report can state.
fn render_claude_integration(out: &mut String, tick: &DoctorTick) {
    let _ = writeln!(out, "== Integration (claude) ==");
    match &tick.claude_hooks {
        Err(reason) => {
            let _ = writeln!(
                out,
                "  could not resolve Claude Code's home: {}",
                InertText::from_untrusted(reason).as_str()
            );
        }
        Ok((settings, rows)) => {
            let _ = writeln!(out, "  settings: {}", scrub_path_prose(settings));
            render_hook_binary_rows(out, "hook binary", rows, HarnessKind::ClaudeCode);
            for event in &tick.claude_off_matcher {
                let _ = writeln!(out, "  matcher: {}", describe_off_matcher(event));
            }
        }
    }
    let _ = writeln!(out);
}

/// One `  <label>: …` row per [`HookBinaryRow`], worded by [`describe_hook_binary`].
fn render_hook_binary_rows(
    out: &mut String,
    label: &str,
    rows: &[HookBinaryRow],
    harness: HarnessKind,
) {
    for row in rows {
        let _ = writeln!(out, "  {label}: {}", describe_hook_binary(row, harness));
    }
}

/// A hook-binary row's words: the binary, whether it is there, whose name it carries, and —
/// when it is missing — the one remedy, `gentle integration install <harness>`. A present binary
/// of another name is stated, not remedied: a wrapper the user put there on purpose is theirs.
fn describe_hook_binary(row: &HookBinaryRow, harness: HarnessKind) -> String {
    let token = agentlemancer_agents::hook::harness_token(harness);
    let artifact = scrub_path_prose(&row.artifact);
    match &row.finding {
        HookBinaryFinding::NoArtifact => {
            format!("none — nothing at {artifact}; `gentle integration install {token}` writes it")
        }
        HookBinaryFinding::NoCommand => format!(
            "none — {artifact} carries no agentlemancer hook command; `gentle integration install \
             {token}` adds one"
        ),
        HookBinaryFinding::Unknown { reason } => {
            format!("unknown — could not read the binary out of {artifact}: {reason}")
        }
        HookBinaryFinding::Named {
            binary,
            present,
            name,
        } => {
            let presence = if *present {
                "present"
            } else {
                "missing — nothing at that path"
            };
            let naming = match name {
                BinaryName::Current => "a current name",
                BinaryName::Other => "not one of this tool's binaries",
            };
            let remedy = if *present {
                String::new()
            } else {
                format!("; re-run `gentle integration install {token}`")
            };
            format!(
                "{} — {presence}, {naming}{remedy} (named in {artifact})",
                scrub_path_prose(binary)
            )
        }
    }
}

/// The pure half: every finding, computed from `opencode`'s own paths and generated-content
/// methods — never a second spelling of what `crate::install`/`Opencode::plan_integration_install`
/// already write, only a read of whether disk agrees with them right now.
fn opencode_integration_findings(opencode: &Opencode) -> OpencodeIntegrationFindings {
    let server_plugin_path = opencode.plugin_path();
    let server_plugin = (
        server_plugin_path.clone(),
        artifact_match(&server_plugin_path, opencode.plugin_source().as_deref()),
    );

    let tui_manifest_path = opencode.tui_manifest_path();
    let tui_manifest = (
        tui_manifest_path.clone(),
        artifact_match(&tui_manifest_path, Some(&opencode.tui_manifest_source())),
    );

    let tui_entry_path = opencode.tui_entry_path();
    let tui_entry = (
        tui_entry_path.clone(),
        artifact_match(&tui_entry_path, opencode.tui_entry_source().as_deref()),
    );

    let tui_config_entry = tui_config_entry_finding(opencode);

    OpencodeIntegrationFindings {
        server_plugin,
        tui_manifest,
        tui_entry,
        tui_config_entry,
    }
}

/// Whether `path` holds `expected` byte-for-byte — `None` for `expected` (a non-UTF-8 injected
/// root, the one case `plugin_source`/`tui_entry_source` refuse to render at all) reads as
/// [`ArtifactMatch::Differs`] whenever a file is there, since this build could not have written
/// it either way.
fn artifact_match(path: &Path, expected: Option<&str>) -> ArtifactMatch {
    match std::fs::read_to_string(path) {
        Err(_) => ArtifactMatch::Absent,
        Ok(actual) => match expected {
            Some(expected) if actual == expected => ArtifactMatch::Matches,
            Some(expected) if names_another_generation(&actual, expected) => {
                ArtifactMatch::Outdated
            }
            _ => ArtifactMatch::Differs,
        },
    }
}

/// Whether the bytes on disk are agentlemancer's own and name an agentlemancer marker **other** than the one
/// this build writes — the whole of what "an older agentlemancer installed this" can mean when read from
/// a file.
///
/// Both sides go through [`agentlemancer_agents::generated_marker`], the installer's own reading, so
/// doctor compares what install would write with what install recognizes rather than with a second
/// spelling of a marker (`ADR-0011`). A file with no marker of ours is not stale, it is a
/// stranger's, and [`ArtifactMatch::Differs`] is the claim that leaves install's refusal intact.
fn names_another_generation(actual: &str, expected: &str) -> bool {
    match (
        agentlemancer_agents::generated_marker(actual),
        agentlemancer_agents::generated_marker(expected),
    ) {
        (Some(actual), Some(expected)) => actual != expected,
        _ => false,
    }
}

/// Whether `path` holds this build's module for the token it carries, judged on **bytes** rather than a UTF-8 string.
///
/// The bridge module's finding (D9) cannot use [`artifact_match`], whose
/// `std::fs::read_to_string` reports an existing non-UTF-8 file as [`ArtifactMatch::Absent`] —
/// this section's contract is the stronger one: a file at the install path that is not exactly
/// [`agentlemancer_system::bridge::render_module`] of its own token is [`BridgeModuleFinding::Differs`] — unless its
/// version line, read by `agentlemancer_system::bridge::module_version` (the reading Jump's token read uses too), names
/// an older version than this build's: that is [`BridgeModuleFinding::Outdated`] (`ADR-0036`).
///
/// **Only `ENOENT` is an absence.** Every other read failure is
/// [`BridgeModuleFinding::Unreadable`] carrying the operating system's own reason: a directory
/// (or a permission wall) at the install path is a file that is *there*, and calling it absent
/// would hand the user a remedy — install the module — that cannot work.
fn bridge_module_finding(path: &Path) -> BridgeModuleFinding {
    match std::fs::read(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => BridgeModuleFinding::Absent,
        Err(error) => BridgeModuleFinding::Unreadable {
            reason: error.to_string(),
        },
        Ok(actual) if agentlemancer_system::bridge::is_current_module(&actual) => {
            BridgeModuleFinding::Matches
        }
        Ok(actual) => match agentlemancer_system::bridge::module_version(&actual) {
            Some(version) if version < agentlemancer_system::bridge::MODULE_VERSION => {
                BridgeModuleFinding::Outdated { version }
            }
            Some(_) | None => BridgeModuleFinding::Differs,
        },
    }
}

/// [`TuiConfigEntryFinding`] for `opencode`'s own package: the first of
/// `Opencode::tui_config_candidates` that exists at all wins, exactly as install's own target
/// selection picks it — an unreadable or unparseable *first* candidate is reported as such
/// rather than silently falling through to the second, because that is exactly what install
/// itself would refuse to write past too.
fn tui_config_entry_finding(opencode: &Opencode) -> TuiConfigEntryFinding {
    let Some(package) = opencode.tui_package_dir().to_str() else {
        return TuiConfigEntryFinding::PackageNotUtf8;
    };
    for candidate in opencode.tui_config_candidates() {
        // A missing file falls through to the next candidate; every other read failure
        // (permissions, a directory in the way) is folded into the same "not there" honest
        // absence, one level less precise than `crate::install::read_existing` — this section is
        // read-only and best-effort like every other doctor finding.
        let Ok(text) = std::fs::read_to_string(&candidate) else {
            continue;
        };
        let parsed: serde_json::Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(error) => {
                return TuiConfigEntryFinding::Unreadable {
                    path: candidate,
                    reason: error.to_string(),
                };
            }
        };
        return match parsed.get(agentlemancer_agents::opencode::TUI_CONFIG_PLUGIN_KEY) {
            None => TuiConfigEntryFinding::Missing { path: candidate },
            Some(serde_json::Value::Array(items)) => {
                if items.iter().any(|entry| entry.as_str() == Some(package)) {
                    TuiConfigEntryFinding::Present { path: candidate }
                } else {
                    TuiConfigEntryFinding::Missing { path: candidate }
                }
            }
            Some(_) => TuiConfigEntryFinding::WrongShape { path: candidate },
        };
    }
    TuiConfigEntryFinding::NoConfigFile
}

/// Renders [`OpencodeIntegrationTick`] — both halves of `ADR-0011`'s Integration, stated in the
/// same honest style every other degraded finding in this report uses: present-and-matching,
/// present-but-different, or absent, never a guess at which.
fn render_opencode_integration(out: &mut String, tick: &DoctorTick) {
    let _ = writeln!(out, "== Integration (opencode) ==");
    let findings = match &tick.opencode_integration.status {
        Ok(findings) => findings,
        Err(reason) => {
            let _ = writeln!(
                out,
                "  could not resolve opencode's own roots: {}",
                InertText::from_untrusted(reason).as_str()
            );
            let _ = writeln!(out);
            return;
        }
    };
    let _ = writeln!(
        out,
        "  server plugin (v4):      {}",
        describe_artifact_match(&findings.server_plugin)
    );
    let _ = writeln!(
        out,
        "  tui package: {} (this build writes tui-v4)",
        tui_package_verdict(
            findings.tui_manifest.1,
            findings.tui_entry.1,
            &findings.tui_config_entry
        )
    );
    let _ = writeln!(
        out,
        "    manifest (package.json): {}",
        describe_artifact_match(&findings.tui_manifest)
    );
    let _ = writeln!(
        out,
        "    entry (tui.js):          {}",
        describe_artifact_match(&findings.tui_entry)
    );
    let _ = writeln!(
        out,
        "  note: a server plugin or TUI package from before `v4`/`tui-v4` reads `outdated` naming \
         `gentle integration install opencode`; that one command rewrites both halves. Install \
         replaces every file that carries an agentlemancer marker (any generation, hand-edited or \
         not) and refuses only a file that carries none."
    );
    let _ = writeln!(
        out,
        "  tui.json entry:           {}",
        describe_tui_config_entry(&findings.tui_config_entry)
    );
    render_hook_binary_rows(
        out,
        "hook binary",
        &tick.opencode_hook_binaries,
        HarnessKind::Opencode,
    );
    let _ = writeln!(out);
}

/// The bridge module row's finding, worded.
///
/// Mirrors [`describe_artifact_match`]'s phrasing — the same absence/present claims and the same
/// "stale, hand-edited, or a stranger's file" clause — but the differing case spells the word
/// `differs`, which the acceptance surface (A19) pins by that word; opencode's older row keeps
/// [`describe_artifact_match`]'s exact string, which its own pre-existing test pins.
fn describe_wezterm_module((path, status): &(PathBuf, BridgeModuleFinding)) -> String {
    match status {
        BridgeModuleFinding::Absent => format!("absent (looked at {})", scrub_path_prose(path)),
        BridgeModuleFinding::Matches => format!(
            "present, bridge v{}, matches this build ({})",
            agentlemancer_system::bridge::MODULE_VERSION,
            scrub_path_prose(path)
        ),
        BridgeModuleFinding::Outdated { version } => format!(
            "present, bridge v{version} — outdated: this build writes v{}, which raises another window \
             only on a request carrying this install's token and only for a pane its own WezTerm window \
             hosts (an older handler acted on a request any program's printed bytes could carry); \
             `gentle integration install wezterm` rewrites it in place ({})",
            agentlemancer_system::bridge::MODULE_VERSION,
            scrub_path_prose(path)
        ),
        BridgeModuleFinding::Differs => format!(
            "present, but differs from this build — stale, hand-edited, or a stranger's file ({})",
            scrub_path_prose(path)
        ),
        BridgeModuleFinding::Unreadable { reason } => format!(
            "present, but could not be read ({}): {reason}",
            scrub_path_prose(path)
        ),
    }
}

/// The `raise:` row's words after `raise: niri — `: what niri's window list showed, and one fixed
/// sentence of what the marker enables — never that a raise works (step0-r3 F-3), never a title.
/// A failure is the probe's own words, whose foreign bytes were minted inert where they were read.
fn describe_niri_raise(raise: &Result<WindowMarks, NiriWindowsError>) -> String {
    match raise {
        Ok(WindowMarks {
            wezterm_windows,
            marked: 0,
        }) => format!(
            "none of {wezterm_windows} WezTerm windows carries agentlemancer's title marker; add {{ \
             niri_titles = true }} to apply_to_config, or end your own format-window-title \
             handler with agentlemancer_bridge.window_title(...)"
        ),
        Ok(WindowMarks {
            wezterm_windows,
            marked,
        }) => format!(
            "{marked} of {wezterm_windows} WezTerm windows carry agentlemancer's title marker; a Jump \
             uses it when a bridge v{} or later handler runs with NIRI_SOCKET in WezTerm's environment",
            agentlemancer_system::bridge::FOCUS_REQUEST_SINCE
        ),
        Err(error) => format!("could not list windows: {error}"),
    }
}

/// One `(path, ArtifactMatch)` finding, worded.
fn describe_artifact_match((path, status): &(PathBuf, ArtifactMatch)) -> String {
    match status {
        ArtifactMatch::Absent => format!("absent (looked at {})", scrub_path_prose(path)),
        ArtifactMatch::Matches => {
            format!("present, matches this build ({})", scrub_path_prose(path))
        }
        ArtifactMatch::Outdated => format!(
            "present, written by another agentlemancer generation — `gentle integration install` rewrites \
             it in place ({})",
            scrub_path_prose(path)
        ),
        ArtifactMatch::Differs => format!(
            "present, but does not match this build — stale, hand-edited, or a stranger's file \
             ({})",
            scrub_path_prose(path)
        ),
    }
}

/// The TUI plugin **package** as one artifact — the pair of files one install writes together plus
/// the user-config entry that makes opencode load it — and the one verdict that deserves (arc 14,
/// criterion 25).
///
/// `current` is byte equality with this build, both files, **and** a `tui.json`/`tui.jsonc` that
/// names the package: two perfect files nothing registers are a package opencode never loads, so
/// they read `unregistered` instead, saying whether install can add the entry or must refuse.
/// `outdated` needs both files to be agentlemancer's own *and* to name another generation, because that
/// is precisely the state in which `gentle integration install opencode` is the remedy and rewrites
/// them in place. Everything else on disk — one file missing, a hand edit, a stranger's package, or
/// two files naming different generations — is `differs`: the pair describes no generation this
/// build can name.
fn tui_package_verdict(
    manifest: ArtifactMatch,
    entry: ArtifactMatch,
    registration: &TuiConfigEntryFinding,
) -> String {
    match (manifest, entry) {
        (ArtifactMatch::Absent, _) | (_, ArtifactMatch::Absent) => {
            "absent — `gentle integration install opencode` writes both files".to_owned()
        }
        (ArtifactMatch::Matches, ArtifactMatch::Matches) => match registration {
            TuiConfigEntryFinding::Present { .. } => {
                "current — both files are byte-for-byte what this build writes, and the tui \
                 config names the package"
                    .to_owned()
            }
            TuiConfigEntryFinding::NoConfigFile | TuiConfigEntryFinding::Missing { .. } => {
                "unregistered — both files are byte-for-byte what this build writes, but no tui \
                 config names the package, so opencode never loads it; `gentle integration install \
                 opencode` adds the entry"
                    .to_owned()
            }
            TuiConfigEntryFinding::Unreadable { .. } | TuiConfigEntryFinding::WrongShape { .. } => {
                "unregistered — both files are byte-for-byte what this build writes, but the tui \
                 config cannot be read as a plugin list (the `tui.json entry` row says why), and \
                 install refuses to write into it until it is fixed by hand"
                    .to_owned()
            }
            TuiConfigEntryFinding::PackageNotUtf8 => {
                "unregistered — both files are byte-for-byte what this build writes, but the \
                 package path is not valid UTF-8, so no tui config can name it"
                    .to_owned()
            }
        },
        (ArtifactMatch::Outdated, ArtifactMatch::Outdated) => {
            "outdated — an older agentlemancer wrote both files; `gentle integration install opencode` \
             rewrites them in place"
                .to_owned()
        }
        _ => "differs — the pair is neither this build's bytes nor one whole older generation (a \
              hand edit, a half-written package, or a stranger's); install rewrites a file that \
              carries an agentlemancer marker and refuses one that carries none"
            .to_owned(),
    }
}

/// One [`TuiConfigEntryFinding`], worded — exhaustive, no `_` arm, so a new finding cannot be
/// dropped silently from this report.
fn describe_tui_config_entry(finding: &TuiConfigEntryFinding) -> String {
    match finding {
        TuiConfigEntryFinding::NoConfigFile => {
            "MISSING — neither tui.json nor tui.jsonc exists".to_owned()
        }
        TuiConfigEntryFinding::Unreadable { path, reason } => {
            format!(
                "unreadable at {}: expected JSON, found: {}",
                scrub_path_prose(path),
                InertText::from_untrusted(reason).as_str()
            )
        }
        TuiConfigEntryFinding::WrongShape { path } => format!(
            "unreadable: `plugin` in {} is present but is not a JSON array",
            scrub_path_prose(path)
        ),
        TuiConfigEntryFinding::Missing { path } => {
            format!(
                "MISSING — {} does not name this package",
                scrub_path_prose(path)
            )
        }
        TuiConfigEntryFinding::Present { path } => {
            format!(
                "present, points at this exact package ({})",
                scrub_path_prose(path)
            )
        }
        TuiConfigEntryFinding::PackageNotUtf8 => {
            "MISSING — the package path is not valid UTF-8, so it could never have been \
             written into tui.json"
                .to_owned()
        }
    }
}

/// Section 4: every Harness's Catalog reach, and either one line per matching session
/// (`detailed`) or a single summary count — the summary is what keeps a machine with a large
/// Catalog from printing hundreds of `session …` lines nobody asked to see (`--full` restores
/// them; `--explain` always counts as `detailed`, since it already narrowed to the sessions of
/// interest).
fn render_programs(out: &mut String, tick: &DoctorTick, prefix: Option<&str>, detailed: bool) {
    let _ = writeln!(out, "== Programs ==");
    for observation in &tick.snapshot.programs {
        let _ = writeln!(out, "-- {} --", observation.harness.display_name());
        match &observation.reach {
            HarnessReach::Read => {
                let _ = writeln!(out, "  store: read");
            }
            HarnessReach::Absent { path } => {
                let _ = writeln!(
                    out,
                    "  store: absent (looked at {})",
                    scrub_path_prose(path)
                );
            }
            HarnessReach::Unreadable {
                path,
                expected,
                found,
            } => {
                let _ = writeln!(
                    out,
                    "  store: unreadable at {}: expected {expected}, found: {}",
                    scrub_path_prose(path),
                    InertText::from_untrusted(found).as_str()
                );
            }
        }
        let sessions: Vec<_> = observation
            .sessions
            .iter()
            .filter(|listing| session_matches(&listing.id.session, prefix))
            .collect();
        if detailed {
            if sessions.is_empty() {
                let _ = writeln!(out, "  sessions: none");
            }
            for listing in sessions {
                let _ = writeln!(
                    out,
                    "  session {} title={:?} cwd={} last_active={}",
                    InertText::from_untrusted(listing.id.session.as_str()).as_str(),
                    listing.title,
                    scrub_path_prose(&listing.folder),
                    listing.last_active.map_or("(none)".to_owned(), human_utc),
                );
            }
        } else {
            let _ = writeln!(
                out,
                "  sessions: {} in the Catalog (--full lists them)",
                sessions.len()
            );
        }
        for skipped in &observation.skipped {
            let _ = writeln!(
                out,
                "  skipped {}: expected {}, found: {}",
                scrub_path_prose(&skipped.path),
                skipped.expected,
                InertText::from_untrusted(&skipped.found).as_str()
            );
        }
    }
    let _ = writeln!(out);
}

/// Section 5: per session event file, path, line count, and the delivered events — the last
/// five by default, every one under `--explain` — when `detailed`; otherwise one summary line
/// naming how many files there are and how many carry at least one record this tick's own
/// `state=` freshness rule ([`format_event_line`], `STATE_SIGNAL_VALIDITY_MILLIS`) marks FRESH.
///
/// The Cards-without-an-event-file list below is unaffected by `detailed`: it is bounded by
/// how many Cards `reconcile` produced, never by how many files are on disk, so it cannot grow
/// into the thousands of lines the per-file dump can.
fn render_events(out: &mut String, tick: &DoctorTick, prefix: Option<&str>, detailed: bool) {
    let _ = writeln!(out, "== Events ==");
    if let Some(error) = &tick.log_read_error {
        let _ = writeln!(
            out,
            "event log unreadable: {}",
            InertText::from_untrusted(error).as_str()
        );
    }

    let expand = prefix.is_some();
    let groups: Vec<&SessionEvents> = tick
        .event_files
        .iter()
        .filter(|group| session_matches(&group.session, prefix))
        .collect();

    if detailed {
        for group in &groups {
            let _ = writeln!(
                out,
                "-- {} / {} --",
                InertText::from_untrusted(&group.label).as_str(),
                InertText::from_untrusted(group.session.as_str()).as_str()
            );
            let _ = writeln!(out, "  file: {}", scrub_path_prose(&group.path));
            let spans = group.spans_generations();
            if spans {
                let _ = writeln!(
                    out,
                    "  lines: {} (generation {})",
                    group.line_count, group.newest_generation
                );
            } else {
                let _ = writeln!(out, "  lines: {}", group.line_count);
            }

            let shown: Vec<&ListedEvent> = if expand {
                group.events.iter().collect()
            } else {
                let start = group.events.len().saturating_sub(5);
                group.events[start..].iter().collect()
            };
            for listed in shown {
                let event = &listed.event;
                let line = if spans {
                    format!("{} (generation {})", listed.line, listed.generation)
                } else {
                    listed.line.to_string()
                };
                let event_line = format_event_line(tick.now, &line, event);
                if expand {
                    // The reporter's pid, when it stamped one (ADR-0039): what orders an omp
                    // spawn run, so a reorder is visible when diagnosing one. The lines stay in
                    // physical order.
                    match event.pid {
                        Some(pid) => {
                            let _ = writeln!(out, "  {event_line} pid {pid}");
                        }
                        None => {
                            let _ = writeln!(out, "  {event_line}");
                        }
                    }
                    let _ = writeln!(out, "      {}", freshness_prose(tick.now, event));
                } else {
                    let _ = writeln!(out, "  {event_line}");
                }
            }
        }
    } else {
        let fresh_files = groups
            .iter()
            .filter(|group| {
                group
                    .events
                    .iter()
                    .any(|listed| is_fresh(tick.now, listed.event.at, STATE_SIGNAL_VALIDITY_MILLIS))
            })
            .count();
        let _ = writeln!(
            out,
            "  files: {} ({fresh_files} with a record marked FRESH; --full lists every file)",
            groups.len()
        );
    }

    for card in known_cards_without_events(tick, prefix) {
        let _ = writeln!(
            out,
            "-- {} / {} --",
            card.harness.display_name(),
            InertText::from_untrusted(card.session.as_str()).as_str()
        );
        let _ = writeln!(out, "  no event file for this session");
    }
    if detailed && groups.is_empty() && known_cards_without_events(tick, prefix).is_empty() {
        let _ = writeln!(out, "  (nothing to show)");
    }
    let _ = writeln!(out);
}

/// Every `CardId` `reconcile` produced this tick that has no event file at all — the honest
/// absence line, never a guess about a session's history.
fn known_cards_without_events(tick: &DoctorTick, prefix: Option<&str>) -> Vec<CardId> {
    let has_events: BTreeSet<&CardId> = tick
        .event_files
        .iter()
        .filter_map(|group| group.card.as_ref())
        .collect();
    tick.reconciled
        .derived
        .cards
        .iter()
        .filter(|card| !has_events.contains(&card.id) && session_matches(&card.id.session, prefix))
        .map(|card| card.id.clone())
        .collect()
}

/// One event line: its wire kind, note, timestamp, and age against every validity window this
/// build knows — the compact, always-shown form. `line` is the rendered position: the line
/// number, with its generation when the listing spans generations.
fn format_event_line(now: Timestamp, line: &str, event: &HookEventV1) -> String {
    let age = now.saturating_millis_since(event.at);
    // Absence is rendered bare (`note=none`) rather than as the quoted string `"none"` — quoted
    // would be indistinguishable from a literal note that happened to read `none`.
    let note = match event.note.as_deref() {
        Some(note) => format!("{note:?}"),
        None => "none".to_owned(),
    };
    format!(
        "line {line}: {} note={note} at={} ({}) state={} attn={} pane-link={}",
        InertText::from_untrusted(&event.kind).as_str(),
        human_utc(event.at),
        human_age(age),
        fresh_label(is_fresh(now, event.at, STATE_SIGNAL_VALIDITY_MILLIS)),
        fresh_label(is_fresh(now, event.at, ATTENTION_VALIDITY_MILLIS)),
        fresh_label(is_fresh(now, event.at, PANE_LINK_VALIDITY_MILLIS)),
    )
}

/// One event's spelled-out freshness verdict — the `--explain` prose form, tied to what the
/// event's kind actually *means* (its `TransitionKind`) rather than to every window at once.
fn freshness_prose(now: Timestamp, event: &HookEventV1) -> String {
    let kind = HookEventKind::from_wire(&event.kind);
    let wire = InertText::from_untrusted(&event.kind);
    let wire = wire.as_str();
    let when = human_utc(event.at);
    let age = human_age(now.saturating_millis_since(event.at));
    match kind.transition_with_detail(EventDetail {
        note: event.note.as_deref(),
        tool: event.tool.as_deref(),
        aborted: event.aborted == Some(true),
        level: event.level.as_deref(),
    }) {
        None => {
            format!("{wire} at {when}, {age} — carries no recognized state meaning (liveness-only)")
        }
        Some(TransitionKind::TurnWorking) => format!(
            "{wire} at {when}, {age} — {} (state signal validity {} min): work resumed, a \
             Busy claim like a prompt submission, and never a turn-end edge",
            fresh_label(is_fresh(now, event.at, STATE_SIGNAL_VALIDITY_MILLIS)),
            STATE_SIGNAL_VALIDITY_MILLIS / 60_000
        ),
        Some(TransitionKind::TurnErrored) => format!(
            "{wire} at {when}, {age} — {} (state signal validity {} min): the turn errored or \
             was aborted — nothing finished, so this is never a Done",
            fresh_label(is_fresh(now, event.at, STATE_SIGNAL_VALIDITY_MILLIS)),
            STATE_SIGNAL_VALIDITY_MILLIS / 60_000
        ),
        Some(TransitionKind::LevelHydrated(level)) => {
            // The window is the *claim*, not the event's spelling: a hydrated Waiting says the
            // Session waits on the human, which is exactly what `AttentionRequested` says, so it
            // ages out on the attention window; Busy and Idle are state signals and keep theirs.
            let (label, window) = match level {
                HydratedLevel::Waiting => ("attention validity", ATTENTION_VALIDITY_MILLIS),
                HydratedLevel::Busy | HydratedLevel::Idle => {
                    ("state signal validity", STATE_SIGNAL_VALIDITY_MILLIS)
                }
            };
            format!(
                "{wire} at {when}, {age} — {} ({label} {} min): the level the plugin read on \
                 attach hydrates the Session to {level:?}; an observation of a state, not an \
                 edge that reached it, and never a Done",
                fresh_label(is_fresh(now, event.at, window)),
                window / 60_000
            )
        }
        Some(TransitionKind::Ended) => format!(
            "{wire} at {when}, {age} — Ended carries no freshness window: Dead follows from \
             this tick's absent liveness evidence, never from an event's age"
        ),
        Some(TransitionKind::AttentionRequested) => freshness_verdict(
            wire,
            &when,
            &age,
            now,
            event.at,
            "attention validity",
            ATTENTION_VALIDITY_MILLIS,
        ),
        Some(
            TransitionKind::Started
            | TransitionKind::PromptSubmitted
            | TransitionKind::ToolUsed
            | TransitionKind::Finished,
        ) => freshness_verdict(
            wire,
            &when,
            &age,
            now,
            event.at,
            "state signal validity",
            STATE_SIGNAL_VALIDITY_MILLIS,
        ),
    }
}

/// One `label`-named freshness window's verdict, worded like the example in the doctor spec:
/// "`Notification` at 12:34:56, 42 min ago — STALE (attention validity 30 min)".
fn freshness_verdict(
    wire: &str,
    when: &str,
    age: &str,
    now: Timestamp,
    at: Timestamp,
    label: &str,
    window_millis: i64,
) -> String {
    let fresh = is_fresh(now, at, window_millis);
    format!(
        "{wire} at {when}, {age} — {} ({label} {} min)",
        fresh_label(fresh),
        window_millis / 60_000
    )
}

/// `FRESH` or `STALE`, the one place that wording is spelled.
const fn fresh_label(fresh: bool) -> &'static str {
    if fresh { "FRESH" } else { "STALE" }
}

/// Section 6: tracked/buried sessions, aliases, Crypt order and collapse — as loaded, before
/// `reconcile` mutates a copy of it.
fn render_store(out: &mut String, tick: &DoctorTick, prefix: Option<&str>) {
    let _ = writeln!(out, "== Store ==");
    if let Some(error) = &tick.tracking_load_error {
        let _ = writeln!(
            out,
            "state.json could not be loaded: {error}; showing TrackingState::default()"
        );
    }

    let tracked: Vec<CardId> = tick
        .tracking
        .tracked()
        .into_iter()
        .filter(|id| session_matches(&id.session, prefix))
        .collect();
    // "raised", not "tracked": CONTEXT.md's Track/Raised line puts the action's name on the verb
    // and the state's name on the state, and this line reports a state. The `state.json` key it
    // is read from is still `tracked` — that one is a one-way door and is never renamed.
    let _ = writeln!(out, "raised ({}):", tracked.len());
    for id in tracked {
        let _ = writeln!(
            out,
            "  {} / {}",
            id.harness.display_name(),
            InertText::from_untrusted(id.session.as_str()).as_str()
        );
    }

    let buried: Vec<CardId> = tick
        .tracking
        .buried()
        .into_iter()
        .filter(|id| session_matches(&id.session, prefix))
        .collect();
    let _ = writeln!(out, "buried ({}):", buried.len());
    for id in buried {
        let _ = writeln!(
            out,
            "  {} / {}",
            id.harness.display_name(),
            InertText::from_untrusted(id.session.as_str()).as_str()
        );
    }

    let aliases: Vec<(&CardId, &String)> = tick
        .tracking
        .aliases()
        .iter()
        .filter(|(id, _)| session_matches(&id.session, prefix))
        .collect();
    let _ = writeln!(out, "aliases ({}):", aliases.len());
    for (id, alias) in aliases {
        let _ = writeln!(
            out,
            "  {} / {} -> {alias:?}",
            id.harness.display_name(),
            InertText::from_untrusted(id.session.as_str()).as_str()
        );
    }

    let _ = writeln!(out, "group order ({}):", tick.tracking.group_order().len());
    for group in tick.tracking.group_order() {
        let _ = writeln!(
            out,
            "  {} (collapsed={})",
            scrub_path_prose(group.as_path()),
            tick.tracking.collapsed().contains(group)
        );
    }
    let _ = writeln!(out);
}

/// Section 7: every Card `reconcile` produced this tick.
fn render_derived(out: &mut String, tick: &DoctorTick, prefix: Option<&str>) {
    let _ = writeln!(
        out,
        "== Derived (tick {}) ==",
        tick.reconciled.derived.tick.as_u64()
    );

    let group_of: BTreeMap<&CardId, &str> = tick
        .reconciled
        .derived
        .crypts
        .iter()
        .flat_map(|crypt| crypt.cards.iter().map(move |id| (id, crypt.title.as_str())))
        .collect();

    let cards: Vec<&Card> = tick
        .reconciled
        .derived
        .cards
        .iter()
        .filter(|card| session_matches(&card.id.session, prefix))
        .collect();
    if cards.is_empty() {
        let _ = writeln!(
            out,
            "  {}",
            match tick.config.words() {
                Words::Necromancer => "(no Cards)",
                Words::Plain => "(no rows)",
            }
        );
    }
    for card in cards {
        let native = native_listing_for(tick, &card.id);
        let alias = tick.tracking.aliases().get(&card.id);
        let title_source = title_source_label(&card.title, alias, native);
        let pane = card.pane.as_ref().map_or_else(
            || "none (no pane verified this tick)".to_owned(),
            |pane| {
                let stale_note = if pane_link_was_stale(tick, &card.id, pane.pane()) {
                    "; note: this card's own newest hook-claimed link to it is pane-link=STALE \
                     — verified some other way this tick, not on that link's own freshness"
                } else {
                    ""
                };
                format!(
                    "pane {} (verified tick {}{stale_note})",
                    pane.pane().as_u64(),
                    pane.tick().as_u64(),
                )
            },
        );
        let _ = writeln!(
            out,
            "  {} / {}: state={:?} reason={:?} title={:?} (title source: {title_source}) \
             folder={} group={} pane={pane}",
            card.id.harness.display_name(),
            InertText::from_untrusted(card.id.session.as_str()).as_str(),
            card.state,
            card.reason,
            card.title,
            scrub_path_prose(&card.folder),
            group_of.get(&card.id).map_or_else(
                || "(none)".to_owned(),
                |group| InertText::from_untrusted(group).as_str().to_owned()
            ),
        );
        if let Some(badge) = &card.worktree {
            let _ = writeln!(out, "    worktree badge: {}", badge.label());
        }
        if card.detached {
            let _ = writeln!(out, "    detached: alive with no terminal of its own");
        }
        if card.shadowrealm {
            // Like `detached` and `contested`: a `Card` field of its own that `state`/`reason`
            // never carry, so without this line the one report a user brings to a Shadowrealm
            // question cannot answer it (Rule W, and the 2026-08-10 incident whose evidence had
            // to be assembled from `wezterm cli list` by hand). A badge beside the state, never
            // instead of it — which is exactly how it prints.
            let _ = writeln!(
                out,
                "    shadowrealm: {}",
                match tick.config.words() {
                    Words::Necromancer => "its pane is parked in the Shadowrealm workspace",
                    Words::Plain => "its pane is parked, out of sight",
                }
            );
        }
        if let Some(contested) = &card.contested {
            // `card.state`/`card.reason`'s `{:?}` above never carries this — `contested` is its
            // own field, not folded into either — so this is the one line that names it at all
            // (CONTEXT.md "Contested", `reconcile`'s Rule C). Raw pane ids, like every other line
            // in this report: the surface a reader checks against `wezterm cli list`.
            let panes: Vec<String> = contested
                .panes()
                .iter()
                .map(|pane| pane.as_u64().to_string())
                .collect();
            let _ = writeln!(out, "    contested: panes {}", panes.join(", "));
        }
        if let Some(reading) = tick.reconciled.refusals.get(&card.id) {
            render_refusal(out, tick.now, reading);
        }
    }
    let _ = writeln!(out);
}

/// Rule Tr's rows for one Claude Code Card (`ADR-0040`): each of the two facts as a fixed label
/// with its time, then whether the rule applied or which gate declined. Nothing a transcript or a
/// status file *says* is printed (`ADR-0026`) — the labels are this build's own words, and the
/// only values are stamps and pids. Silent for a Card neither record speaks of and Rule Tr did not
/// touch, which is every Card without a refused dialog.
fn render_refusal(out: &mut String, now: Timestamp, reading: &RefusalReading) {
    if reading.refused_at.is_none()
        && reading.idle_since.is_empty()
        && reading.verdict != RuleTrVerdict::Applied
    {
        return;
    }
    if let Some(at) = reading.refused_at {
        let _ = writeln!(
            out,
            "    transcript: the turn ended with the user's refusal at {} ({})",
            human_utc(at),
            human_age(now.saturating_millis_since(at)),
        );
    }
    for (pid, at) in &reading.idle_since {
        let _ = writeln!(
            out,
            "    status file {}: idle since {} ({})",
            pid.as_u32(),
            human_utc(*at),
            human_age(now.saturating_millis_since(*at)),
        );
    }
    let verdict = match reading.verdict {
        RuleTrVerdict::Applied => {
            "applied: both records end the request after the newest hook, so it reads Idle (never \
             Done)"
        }
        RuleTrVerdict::NotAlive => "not applied (G1): no live Claude Code process",
        RuleTrVerdict::NoUnansweredRequest => {
            "not applied (G2): its newest hook is not an attention request it still reads Waiting \
             by, or the lapsed Unknown of one"
        }
        RuleTrVerdict::DialogOnScreen => {
            "not applied (G2): its own pane's fresh screen still shows a dialog"
        }
        RuleTrVerdict::NoRefusalAfterNewestEvent => {
            "not applied (G3): no fresh refusal ending stamped after the newest hook"
        }
        RuleTrVerdict::NotEveryLiveProcessIdle => {
            "not applied (G4): not every live process's status file says idle after the newest hook"
        }
        RuleTrVerdict::ProcessNotClaudeCode => {
            "not applied (G4): a pid it counts as alive is not positively a Claude Code process"
        }
    };
    let _ = writeln!(out, "    rule Tr: {verdict}");
}

/// Why one Card's pane was not read, in the plan's own vocabulary.
///
/// Exhaustive, no `_` arm: a new reason for not probing must be given words here before it
/// compiles, because "why was this pane not read?" is one of the questions `== Engine ==` answers.
fn not_probed_reason(why: &NotProbed) -> String {
    match why {
        NotProbed::StateIsKnown { state } => format!(
            "not probed: it reads {} already, and a screen is only ever read for an Unknown or a \
             Busy Card (Rule Tl may lift an Unknown or end a stale Busy, and move nothing else)",
            state_label(*state)
        ),
        NotProbed::PaneNotVerified => {
            "not probed: no pane was verified for it this tick".to_owned()
        }
        NotProbed::NoSignature { harness } => format!(
            "not probed: the engine carries no {} rules, so its screen is never read",
            harness.display_name()
        ),
        NotProbed::CapReached => "not probed: this tick's cap was already spent; the next tick \
                                  starts after the last pane read"
            .to_owned(),
        NotProbed::BudgetSpent { millis } => format!(
            "not probed: this tick had already spent {millis} ms reading screens, and the budget \
             is {} ms; the next tick starts after the last pane read",
            gather::SCREEN_BUDGET_MILLIS
        ),
    }
}

/// Not one of the numbered sections `docs/acceptance/doctor.feature` enumerates: the rule engine's
/// own account of this tick (`ADR-0030`, arc 14 criteria 14, 25 and 26) — which manifest ran, the
/// screen-probe census it ran over, and per Card what it picked and what the Card actually reads.
///
/// **One section** (Q16 seq 1: the engine is the one convention). It replaces the retired
/// `== Screen ==`, so it answers that section's *cost* question as well as its own: every probe
/// row is a `wezterm cli get-text`, i.e. one process spawn the user pays for, so the cap, budget
/// and validity are stated, and every Card whose pane was **not** read says why — a cap or budget
/// decline included (Q18 seq 2). It is also the only place a probe *failure* is ever shown: the
/// sidebar says nothing about a pane that closed between Rule V's verification and the read,
/// because an unreadable screen costs exactly what an unrecognized one costs, which is nothing.
///
/// For every pane that **was** read it names the manifest rule that won the engine's pick (Q3 seq
/// 2) and the channel it read, as **candidate evidence** — and then the Card's actual reconciled
/// state from `== Derived ==`, and whether Rule Tl applied that candidate. The two differ whenever
/// one of Rule Tl's gates declines (a surviving report, a hook report not yet stale, a silence that
/// is a disagreement), so the row never presents a pick as a state transition that did not happen.
///
/// **Nothing read off a pane is rendered** (`ADR-0013`, `ADR-0026`): only manifest ids, the channel
/// a rule read, a reading's size, and agentlemancer's own prose. A rule id names an entry in the file
/// this binary shipped, which is why it can be printed where a screen excerpt never can. Every
/// foreign value the section does print — a session id, the mux's error text — is minted
/// [`InertText::from_untrusted`] at its interpolation, so none of them can supply a line of its own.
///
/// The refusal line is the reason every Card can be `Unknown` at once — a manifest refused whole
/// contributes no claim for anybody (Q1) — so it is stated whether or not this tick had Cards.
fn render_engine(out: &mut String, tick: &DoctorTick, prefix: Option<&str>) {
    let manifest = crate::rules::shared_manifest();
    let _ = writeln!(out, "== Engine ==");
    let _ = writeln!(
        out,
        "  manifest: {}, version {}, {} rule(s)",
        manifest.source,
        manifest.version.as_deref().unwrap_or("(none stated)"),
        manifest.rules.rules().len()
    );
    match manifest.rules.refusal() {
        None => out.push_str("  refusal: none — every rule the manifest named is in the set\n"),
        Some(refusal) => {
            let _ = writeln!(
                out,
                "  refusal: {refusal} — the engine contributes no state claim for any Card"
            );
        }
    }
    let _ = writeln!(
        out,
        "  probes: cap {} pane(s) per tick, one `wezterm cli get-text` each, {} ms of wall time \
         in all; a reading counts for {} ms",
        screen::SCREEN_PROBES_PER_TICK,
        gather::SCREEN_BUDGET_MILLIS,
        screen::SCREEN_VALIDITY_MILLIS
    );

    let mut printed = false;
    for probe in &tick.screen_plan.probe {
        if !session_matches(&probe.card.session, prefix) {
            continue;
        }
        printed = true;
        render_engine_probe(out, manifest, tick, probe);
    }

    for (card, why) in &tick.screen_plan.declined {
        if !session_matches(&card.session, prefix) {
            continue;
        }
        printed = true;
        let _ = writeln!(
            out,
            "  {} / {}: {}",
            card.harness.display_name(),
            InertText::from_untrusted(card.session.as_str()).as_str(),
            not_probed_reason(why)
        );
    }

    if !printed {
        let _ = writeln!(
            out,
            "  {}",
            match tick.config.words() {
                Words::Necromancer => "(no pane was probed and no Card was declined this tick)",
                Words::Plain => "(no pane was probed and no row was declined this tick)",
            }
        );
    }
    let _ = writeln!(out);
}

/// One planned probe's row of `== Engine ==`: what reading that pane cost — or why nothing was
/// read — the rule the engine picked over it as candidate evidence, whether Rule Tl applied that
/// candidate, and the state the Card actually reads.
fn render_engine_probe(
    out: &mut String,
    manifest: &crate::rules::LoadedManifest,
    tick: &DoctorTick,
    probe: &screen::ScreenProbe,
) {
    let pane = probe.pane.pane();
    let label = format!(
        "  {} / {} pane {}:",
        probe.card.harness.display_name(),
        InertText::from_untrusted(probe.card.session.as_str()).as_str(),
        pane.as_u64()
    );
    if let Some((_card, why)) = tick
        .screens_read
        .declined
        .iter()
        .find(|(card, _why)| card == &probe.card)
    {
        // Planned and then not spent: the budget ran out, or the plan named a pane this tick did
        // not verify. Nothing was read, so the engine had no screen for it, and the Card keeps its
        // first-pass state (Q18 seq 2) — which is what `== Derived ==` shows.
        let _ = writeln!(out, "{label} {}", not_probed_reason(why));
        return;
    }
    if let Some(failure) = tick
        .screens_read
        .failures
        .iter()
        .find(|failure| failure.card == probe.card)
    {
        // The mux's own words, inert, and the consequence spelled out beside them: nothing was
        // concluded. A reader must never have to guess whether an unreadable pane was taken as
        // evidence of anything.
        let _ = writeln!(
            out,
            "{label} not read ({}); nothing was concluded from it — the engine saw no screen for it",
            InertText::from_untrusted(failure.error.trim_end()).as_str()
        );
        return;
    }
    let Some(observed) = tick
        .screens_read
        .screens
        .iter()
        .find(|observed| observed.pane == pane)
    else {
        let _ = writeln!(
            out,
            "{label} planned, but no reading came back — the engine saw no screen for it"
        );
        return;
    };
    // The reading arrived, so the spawn was spent: say what it cost by size alone — no byte of the
    // screen is printed (`ADR-0013`, `ADR-0026`).
    let size = format!(
        "{} line(s), {} bytes",
        observed.text.lines().count(),
        observed.text.len()
    );
    // Whichever noun the lexicon uses for one row of the sidebar.
    let reader = match tick.config.words() {
        Words::Necromancer => "the Card",
        Words::Plain => "the row",
    };
    let card = tick
        .reconciled
        .derived
        .cards
        .iter()
        .find(|card| card.id == probe.card);
    let reads = card.map_or_else(
        || format!("{reader} is not in this tick's Derived"),
        |card| {
            format!(
                "{reader} reads {} ({:?})",
                state_label(card.state),
                card.reason
            )
        },
    );
    let surface = agentlemancer_core::rules::PaneSurface {
        title: pane_title_of(tick, pane),
        screen: Some(observed.text.as_str()),
    };
    match manifest.rules.evaluate(&surface) {
        Some(matched) => {
            let id = manifest
                .rules
                .rule(matched.rule)
                .map_or("<unnamed>", |rule| rule.id.as_str());
            let _ = writeln!(
                out,
                "{label} read ({size}); rule `{id}` picked over its {}, candidate {}; {}; {reads}",
                channel_word(matched.channel),
                candidate_word(matched.outcome),
                candidate_applied(matched, card, reader)
            );
        }
        None => {
            let _ = writeln!(
                out,
                "{label} read ({size}); no rule matched — which says nothing either way; {reader} \
                 keeps the state its other signals derived: {reads}"
            );
        }
    }
}

/// Which part of the pane's surface a winning rule read, in the report's words.
fn channel_word(channel: agentlemancer_core::rules::Channel) -> &'static str {
    match channel {
        agentlemancer_core::rules::Channel::Title => "title",
        agentlemancer_core::rules::Channel::Screen => "screen",
    }
}

/// One rule outcome as a **candidate**, never as the Card's state: the outcome's name and the state
/// Rule Tl would move toward if every one of its gates held.
fn candidate_word(outcome: agentlemancer_core::rules::RuleOutcome) -> String {
    use agentlemancer_core::rules::RuleOutcome;
    match outcome {
        RuleOutcome::Working => format!("WORKING ({})", state_label(CardState::Busy)),
        RuleOutcome::Idle => format!("IDLE ({})", state_label(CardState::Idle)),
        RuleOutcome::Blocked => format!("BLOCKED ({})", state_label(CardState::Waiting)),
        RuleOutcome::Unknown => "UNKNOWN (no state)".to_owned(),
    }
}

/// Whether Rule Tl applied one candidate to `card`, read off the Card's reconciled state and reason
/// — the only record of what the engine's pick actually did (`ADR-0030`).
///
/// The two transforms each mint a reason of their own (`TitleEndsStaleBusy`, `ScreenCorroborated`),
/// so whether they fired is a fact this tick's `Derived` carries. WORKING is not a transform: it is
/// one corroborating claim among Rule S's, which a surviving report outranks, so the honest answer
/// for it is whether the Card's state agrees — never that it decided.
fn candidate_applied(
    matched: agentlemancer_core::rules::RuleMatch,
    card: Option<&Card>,
    reader: &str,
) -> String {
    use agentlemancer_core::rules::RuleOutcome;
    if matched.skip_state_update {
        return "a skip_state_update rule, so nothing was applied".to_owned();
    }
    let Some(card) = card else {
        return "applied to nothing".to_owned();
    };
    match matched.outcome {
        RuleOutcome::Unknown => "which claims no state, so nothing was applied".to_owned(),
        RuleOutcome::Idle => {
            if card.reason == agentlemancer_core::domain::StateReason::TitleEndsStaleBusy {
                "applied: Rule Tl's IDLE transform ended a stale reported Busy".to_owned()
            } else {
                format!(
                    "not applied: Rule Tl's IDLE transform needs a hook-reported Busy silent for \
                     {} s, a live Claude process, a fresh screen and an idle title as well",
                    agentlemancer_core::reconcile::TITLE_STALE_BUSY_MILLIS / 1000
                )
            }
        }
        RuleOutcome::Blocked => {
            if card.reason == agentlemancer_core::domain::StateReason::ScreenCorroborated {
                "applied: Rule Tl's BLOCKED transform lifted an Unknown silence to Waiting"
                    .to_owned()
            } else {
                "not applied: Rule Tl's BLOCKED transform lifts only an Unknown silence (never a \
                 disagreement) over its own pane's fresh screen"
                    .to_owned()
            }
        }
        RuleOutcome::Working => match card.state {
            CardState::Busy => format!(
                "one corroborating Busy claim at most, which agrees with what {reader} reads (a \
                 surviving report decides alone)"
            ),
            CardState::Dead
            | CardState::Waiting
            | CardState::Idle
            | CardState::Unknown
            | CardState::Done => "not applied: one corroborating Busy claim at most, and Rule S \
                                  resolved another state"
                .to_owned(),
        },
    }
}

/// This tick's title for `pane`, `None` when the mux named none.
///
/// Read from `tick.snapshot.panes` — the same listing the engine itself was handed — and never
/// re-fetched: a second `wezterm cli list` in a report section could only disagree with the tick it
/// is reporting on.
fn pane_title_of(tick: &DoctorTick, pane: PaneId) -> Option<&str> {
    tick.snapshot
        .panes
        .iter()
        .find(|observation| observation.pane == pane)
        .and_then(|observation| observation.pane_title.as_deref())
}

/// `== Integration (omp) ==`: whether the omp extension this build would install is the one on disk
/// (`ADR-0011`, arc 14 criterion 25).
///
/// **Appended by [`run`], not drawn by [`render`].** The finding is an observation of disk made with
/// this run's roots, composed where the composition happens; the claude and opencode hook-binary
/// rows went onto [`DoctorTick`] instead (there is one `base_tick()` literal to widen), and this
/// section could follow them. It reads through
/// [`agentlemancer_agents::omp::Omp::extension_source`] and [`artifact_match`], the same content and the
/// same comparison install uses, so this report can never describe an artifact by a rule that the
/// installer itself does not apply.
fn omp_integration_section(binary: &Result<PathBuf, String>, events_root: &Path) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "== Integration (omp) ==");
    let resolved = (|| -> Result<(PathBuf, PathBuf), String> {
        let bin = binary.clone()?;
        Ok((
            paths::omp_agent_dir().map_err(|error| error.to_string())?,
            bin,
        ))
    })();
    match resolved {
        Err(reason) => {
            let _ = writeln!(
                out,
                "  could not resolve omp's own roots: {}",
                InertText::from_untrusted(&reason).as_str()
            );
        }
        Ok((agent_dir, bin)) => {
            let (path, finding) = omp_extension_finding(&agent_dir, bin, events_root);
            let _ = writeln!(
                out,
                "  extension: {}",
                omp_extension_verdict(&path, finding)
            );
            render_hook_binary_rows(
                &mut out,
                "extension binary",
                &omp_hook_binary_rows(&agent_dir),
                HarnessKind::Omp,
            );
        }
    }
    let _ = writeln!(out);
    out
}

/// The omp extension's path and finding for this build at `bin`, its twin binary taken into
/// account ([`match_or_twin`]).
fn omp_extension_finding(
    agent_dir: &Path,
    bin: PathBuf,
    events_root: &Path,
) -> (PathBuf, ArtifactMatch) {
    let omp_for = |bin: PathBuf| {
        agentlemancer_agents::omp::Omp::new(agent_dir, bin, events_root.to_path_buf())
    };
    let twin = present_twin(&bin);
    let omp = omp_for(bin);
    let path = omp.extension_path();
    let own = artifact_match(&path, omp.extension_source().as_deref());
    let twin = twin.map(|twin| artifact_match(&path, omp_for(twin).extension_source().as_deref()));
    (path, match_or_twin(own, twin))
}

/// One omp extension finding, worded — the four answers and the remedy each one implies.
fn omp_extension_verdict(path: &Path, status: ArtifactMatch) -> String {
    match status {
        ArtifactMatch::Absent => format!(
            "absent — `gentle integration install omp` writes it ({})",
            scrub_path_prose(path)
        ),
        ArtifactMatch::Matches => format!(
            "matches this build byte-for-byte ({})",
            scrub_path_prose(path)
        ),
        ArtifactMatch::Outdated => format!(
            "outdated — an older agentlemancer wrote it; `gentle integration install omp` rewrites it in \
             place ({})",
            scrub_path_prose(path)
        ),
        ArtifactMatch::Differs => format!(
            "differs — hand-edited, half-written, or a stranger's file; install refuses to \
             overwrite one it did not write ({})",
            scrub_path_prose(path)
        ),
    }
}

/// Not one of the numbered sections `docs/acceptance/doctor.feature` enumerates, same as
/// [`render_wezterm_log`] and [`render_opencode_integration`]: a census of this tick's
/// **Lineage** resolution (`ADR-0012`), in the resolution's own words — otherwise invisible
/// except as a `superseded` badge on a Card or a fold a user has to open by hand.
///
/// Reads `tick.snapshot.lineage` — the one [`agentlemancer_core::lineage::resolve`] this tick already
/// ran, the same resolution [`render_derived`]'s Cards were built from — and nothing else; a
/// second resolution here could only disagree with the first by drifting (`ADR-0012`: lineage is
/// resolved once, over every harness's facts together).
///
/// The universe of sessions asked about is exactly the ids `agentlemancer::gather` folded into that
/// resolution ([`agentlemancer_core::ports::HarnessObservation::lineage`]'s own ids) — nothing wider,
/// because `LineageResolution` has no honest answer for a Session it was never handed facts for.
///
/// **The two counts are two different facts and are printed as two.** How many ancestors sit in a
/// resolved line is a statement about the *resolution*; how many Card rows are hidden is a
/// statement about the *sidebar*, and the second is always the smaller one, because an ancestor
/// that is alive, buried, or in another Crypt keeps its own row (`ADR-0012`'s honesty exception).
/// The hidden-row number is therefore summed from the Cards `reconcile` actually built — a census
/// that reported the line length as "folded" would be claiming to hide Cards that are on screen,
/// which is the one thing the badge itself is careful never to do.
fn render_lineage(out: &mut String, tick: &DoctorTick, prefix: Option<&str>) {
    let _ = writeln!(out, "== Lineage ==");
    let resolution = &tick.snapshot.lineage;

    let ids: BTreeSet<CardId> = tick
        .snapshot
        .programs
        .iter()
        .flat_map(|observation| observation.lineage.iter().map(|facts| facts.id.clone()))
        .filter(|id| session_matches(&id.session, prefix))
        .collect();

    let superseded = ids.iter().filter(|id| resolution.is_superseded(id)).count();
    let in_a_line: usize = resolution
        .heads()
        .iter()
        .filter(|head| session_matches(&head.session, prefix))
        .map(|head| resolution.ancestors(head).len())
        .sum();
    let folded: usize = tick
        .reconciled
        .derived
        .cards
        .iter()
        .filter(|card| session_matches(&card.id.session, prefix))
        .map(|card| card.lineage.folded.len())
        .sum();
    let _ = writeln!(
        out,
        "  {} session(s) with lineage facts, {superseded} superseded, {in_a_line} ancestor(s) in \
         a resolved line",
        ids.len()
    );
    // "Group" was the thirteenth Wave-A rename residue site (listed 2026-08-13): CONTEXT.md has
    // said **Crypt** since wave A, and the necromancer arm
    let _ = writeln!(
        out,
        "  {}",
        match tick.config.words() {
            Words::Necromancer => format!(
                "{folded} Card row(s) actually folded behind a head this tick (an ancestor that \
                 is alive, buried, or in another Crypt keeps its own row)"
            ),
            Words::Plain => format!(
                "{folded} row(s) actually folded behind a head this tick (an ancestor that is \
                 alive, hidden, or in another folder keeps its own row)"
            ),
        }
    );

    let notable: Vec<&CardId> = ids
        .iter()
        .filter(|id| {
            resolution.is_branched(id)
                || resolution.is_ambiguous(id)
                || resolution.is_rooted_here(id)
        })
        .collect();
    if notable.is_empty() {
        let _ = writeln!(out, "  (no branched, ambiguous, or rooted-here verdicts)");
    }
    for id in notable {
        let mut verdicts = Vec::new();
        if resolution.is_branched(id) {
            verdicts.push(match tick.config.words() {
                Words::Necromancer => {
                    "branched (more than one Session confirmed as continuing it; Superseded, \
                     folded behind neither)"
                }
                Words::Plain => {
                    "branched (more than one session confirmed as continuing it; superseded, \
                     folded behind neither)"
                }
            });
        }
        if resolution.is_ambiguous(id) {
            verdicts.push("ambiguous (more than one confirmed predecessor; continues neither)");
        }
        if resolution.is_rooted_here(id) {
            verdicts.push("rooted here (its named predecessor's file is gone)");
        }
        let _ = writeln!(
            out,
            "  {} / {}: {}",
            id.harness.display_name(),
            InertText::from_untrusted(id.session.as_str()).as_str(),
            verdicts.join("; ")
        );
    }
    let _ = writeln!(out);
}

/// This Card's own newest hook event, if its event file has one — newest by the delivered order
/// key ([`SessionEvents::newest`]), not by physical line: inside a spawn run (omp's or opencode's) a lower-pid
/// line appended last is older than the line before it (ADR-0039).
fn newest_event_for<'a>(tick: &'a DoctorTick, id: &CardId) -> Option<&'a HookEventV1> {
    tick.event_files
        .iter()
        .find(|group| group.card.as_ref() == Some(id))
        .and_then(|group| group.newest.and_then(|index| group.events.get(index)))
        .map(|listed| &listed.event)
}

/// Whether this Card's verified pane was minted despite its own newest hook-claimed pane link
/// being stale — a fact doctor can show its work for from data it already gathers (the event
/// file's newest `pane`/`at`, against `reconcile`'s own verified pane), without claiming *how*
/// `reconcile` got there. `agentlemancer-core`'s `VerifiedPane` carries that mechanism —
/// [`agentlemancer_core::domain`]'s `PaneProvenance` — as a `pub(crate)` field this binary is not
/// allowed to read (Rule V, "Stale-link revalidation"), so this is the honest substitute: it
/// says only what is true (the link was stale, the pane was verified anyway), never which of
/// Rule V's two ties supplied it.
///
/// `false` on any mismatch or missing data: no event file, no pane on the newest event, or a
/// pane that does not match — doctor annotates only what it can actually show its work for.
fn pane_link_was_stale(tick: &DoctorTick, id: &CardId, pane: PaneId) -> bool {
    newest_event_for(tick, id).is_some_and(|event| {
        event.pane == Some(pane) && !is_fresh(tick.now, event.at, PANE_LINK_VALIDITY_MILLIS)
    })
}

/// This Card's native catalog listing, as its owning harness's catalog reports it this tick —
/// `None` when the harness was not asked, or asked and did not list this session. Carries
/// [`SessionListing::title_is_derived`] alongside the title, so the caller can tell a native
/// title from one the adapter derived without re-guessing it from the text.
fn native_listing_for<'a>(tick: &'a DoctorTick, id: &CardId) -> Option<&'a SessionListing> {
    tick.snapshot
        .programs
        .iter()
        .find(|observation| observation.harness == id.harness)
        .and_then(|observation| {
            observation
                .sessions
                .iter()
                .find(|listing| listing.id == *id)
        })
}

/// A best-effort, clearly-labelled account of where a Card's rendered title came from —
/// `Card` itself carries only the final string, so this compares it against the alias and the
/// native listing the same tick observed rather than asserting a fact the core does not expose.
///
/// "alias", "native", and "derived" are exact once the title is traced to its listing: `alias`
/// is a direct field comparison, and `native` vs. `derived` reads
/// [`SessionListing::title_is_derived`] rather than re-inferring it from the string. Only the
/// remaining case — the rendered title matches neither the alias nor the native listing read
/// this tick (e.g. `reconcile`'s cross-listing contradiction rule blanked it) — is genuinely a
/// hedge, and is labelled as one.
fn title_source_label(
    title: &str,
    alias: Option<&String>,
    native: Option<&SessionListing>,
) -> &'static str {
    if alias.is_some_and(|alias| alias == title) {
        return "alias";
    }
    if title.is_empty() {
        return "empty — program stores no title";
    }
    match native {
        Some(listing) if listing.title == title && listing.title_is_derived => "derived",
        Some(listing) if listing.title == title => "native",
        _ => "unclear (inferred) — matches neither the alias nor the native title read this tick",
    }
}

/// The `--explain` report for a prefix that matched no known session id.
fn render_unknown_prefix(out: &mut String, prefix: &str, known_ids: &BTreeSet<String>) {
    let _ = writeln!(out, "== Explain ==");
    let _ = writeln!(
        out,
        "no known session id starts with {prefix:?} (case-insensitive)"
    );
    if known_ids.is_empty() {
        let _ = writeln!(out, "known session ids: (none observed this tick)");
    } else {
        let _ = writeln!(out, "known session ids:");
        for id in known_ids {
            let _ = writeln!(out, "  {}", InertText::from_untrusted(id).as_str());
        }
    }
    let _ = writeln!(out);
}

/// Section 8: every notice this tick's reaches imply, with its scope.
///
/// The scope is rendered through [`notice_scope_label`] — `agentlemancer_ui`'s curated prose, not
/// `NoticeScope`'s derived `Debug` name, which is Rust's own variant spelling and not a word a
/// user (or an agent reading this report) should have to decode.
fn render_notices(out: &mut String, tick: &DoctorTick) {
    let _ = writeln!(out, "== Notices ==");
    if tick.notices.is_empty() {
        let _ = writeln!(out, "  (none — everything this tick touched was read)");
    }
    for notice in &tick.notices {
        let _ = writeln!(
            out,
            "  [{:?}] {}: {} — {}",
            notice.severity,
            notice_scope_label(&notice.scope, tick.config.words()),
            notice.summary,
            notice.detail
        );
    }
}

/// The prose naming what a [`NoticeScope`] is, matching `agentlemancer_ui::notice`'s own
/// (private) `scope_label` word for word — the footer and this report must read the same way.
///
/// A hand-written copy rather than a shared call because that function is private to
/// `agentlemancer_ui`: nothing there currently needs a scope's prose outside its own summaries.
/// Exhaustively matched, no `_` arm, so a new `NoticeScope` variant fails this build rather
/// than falling back to a generic label. `words`-routed for the same reason its counterpart is:
/// `NoticeScope::Catalog`/`NoticeScope::Portal` are `Term`s, and a `plain`-vocabulary sidebar
/// whose footer reads "session list" must not be echoed back here as "Catalog".
fn notice_scope_label(scope: &NoticeScope, words: Words) -> String {
    match scope {
        NoticeScope::Mux => "wezterm cli".to_owned(),
        NoticeScope::Processes => "process table".to_owned(),
        NoticeScope::Harness(harness) => format!("{} store", harness.display_name()),
        NoticeScope::Catalog => Term::Catalog.display(words).to_owned(),
        NoticeScope::Repositories => "git".to_owned(),
        NoticeScope::EventLog => "event log".to_owned(),
        NoticeScope::Portal => Term::Portal.display(words).to_owned(),
        NoticeScope::Action => "action".to_owned(),
        NoticeScope::Store => "tracking data".to_owned(),
        NoticeScope::Terminal => "terminal".to_owned(),
        NoticeScope::Ledger(harness) => format!("{} ledger", harness.display_name()),
        NoticeScope::LedgerLane => "ledger".to_owned(),
    }
}

/// A wall-clock stamp as an ISO-8601 UTC string, `YYYY-MM-DDTHH:MM:SSZ`.
///
/// Hand-rolled rather than a date/time dependency (Boring Tech First: the workspace's pinned
/// set has none, and adding one is a reviewed decision this report does not need to force) —
/// [`civil_from_days`] is Howard Hinnant's well-known proleptic-Gregorian algorithm, exact
/// over the whole range an `i64` millisecond stamp can represent.
fn human_utc(ts: Timestamp) -> String {
    let millis = ts.as_millis();
    let days = millis.div_euclid(86_400_000);
    let time_of_day = millis.rem_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);
    let hour = time_of_day / 3_600_000;
    let minute = (time_of_day / 60_000) % 60;
    let second = (time_of_day / 1_000) % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// A signed millisecond age as `"42m ago"` / `"3h12m ago"` / `"5s in the future"`.
fn human_age(age_millis: i64) -> String {
    let duration = human_duration(age_millis.unsigned_abs());
    if age_millis < 0 {
        format!("{duration} in the future")
    } else {
        format!("{duration} ago")
    }
}

/// An unsigned millisecond span, coarsened to its two largest units.
fn human_duration(millis: u64) -> String {
    let total_seconds = millis / 1_000;
    let days = total_seconds / 86_400;
    let hours = (total_seconds % 86_400) / 3_600;
    let minutes = (total_seconds % 3_600) / 60;
    let seconds = total_seconds % 60;
    if days > 0 {
        format!("{days}d{hours}h")
    } else if hours > 0 {
        format!("{hours}h{minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m{seconds}s")
    } else {
        format!("{seconds}s")
    }
}

#[cfg(test)]
mod tests {
    /// Events of one generation (0), as `(line, event)` pairs.
    fn listed(events: Vec<(u64, HookEventV1)>) -> Vec<super::ListedEvent> {
        events
            .into_iter()
            .map(|(line, event)| super::ListedEvent {
                generation: 0,
                line,
                event,
            })
            .collect()
    }

    use super::{
        ArtifactMatch, BinaryName, BridgeModuleFinding, DoctorTick, HookBinaryFinding,
        HookBinaryRow, OpencodeIntegrationFindings, OpencodeIntegrationTick, SessionEvents,
        TuiConfigEntryFinding, WeztermIntegrationTick, WeztermLogFinding, argv_hook_binary_row,
        bounded_entries, bridge_module_finding, claude_hook_binary_rows, first_shell_word,
        gather_niri_raise, human_age, human_utc, is_entry_start, known_session_ids,
        matching_wezterm_entries, omp_hook_binary_rows, pick_wezterm_gui_log, render,
        render_hook_binary_rows, wezterm_log_in,
    };
    use crate::config::{ArrivalMode, Config, HintMode};
    use crate::portal::{ValidatedPortal, validate_portal};
    use agentlemancer_core::domain::{
        Card, CardId, Contested, Crypt, CryptId, HarnessKind, InertText, PaneId, SessionId,
        SessionListing, StateReason, TickId, Timestamp, TrackingState, TrackingStateParts,
        VerifiedPane,
    };
    use agentlemancer_core::lexicon::Words;
    use agentlemancer_core::ports::{HarnessObservation, HarnessReach};
    use agentlemancer_core::reconcile::{
        Derived, PANE_LINK_VALIDITY_MILLIS, PortReach, Reconciled, RefusalReading, RuleTrVerdict,
        TickSnapshot, TtyProcessReach,
    };
    use agentlemancer_core::tick_schedule::ProbeCosts;
    use agentlemancer_event_log::HookEventV1;
    use agentlemancer_system::niri::{NiriCli, NiriWindowsError, WindowMarks};
    use agentlemancer_ui::ThemeChoice;
    use agentlemancer_ui::{Notice, NoticeScope, NoticeSeverity};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;

    const NOW: Timestamp = Timestamp::new(1_700_000_000_000);

    fn claude(session: &str) -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(session.to_owned()),
        }
    }

    fn ago(millis: i64) -> Timestamp {
        Timestamp::new(NOW.as_millis() - millis)
    }

    fn empty_snapshot() -> TickSnapshot {
        TickSnapshot {
            tick: TickId::new(1),
            now: NOW,
            panes: Vec::new(),
            panes_reach: PortReach::Read,
            processes: Vec::new(),
            processes_reach: PortReach::Read,
            tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
            ttyless_processes_reach: agentlemancer_core::tick_schedule::SampleReach::Fresh,
            programs: Vec::new(),
            repos: Vec::new(),
            spawns: Vec::new(),
            home: None,
            lineage: agentlemancer_core::lineage::LineageResolution::default(),
            screens: Vec::new(),
            attended: Vec::new(),
            delivery_watermark: None,
            focus: agentlemancer_core::ports::FocusReading::NoClients,
            plain_folders: std::collections::BTreeMap::new(),
            crypts: Vec::new(),
        }
    }

    fn wire_event(kind: &str, at: Timestamp, note: Option<&str>) -> HookEventV1 {
        HookEventV1 {
            v: HookEventV1::VERSION,
            program: "claude-code".to_owned(),
            session: SessionId::new("s1".to_owned()),
            kind: kind.to_owned(),
            cwd: PathBuf::from("/home/u/proj"),
            pane: None,
            at,
            note: note.map(str::to_owned),
            tool: None,
            aborted: None,
            level: None,
            pid: None,
            tool_use_id: None,
            duration_ms: None,
            agent_id: None,
        }
    }

    fn base_tick() -> DoctorTick {
        DoctorTick {
            now: NOW,
            tick_cost: ProbeCosts::default(),
            worktree_costs: crate::gather::WorktreeCosts::default(),
            git_version: None,
            hide: crate::hide::HideSet::empty(),
            // A new named field of `DoctorTick` (task 10's recorded focus crossing); the neutral
            // value — an answered call that cost nothing.
            focus_crossing: crate::gather::FocusCrossing::default(),
            data_dir: PathBuf::from("/data"),
            config_dir: PathBuf::from("/home/u/.config/agentlemancer"),
            events_root: PathBuf::from("/data/events"),
            claude_hooks: Ok((
                PathBuf::from("/home/u/.claude/settings.json"),
                vec![HookBinaryRow {
                    artifact: PathBuf::from("/home/u/.claude/settings.json"),
                    finding: HookBinaryFinding::NoArtifact,
                }],
            )),
            claude_off_matcher: Vec::new(),
            opencode_hook_binaries: Vec::new(),
            binary: Ok(PathBuf::from("/usr/local/bin/agentlemancer")),
            config_path: PathBuf::from("/home/u/.config/agentlemancer/config.toml"),
            config_existed: false,
            config: Config::default(),
            config_unknown_keys: Vec::new(),
            portal: crate::sidecar::Portal::default(),
            portal_validated: ValidatedPortal::NONE,
            snapshot: empty_snapshot(),
            event_files: Vec::new(),
            log_read_error: None,
            tracking: TrackingState::default(),
            tracking_load_error: None,
            reconciled: Reconciled {
                tracking: TrackingState::default(),
                changed: false,
                derived: Derived {
                    tick: TickId::new(1),
                    crypts: Vec::new(),
                    cards: Vec::new(),
                    hidden_crypts: Vec::new(),
                },
                refusals: BTreeMap::new(),
                uncarded_agents: Vec::new(),
                working_folder_pids: BTreeMap::new(),
            },
            notices: Vec::new(),
            screen_plan: agentlemancer_core::screen::ScreenProbePlan {
                probe: Vec::new(),
                declined: Vec::new(),
            },
            screens_read: crate::gather::ScreensRead::default(),
            github_section: off_github_section(),
            ledger_section: String::new(),
            wezterm_log: WeztermLogFinding {
                path: None,
                entries: Vec::new(),
            },
            opencode_integration: OpencodeIntegrationTick {
                status: Ok(OpencodeIntegrationFindings {
                    server_plugin: (
                        PathBuf::from("/config/opencode/plugins/agentlemancer.js"),
                        ArtifactMatch::Absent,
                    ),
                    tui_manifest: (
                        PathBuf::from("/data/agentlemancer/integrations/opencode-tui/package.json"),
                        ArtifactMatch::Absent,
                    ),
                    tui_entry: (
                        PathBuf::from("/data/agentlemancer/integrations/opencode-tui/tui.js"),
                        ArtifactMatch::Absent,
                    ),
                    tui_config_entry: TuiConfigEntryFinding::NoConfigFile,
                }),
            },
            wezterm_integration: WeztermIntegrationTick {
                module: (
                    PathBuf::from("/config/agentlemancer/wezterm/agentlemancer-bridge.lua"),
                    BridgeModuleFinding::Absent,
                ),
                raise: None,
            },
        }
    }

    /// The `== Integration (wezterm) ==` section of a rendered report, heading included, up to
    /// the next heading — tests-only, so a section-scoped assertion cannot trip on another
    /// section's words (operator edit, Arc 7 run 3).
    fn wezterm_section_for_test(report: &str) -> String {
        let mut lines = report.lines();
        let mut section = Vec::new();
        for line in lines.by_ref() {
            if line.starts_with("== Integration (wezterm) ==") {
                section.push(line);
                break;
            }
        }
        for line in lines {
            if line.starts_with("== ") {
                break;
            }
            section.push(line);
        }
        section.join("\n")
    }

    #[test]
    fn wezterm_integration_section_states_only_module_and_polling_evidence() {
        // Exhaustive over the finding by construction: the `expected` wording is decided by a
        // `match` with no `_` arm, so a new variant cannot be added without being worded here,
        // and the arrays above it are what actually drive the rendering.
        for module in [
            BridgeModuleFinding::Absent,
            BridgeModuleFinding::Matches,
            BridgeModuleFinding::Outdated { version: 4 },
            BridgeModuleFinding::Outdated { version: 5 },
            BridgeModuleFinding::Differs,
            BridgeModuleFinding::Unreadable {
                reason: "Is a directory (os error 21)".to_owned(),
            },
        ] {
            let expected = match &module {
                BridgeModuleFinding::Absent => "absent",
                BridgeModuleFinding::Matches => "matches this build",
                BridgeModuleFinding::Differs => "differs",
                BridgeModuleFinding::Outdated { version: 4 } => concat!(
                    "module: present, bridge v4 — outdated: this build writes v6, which raises ",
                    "another window only on a request carrying this install's token and only for ",
                    "a pane its own WezTerm window hosts (an older handler acted on a request any ",
                    "program's printed bytes could carry); `gentle integration install wezterm` ",
                    "rewrites it in place (/config/agentlemancer/wezterm/agentlemancer-bridge.lua)"
                ),
                BridgeModuleFinding::Outdated { .. } => concat!(
                    "module: present, bridge v5 — outdated: this build writes v6, which raises ",
                    "another window only on a request carrying this install's token and only for ",
                    "a pane its own WezTerm window hosts (an older handler acted on a request any ",
                    "program's printed bytes could carry); `gentle integration install wezterm` ",
                    "rewrites it in place (/config/agentlemancer/wezterm/agentlemancer-bridge.lua)"
                ),
                BridgeModuleFinding::Unreadable { .. } => concat!(
                    "present, but could not be read ",
                    "(/config/agentlemancer/wezterm/agentlemancer-bridge.lua): Is a directory (os error 21)"
                ),
            };
            let unreadable = matches!(module, BridgeModuleFinding::Unreadable { .. });
            let mut tick = base_tick();
            tick.wezterm_integration.module.1 = module;
            let report = render(&tick, None, true);
            assert!(report.contains("== Integration (wezterm) =="), "{report}");
            assert!(report.contains(expected), "{report}");
            assert!(report.contains("polling: available"), "{report}");
            // False evidence, the whole point of the variant: a path that is occupied is never
            // reported as one that is free.
            assert!(
                !unreadable || !report_row(&report, "module:").contains("absent"),
                "{report}"
            );
            // Operator edit (Arc 7 run 3, coder f31-a1's test-wrong): the no-liveness-claim rule
            // is D9's rule for THIS section; the whole report legitimately prints
            // `theme.loaded:` (pinned by a pre-existing test), so the check is scoped to the
            // section's own lines.
            let section = wezterm_section_for_test(&report);
            assert!(!section.contains("loaded"), "{section}");
            assert!(!section.contains(" live"), "{section}");
            assert!(!section.contains(" active"), "{section}");
        }
        // No `feed:` row exists any more (A29): a retired feed is never mentioned.
        let report = render(&base_tick(), None, true);
        assert!(report_row(&report, "feed:").is_empty(), "{report}");
    }

    /// The module row names the installed version, and a module an older agentlemancer wrote (an
    /// older version line, read the one way `module_version` reads it — v4 and v5) is `outdated`
    /// with the install command that upgrades it in place — never merely `differs`. This build's
    /// module matches for whatever token it carries; a hand edit, a v6 line without a well-formed
    /// token, a newer version and an unversioned marker stay `differs`: none of them is a
    /// generation this build knows it supersedes.
    #[test]
    fn the_bridge_module_row_names_the_installed_version_and_calls_v4_and_v5_outdated() {
        let dir = temp();
        let path = dir.path().join("agentlemancer-bridge.lua");
        let rendered = agentlemancer_system::bridge::render_module(
            &agentlemancer_system::bridge::FocusToken::from_bytes([0x5a; 16]),
        );
        let other = agentlemancer_system::bridge::render_module(
            &agentlemancer_system::bridge::FocusToken::from_bytes([0xc3; 16]),
        );
        let write = |text: &str| {
            if let Err(error) = std::fs::write(&path, text) {
                panic!("writing the fixture must succeed, got {error:?}");
            }
        };
        for (text, expected) in [
            (
                "-- agentlemancer bridge v4\nreturn {}\n".to_owned(),
                BridgeModuleFinding::Outdated { version: 4 },
            ),
            (
                "-- agentlemancer bridge v5\nreturn {}\n".to_owned(),
                BridgeModuleFinding::Outdated { version: 5 },
            ),
            (rendered.clone(), BridgeModuleFinding::Matches),
            (other, BridgeModuleFinding::Matches),
            (
                format!("{rendered}-- hand edit\n"),
                BridgeModuleFinding::Differs,
            ),
            (
                agentlemancer_system::bridge::MODULE_TEMPLATE.to_owned(),
                BridgeModuleFinding::Differs,
            ),
            (
                "-- agentlemancer bridge v6\nreturn {}\n".to_owned(),
                BridgeModuleFinding::Differs,
            ),
            (
                "-- agentlemancer bridge v7\nreturn {}\n".to_owned(),
                BridgeModuleFinding::Differs,
            ),
            (
                "-- agentlemancer bridge vold\n".to_owned(),
                BridgeModuleFinding::Differs,
            ),
        ] {
            write(&text);
            assert_eq!(bridge_module_finding(&path), expected, "{text:?}");
        }

        let mut tick = base_tick();
        tick.wezterm_integration.module.1 = BridgeModuleFinding::Matches;
        let report = render(&tick, None, true);
        assert_eq!(
            report_row(&report, "module:"),
            "  module: present, bridge v6, matches this build \
             (/config/agentlemancer/wezterm/agentlemancer-bridge.lua)"
        );
    }

    /// Design R14 / `ADR-0038` C4: without `NIRI_SOCKET` in agentlemancer's own environment there is
    /// no `raise:` row and niri is never run; with it, the row reports only the counts niri's
    /// list showed, one fixed sentence of what the marker enables, or the failure in words.
    #[test]
    fn the_raise_row_appears_only_with_a_niri_socket_and_says_only_what_niri_listed() {
        let section = wezterm_section_for_test(&render(&base_tick(), None, true));
        assert!(!section.contains("raise:"), "{section}");
        assert!(!section.contains("niri"), "{section}");

        let cases: [(Result<WindowMarks, NiriWindowsError>, &str); 6] = [
            (
                Ok(WindowMarks {
                    wezterm_windows: 3,
                    marked: 2,
                }),
                "  raise: niri — 2 of 3 WezTerm windows carry agentlemancer's title marker; a Jump \
                 uses it when a bridge v6 or later handler runs with NIRI_SOCKET in WezTerm's environment",
            ),
            (
                Ok(WindowMarks {
                    wezterm_windows: 2,
                    marked: 0,
                }),
                "  raise: niri — none of 2 WezTerm windows carries agentlemancer's title marker; add \
                 { niri_titles = true } to apply_to_config, or end your own format-window-title \
                 handler with agentlemancer_bridge.window_title(...)",
            ),
            (
                Err(NiriWindowsError::NotInstalled),
                "  raise: niri — could not list windows: niri was not found on PATH",
            ),
            (
                Err(NiriWindowsError::TimedOut { after_millis: 3000 }),
                "  raise: niri — could not list windows: niri did not answer within 3000 ms",
            ),
            (
                Err(NiriWindowsError::Exited {
                    exit: Some(1),
                    stderr: InertText::from_untrusted("Error: \u{1b}[31mno socket"),
                }),
                "  raise: niri — could not list windows: niri exited 1: Error: <U+001B>[31mno \
                 socket",
            ),
            (
                Err(NiriWindowsError::NotUnderstood {
                    found: "no JSON (a syntax error)".to_owned(),
                }),
                "  raise: niri — could not list windows: expected a JSON array of windows, found \
                 no JSON (a syntax error)",
            ),
        ];
        for (raise, expected) in cases {
            let mut tick = base_tick();
            tick.wezterm_integration.raise = Some(raise);
            let report = render(&tick, None, true);
            let section = wezterm_section_for_test(&report);
            assert_eq!(report_row(&section, "raise:"), expected, "{section}");
            assert!(
                section.find("module:") < section.find("raise:")
                    && section.find("raise:") < section.find("polling:"),
                "{section}"
            );
            assert!(!section.contains('\u{1b}'), "{section:?}");
            assert!(!section.contains("loaded"), "{section}");
            assert!(!section.contains(" live"), "{section}");
            assert!(!section.contains(" active"), "{section}");
            assert!(
                !section.contains("raises"),
                "never a working raise: {section}"
            );
        }
    }

    /// The gather side of R14: no socket runs nothing; a socket runs the one probe built for it.
    #[test]
    fn the_niri_probe_runs_only_for_a_socket() {
        assert_eq!(
            gather_niri_raise(None, |_| panic!("no NIRI_SOCKET must run no niri")),
            None
        );

        let dir = temp();
        let empty = dir.path().join("empty-bin");
        if let Err(error) = std::fs::create_dir_all(&empty) {
            panic!("an empty PATH entry must be creatable, got {error:?}");
        }
        let socket = dir.path().join("niri.sock").into_os_string();
        let mut asked = Vec::new();
        let finding = gather_niri_raise(Some(socket.clone()), |given| {
            asked.push(given.clone());
            NiriCli::new(
                PathBuf::from("niri"),
                std::time::Duration::from_secs(10),
                agentlemancer_system::niri::child_env(given, Some(empty.clone().into_os_string())),
            )
        });
        assert_eq!(asked, vec![socket]);
        assert_eq!(finding, Some(Err(NiriWindowsError::NotInstalled)));
    }

    /// The first row of `report` whose trimmed start is `prefix`.
    fn report_row<'a>(report: &'a str, prefix: &str) -> &'a str {
        report
            .lines()
            .find(|line| line.trim_start().starts_with(prefix))
            .unwrap_or("")
    }

    #[test]
    fn human_utc_formats_a_known_epoch_millisecond_stamp() {
        assert_eq!(human_utc(Timestamp::new(0)), "1970-01-01T00:00:00Z");
        assert_eq!(
            human_utc(Timestamp::new(1_700_000_000_000)),
            "2023-11-14T22:13:20Z"
        );
    }

    #[test]
    fn human_age_reports_past_and_future_ages() {
        assert_eq!(human_age(42 * 60_000), "42m0s ago");
        assert_eq!(human_age(-5_000), "5s in the future");
        assert_eq!(human_age(90 * 60_000), "1h30m ago");
    }

    #[test]
    fn every_section_heading_is_present_in_the_default_report() {
        let tick = base_tick();
        let report = render(&tick, None, true);

        let headings = [
            "== Environment ==",
            "== Config ==",
            "== Panes ==",
            "== Processes ==",
            "== WezTerm config callbacks",
            "== Worktrees ==",
            // Arc 16: right after `== Worktrees ==`.
            "== GitHub ==",
            "== Programs ==",
            "== Events ==",
            "== Store ==",
            "== Derived",
            "== Lineage ==",
            // Q16 seq 1 / task 10: `== Engine ==` replaces `== Screen ==`.
            "== Engine ==",
            "== Notices ==",
        ];
        for heading in headings {
            assert!(
                report.contains(heading),
                "missing {heading:?} in:\n{report}"
            );
        }
        let at = |heading: &str| report.find(heading).unwrap_or(usize::MAX);
        for pair in headings.windows(2) {
            assert!(
                at(pair[0]) < at(pair[1]),
                "{:?} must come before {:?} in:\n{report}",
                pair[0],
                pair[1]
            );
        }
        let worktrees_end = report
            .split("== Worktrees ==")
            .nth(1)
            .and_then(|rest| rest.split("\n\n").nth(1))
            .unwrap_or_default();
        assert!(
            worktrees_end.starts_with("== GitHub =="),
            "== GitHub == follows == Worktrees == directly:\n{report}"
        );
    }

    /// A tick with one Catalog session and one event file, shared by the default-mode and
    /// `--full` tests below so they observe the exact same input.
    fn tick_with_one_session_and_one_event_file() -> DoctorTick {
        let mut tick = base_tick();
        tick.snapshot.programs.push(HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: NOW,
            reach: HarnessReach::Read,
            sessions: vec![SessionListing {
                id: claude("s1"),
                title: "hello".to_owned(),
                title_is_derived: false,
                folder: PathBuf::from("/home/u/proj"),
                last_active: None,
            }],
            signals: Vec::new(),
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        });
        tick.event_files.push(SessionEvents {
            label: "claude-code".to_owned(),
            session: SessionId::new("s1".to_owned()),
            card: Some(claude("s1")),
            path: PathBuf::from("/data/events/claude-code-s1.jsonl"),
            line_count: 1,
            newest_generation: 0,
            events: listed(vec![(1, wire_event("SessionStart", ago(1_000), None))]),
            newest: Some(0),
        });
        tick
    }

    #[test]
    fn the_default_report_summarizes_programs_and_events_instead_of_listing_them() {
        let tick = tick_with_one_session_and_one_event_file();

        let report = render(&tick, None, false);

        assert!(
            report.contains("  sessions: 1 in the Catalog (--full lists them)"),
            "{report}"
        );
        assert!(
            report.contains("  files: 1 (1 with a record marked FRESH; --full lists every file)"),
            "{report}"
        );
        assert!(
            !report.contains("-- claude-code / "),
            "the default report must not print a per-file event block: {report}"
        );
        assert!(
            !report.contains("  session "),
            "the default report must not print a per-session Catalog line: {report}"
        );
    }

    #[test]
    fn full_restores_the_per_session_and_per_file_dumps() {
        let tick = tick_with_one_session_and_one_event_file();

        let report = render(&tick, None, true);

        assert!(
            report.contains("  session s1 title=\"hello\" cwd=/home/u/proj last_active=(none)"),
            "{report}"
        );
        assert!(report.contains("-- claude-code / s1 --"), "{report}");
        assert!(
            report.contains("  file: /data/events/claude-code-s1.jsonl"),
            "{report}"
        );
        assert!(
            !report.contains("  sessions: 1 in the Catalog"),
            "--full must not also print the summary line: {report}"
        );
        assert!(
            !report.contains("with a record marked FRESH"),
            "--full must not also print the summary line: {report}"
        );
    }

    #[test]
    fn tick_cost_names_both_worktree_lanes_with_the_rows_asked_and_their_bound() {
        let mut tick = base_tick();
        tick.worktree_costs = crate::gather::WorktreeCosts {
            per_project_git_ms: 14,
            worktree_facts_ms: 21,
            fact_rows_probed: 3,
        };
        let report = render(&tick, None, true);
        assert!(report.contains("per-project git:  14 ms"), "{report}");
        assert!(
            report.contains("worktree facts:   21 ms (3 of at most 4 rows asked; 100 ms allowed"),
            "{report}"
        );
    }

    /// A record with `/w/notes` added and a hidden path carrying a terminal escape.
    fn added_notes_hidden_old() -> TrackingState {
        use agentlemancer_core::domain::{CryptId, TrackingStateParts};
        TrackingState::from_parts(TrackingStateParts {
            crypts_added: [CryptId::new(PathBuf::from("/w/notes"))].into(),
            crypts_hidden: [CryptId::new(PathBuf::from("/w/old\u{1b}[2J"))].into(),
            tracked: std::collections::BTreeSet::new(),
            buried: std::collections::BTreeSet::new(),
            adopted: std::collections::BTreeSet::new(),
            aliases: std::collections::BTreeMap::new(),
            group_order: Vec::new(),
            collapsed: std::collections::BTreeSet::new(),
            card_order: std::collections::BTreeMap::new(),
            lineage_expanded: std::collections::BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        })
    }

    /// A listing entry at `path`, for the doctor fixtures.
    fn entry(path: &str) -> agentlemancer_core::git_facts::ChamberEntry {
        agentlemancer_core::git_facts::ChamberEntry {
            path: PathBuf::from(path),
            head: None,
            branch: None,
            bare: false,
            locked: false,
            prunable: false,
        }
    }

    /// Slice-4 review F-3/F-4/F-5: counts come only from what git listed (a Card-proven row is
    /// not listed), a never-listed project prints no count, a hidden and undrawn known repository
    /// keeps its diagnostics, an unread version invents no reason, and every path is inert.
    #[test]
    fn worktrees_reports_every_known_repository_from_what_git_listed_with_every_path_inert() {
        use agentlemancer_core::domain::{ChamberId, CryptId};
        use agentlemancer_core::git_facts::{
            ChamberFacts, ChamberObservation, CryptObservation, GitAnswer, GitFailure, Listing,
        };
        use agentlemancer_core::tick_schedule::ElapsedMillis;

        let mut tick = base_tick();
        tick.hide = match crate::hide::HideSet::compile(&["/w/repo-tmp*".to_owned()], None) {
            Ok(set) => set,
            Err(error) => panic!("the pattern compiles: {error}"),
        };
        tick.tracking = added_notes_hidden_old();
        let failed = GitFailure {
            expected: "`git worktree list` to answer".to_owned(),
            found: "exit 128: fatal \u{1b}[31mbad".to_owned(),
            at: ElapsedMillis::new(9),
        };
        let observed = || ChamberObservation {
            hidden_by_glob: false,
            folder: GitAnswer::NotAsked,
            created: GitAnswer::NotAsked,
            facts: ChamberFacts::not_asked(),
        };
        let hidden_root = CryptId::new(PathBuf::from("/w/old\u{1b}[2J"));
        tick.snapshot.crypts = vec![
            // Never listed, with one Card-proven row observed: no count is claimed.
            CryptObservation {
                root: CryptId::new(PathBuf::from("/w/broken")),
                listing: Listing::Never {
                    failed: failed.clone(),
                },
                chambers: [(ChamberId::new(PathBuf::from("/w/broken")), observed())].into(),
                base: GitAnswer::Unknown(failed.clone()),
                branches: GitAnswer::NotAsked,
            },
            // Listed (stale), hidden and drawn nowhere; one extra Card-proven row not listed.
            CryptObservation {
                root: hidden_root,
                listing: Listing::Stale {
                    last: vec![
                        entry("/w/repo"),
                        entry("/w/repo-tmp1"),
                        entry("/w/repo-tmp2"),
                    ],
                    last_sampled: ElapsedMillis::new(4),
                    failed,
                },
                chambers: [
                    (ChamberId::new(PathBuf::from("/w/repo")), observed()),
                    (ChamberId::new(PathBuf::from("/w/repo-tmp1")), observed()),
                    (ChamberId::new(PathBuf::from("/w/repo-tmp2")), observed()),
                    (ChamberId::new(PathBuf::from("/w/repo-tmp3")), observed()),
                ]
                .into(),
                base: GitAnswer::NotAsked,
                branches: GitAnswer::NotAsked,
            },
        ];

        let report = render(&tick, None, true);
        assert!(
            report.contains(
                "git: version unknown this tick (not read, or the read failed); worktree facts \
                 need >= 2.44"
            ),
            "{report}"
        );
        assert!(
            report.contains("\"/w/repo-tmp*\": 2 of 3 listed worktrees"),
            "{report}"
        );
        assert!(report.contains("added projects:\n  /w/notes\n"), "{report}");
        assert!(
            report.contains(
                "  /w/broken: base unknown (exit 128: fatal <U+001B>[31mbad); listing never \
                 succeeded (exit 128: fatal <U+001B>[31mbad): no worktree count known; not drawn"
            ),
            "{report}"
        );
        assert!(
            report.contains(
                "3 worktrees in the last listing, sampled at 4 ms, 2 hidden by pattern; hidden, \
                 not drawn"
            ),
            "{report}"
        );
        assert!(
            report.contains("other projects drawn:\n  (none)"),
            "{report}"
        );
        let section = report
            .split("== Worktrees ==")
            .nth(1)
            .unwrap_or_default()
            .split("\n\n")
            .next()
            .unwrap_or_default();
        assert!(
            !section.contains('\u{1b}'),
            "a raw escape reached the report: {section:?}"
        );
    }

    #[test]
    fn worktrees_names_a_read_version_and_its_gate() {
        let mut tick = base_tick();
        tick.git_version = Some(agentlemancer_system::worktree_probe::GitVersion {
            major: 2,
            minor: 43,
        });
        let report = render(&tick, None, true);
        assert!(
            report.contains("git: 2.43 (worktree facts need >= 2.44: NOT met"),
            "{report}"
        );
    }

    #[test]
    fn tick_cost_renders_every_fixed_probe_class_in_both_vocabularies() {
        let mut tick = base_tick();
        tick.tick_cost = ProbeCosts {
            wezterm_list_ms: 1,
            per_tty_ps_ms: 2,
            ttyless_ps_ms: 3,
            repo_git_ms: 4,
            screen_ms: 5,
            total_ms: 15,
        };
        let necromancer = render(&tick, None, true);
        tick.config.theme.mode = agentlemancer_ui::ThemeMode::Plain;
        let plain = render(&tick, None, true);
        for label in [
            "== Tick cost ==",
            "wezterm cli list:",
            "per-pane ps:",
            "tty-less listing:",
            "per-folder git:",
            "screen probes:",
            "total:",
        ] {
            assert!(
                necromancer.contains(label),
                "missing {label}: {necromancer}"
            );
            assert!(plain.contains(label), "missing {label}: {plain}");
        }
    }

    #[test]
    fn the_config_section_reports_the_path_existence_effective_values_and_unknown_keys() {
        let mut tick = base_tick();
        tick.config_path = PathBuf::from("/home/u/.config/agentlemancer/config.toml");
        tick.config_existed = true;
        tick.config = Config {
            arrivals: crate::config::ArrivalsConfig {
                mode: ArrivalMode::AppendRight,
            },
            portal: crate::config::PortalConfig { animation: false },
            hints: HintMode::Once,
            programs: crate::config::HarnessesConfig::default(),
            theme: crate::config::ThemeConfig::default(),
            worktrees: crate::config::WorktreesConfig::default(),
            github: crate::config::GithubConfig::default(),
            list: crate::config::ListConfig::default(),
        };
        tick.config_unknown_keys = vec!["arrivals.mood".to_owned()];

        let report = render(&tick, None, true);

        assert!(
            report.contains("/home/u/.config/agentlemancer/config.toml"),
            "{report}"
        );
        assert!(report.contains("existed:          true"), "{report}");
        assert!(report.contains("append-right"), "{report}");
        assert!(report.contains("arrivals.mood"), "{report}");
        // The one setting that makes agentlemancer write into a pane it does not own is answerable
        // from `doctor` alone, with both values it accepts named beside it.
        assert!(
            report.contains("portal.animation: false (accepted: true, false)"),
            "{report}"
        );
        // The design system in force, both halves (`ADR-0014`). The tier especially: it is the
        // only setting here that depends on a fact about the user's font, which agentlemancer refuses
        // to guess — so the report has to be able to answer "which one am I on?".
        assert!(
            report.contains("theme.name:       cold_crypt (accepted: cold_crypt, votive, seance)"),
            "{report}"
        );
        assert!(
            report.contains("theme.tier:       unicode (accepted: unicode, nerdfont, ascii)"),
            "{report}"
        );
    }

    #[test]
    fn the_focus_row_states_the_default_claim_and_that_it_rests_on_no_report() {
        // `doctor` never opens a terminal, so this row can only ever show the untouched
        // default — Focused, resting on no report — and must say so plainly rather than let a
        // reader mistake `Focused` for a confirmed observation (QA round 2, "make focus
        // falsifiable").
        let tick = base_tick();
        let report = render(&tick, None, true);

        assert!(
            report.contains("focus:       Focused (the default — no report has arrived)"),
            "{report}"
        );
        assert!(
            report.contains("doctor's own tick opens no terminal"),
            "the row must explain why it can never show a report: {report}"
        );
    }

    #[test]
    fn theme_setting_prints_a_config_level_refusal_the_row_used_to_never_reach() {
        // Before the `[theme]` carve-out (`ADR-0014`, QA round 2), a value like this refused the
        // whole process at startup, so `gentle doctor` never ran to print anything about it — the
        // `refused` half of `theme.loaded` was dead code, provably: nothing could reach it for
        // this reason. Now `config::load` starts anyway and hands the refusal to this tick.
        let mut tick = base_tick();
        tick.config.theme.refusals = vec![crate::config::CosmeticRefusal {
            key: "theme.name",
            found: "\"midnight\"".to_owned(),
            accepted: ThemeChoice::accepted(),
            fallback: "cold_crypt",
        }];

        let report = render(&tick, None, true);

        assert!(
            report.contains(
                "theme.setting:    refused — theme.name: \"midnight\" is not one of: \
                 cold_crypt, votive, seance; using cold_crypt instead"
            ),
            "{report}"
        );
        // The theme actually in force (the default, since `name` never took) still loads and
        // reports `ok` on its own row right after — the two rows answer different questions.
        assert!(
            report.contains(
                "theme.loaded:     ok — cold_crypt loaded and passed every contrast and \
                 uniqueness check"
            ),
            "{report}"
        );
    }

    #[test]
    fn the_presentation_rows_state_the_mode_the_words_and_every_harness_decoration() {
        // The default is immersive and the necromancer words; the shipped classes and avatars are
        // reported active (`ADR-0051`).
        let report = render(&base_tick(), None, true);
        for want in [
            "theme mode:       immersive",
            "theme words:      necromancer",
            "class cc:         the Scribe\n",
            "avatar cc:        scribe\n",
            "class oc:         the Bone Artificer\n",
            "avatar oc:        bone-artificer\n",
            "class om:         the Wisp\n",
            "avatar om:        wisp\n",
        ] {
            assert!(report.contains(want), "{want:?} in {report}");
        }
        for absent in [
            "theme refusal:",
            "theme notice:",
            "class cc refusal:",
            "lexicon.words:",
        ] {
            assert!(!report.contains(absent), "{absent:?} in {report}");
        }
    }

    #[test]
    fn plain_reports_the_decoration_as_inactive() {
        let mut tick = base_tick();
        tick.config.theme.mode = agentlemancer_ui::ThemeMode::Plain;
        tick.config.theme.harnesses.oc.class = "the Tinker".to_owned();
        tick.config.theme.customization = vec![crate::config::Customization::Invalid {
            path: "theme.harnesses.cc.avatar".to_owned(),
            reason: "\"dragon\" is not one of: scribe".to_owned(),
        }];
        let report = render(&tick, None, true);
        for want in [
            "theme mode:       plain",
            "theme words:      plain",
            "class oc:         the Tinker (inactive in plain)",
            "avatar cc:        scribe (inactive in plain)",
            "avatar cc refusal: \"dragon\" is not one of: scribe",
            "theme notice:     invalid theme customization theme.harnesses.cc.avatar; using default",
        ] {
            assert!(report.contains(want), "{want:?} in {report}");
        }
    }

    #[test]
    fn a_malformed_harness_table_is_reported_with_its_reason_once_and_inert() {
        let mut tick = base_tick();
        tick.config.theme.customization = vec![
            crate::config::Customization::Invalid {
                path: "theme.harnesses".to_owned(),
                reason: "not a table: integer 7".to_owned(),
            },
            crate::config::Customization::Invalid {
                path: "theme.harnesses.oc".to_owned(),
                reason: "not a table: \u{1b}[31mstring".to_owned(),
            },
        ];
        let report = render(&tick, None, true);
        for want in [
            "harnesses refusal: not a table: integer 7\n",
            "harness oc refusal: not a table: ",
        ] {
            assert_eq!(report.matches(want).count(), 1, "{want:?} in {report}");
        }
        assert!(!report.contains('\u{1b}'), "{report}");
        assert!(!report.contains("harness cc refusal:"), "{report}");
    }

    #[test]
    fn the_config_section_names_what_every_spawn_will_exec() {
        // `ADR-0010`: which binary a Resurrect runs used to depend on how WezTerm was launched.
        // It is now a configured decision, so `doctor` states it — both programs, and the shell
        // that resolves the ones left at their default.
        let mut tick = base_tick();
        tick.config.programs.opencode = Some(PathBuf::from("/Users/u/.opencode/bin/opencode"));

        let report = render(&tick, None, true);

        assert!(
            report
                .contains("programs:         claude   (default: resolved through the login shell)"),
            "{report}"
        );
        assert!(
            report.contains("programs:         opencode /Users/u/.opencode/bin/opencode"),
            "{report}"
        );
        assert!(
            report.contains("programs:         via      /bin/zsh -l -i -c ("),
            "the shell and its flags must be named, so the resolution is not a mystery: {report}"
        );
    }

    #[test]
    fn a_missing_config_file_is_reported_as_defaults_never_existed() {
        let tick = base_tick();

        let report = render(&tick, None, true);

        assert!(report.contains("existed:          false"), "{report}");
        assert!(report.contains("unknown keys:     (none)"), "{report}");
    }

    /// A bare pane observation with the given id and tty — enough for [`validate_portal`]'s witness
    /// comparison, nothing more.
    fn observed_pane(pane: u64, tty: &str) -> agentlemancer_core::ports::PaneObservation {
        agentlemancer_core::ports::PaneObservation {
            is_active: false,
            pane: agentlemancer_core::domain::PaneId::new(pane),
            tab: agentlemancer_core::domain::TabId::new(1),
            window: agentlemancer_core::domain::WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: None,
            tty: Some(agentlemancer_core::ports::TtyName::new(tty.to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    #[test]
    fn a_pane_with_no_agent_process_reports_ag_raises_own_refusal() {
        // `describe_pane_identity` must reuse `PaneIdentity::refusal_in` rather than a second
        // spelling — the exact words `gentle raise 5` would print for this same pane.
        let mut tick = base_tick();
        tick.snapshot.panes = vec![observed_pane(5, "ttys004")];

        let report = render(&tick, None, true);

        assert!(
            report.contains("identity: no agent process in pane 5"),
            "{report}"
        );
    }

    /// The Claude Code shape: identified through its own pid record
    /// (`agentlemancer_core::pane_identity`'s own worked example) — shared by the necromancer- and
    /// plain-vocabulary versions of the `identity:` row test below.
    fn tick_with_identified_pane() -> DoctorTick {
        let mut tick = base_tick();
        tick.snapshot.panes = vec![observed_pane(5, "ttys004")];
        tick.snapshot.processes = vec![agentlemancer_core::ports::ProcessObservation {
            pid: agentlemancer_core::ports::Pid::new(900),
            tty: Some(agentlemancer_core::ports::TtyName::new(
                "ttys004".to_owned(),
            )),
            command: "claude".to_owned(),
            args: "claude".to_owned(),
            harness: Some(HarnessKind::ClaudeCode),
            forwards_sessions: false,
            names_session: None,
        }];
        tick.snapshot.programs = vec![HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: NOW,
            reach: HarnessReach::Read,
            sessions: vec![SessionListing {
                id: claude("s1"),
                title: "a session".to_owned(),
                title_is_derived: false,
                folder: PathBuf::from("/home/u/proj"),
                last_active: Some(NOW),
            }],
            signals: vec![agentlemancer_core::ports::SessionSignal {
                session: SessionId::new("s1".to_owned()),
                source: agentlemancer_core::ports::SignalSource::StatusFile,
                observed_at: Some(NOW),
                evidence: agentlemancer_core::ports::Evidence::Process {
                    pid: agentlemancer_core::ports::Pid::new(900),
                },
            }],
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }];
        tick
    }

    #[test]
    fn a_pane_holding_an_identified_session_names_the_session_and_pid() {
        // Read back here through `doctor`'s per-pane `identity:` line rather than through
        // `gentle raise` itself.
        let report = render(&tick_with_identified_pane(), None, true);

        assert!(
            report.contains("identity: claude-code Session s1 (pid 900)"),
            "{report}"
        );
    }

    #[test]
    fn a_pane_holding_an_identified_session_speaks_plain_words() {
        // `ADR-0015`: `describe_pane_identity`'s `Identified` line names the CONTEXT.md term
        // "Session" — lower-cased under `[theme] mode = "plain"`, the same rule `gentle raise`
        // itself follows.
        let mut tick = tick_with_identified_pane();
        tick.config.theme.mode = agentlemancer_ui::ThemeMode::Plain;

        let report = render(&tick, None, true);

        assert!(
            report.contains("identity: claude-code session s1 (pid 900)"),
            "{report}"
        );
        assert!(
            !report.contains("identity: claude-code Session"),
            "{report}"
        );
    }

    /// A [`agentlemancer_core::lineage::LineageCandidate`] that confirms `predecessor` as continued —
    /// the shape `agentlemancer_core::lineage`'s own tests build (`continues`).
    fn continues(predecessor: CardId) -> agentlemancer_core::lineage::LineageCandidate {
        agentlemancer_core::lineage::LineageCandidate {
            predecessor,
            first_uuid: agentlemancer_core::lineage::Presence::Present,
            last_uuid: agentlemancer_core::lineage::Presence::Absent,
        }
    }

    fn lineage_facts(
        id: CardId,
        candidates: Vec<agentlemancer_core::lineage::LineageCandidate>,
        rooted_here: bool,
    ) -> agentlemancer_core::lineage::LineageFacts {
        agentlemancer_core::lineage::LineageFacts {
            id,
            candidates,
            rooted_here,
        }
    }

    /// One tick covering every shape `agentlemancer_core::lineage::resolve` refuses to guess at
    /// (`ADR-0012`): an ordinary fold, a branch, an ambiguity, and a rooted-here line — the same
    /// four cases `agentlemancer_core::lineage`'s own tests pin. Shared by the necromancer- and
    /// plain-vocabulary versions of the `== Lineage ==` test below.
    fn tick_with_lineage_facts() -> DoctorTick {
        let ancestor = claude("ancestor");
        let head = claude("head");
        let branched_anc = claude("branched-anc");
        let line_a = claude("line-a");
        let line_b = claude("line-b");
        let pred_one = claude("pred-one");
        let pred_two = claude("pred-two");
        let ambiguous_child = claude("ambiguous-child");
        let rooted = claude("rooted");

        let facts = vec![
            lineage_facts(ancestor.clone(), Vec::new(), false),
            lineage_facts(head.clone(), vec![continues(ancestor.clone())], false),
            lineage_facts(branched_anc.clone(), Vec::new(), false),
            lineage_facts(line_a.clone(), vec![continues(branched_anc.clone())], false),
            lineage_facts(line_b.clone(), vec![continues(branched_anc.clone())], false),
            lineage_facts(pred_one.clone(), Vec::new(), false),
            lineage_facts(pred_two.clone(), Vec::new(), false),
            lineage_facts(
                ambiguous_child.clone(),
                vec![continues(pred_one.clone()), continues(pred_two.clone())],
                false,
            ),
            lineage_facts(rooted.clone(), Vec::new(), true),
        ];
        let resolution = agentlemancer_core::lineage::resolve(&facts);

        let mut tick = base_tick();
        tick.snapshot.lineage = resolution;
        tick.snapshot.programs = vec![HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: NOW,
            reach: HarnessReach::Read,
            sessions: Vec::new(),
            signals: Vec::new(),
            skipped: Vec::new(),
            lineage: facts,
            non_sessions: Vec::new(),
        }];
        tick
    }

    #[test]
    fn the_lineage_section_reports_a_summary_and_every_notable_verdict_in_its_own_words() {
        let report = render(&tick_with_lineage_facts(), None, true);

        assert!(
            report.contains(
                "9 session(s) with lineage facts, 4 superseded, 1 ancestor(s) in a resolved line"
            ),
            "{report}"
        );
        // And the second number is the sidebar's, not the resolution's: this tick derived no Cards
        // at all, so nothing is hidden — reporting the line's length as "folded" would claim to be
        // hiding a Card that is not even there (`ADR-0012`).
        assert!(
            report.contains("0 Card row(s) actually folded behind a head this tick"),
            "{report}"
        );
        assert!(
            report.contains(
                "claude-code / branched-anc: branched (more than one Session confirmed as \
                 continuing it; Superseded, folded behind neither)"
            ),
            "{report}"
        );
        assert!(
            report.contains(
                "claude-code / ambiguous-child: ambiguous (more than one confirmed \
                 predecessor; continues neither)"
            ),
            "{report}"
        );
        assert!(
            report.contains(
                "claude-code / rooted: rooted here (its named predecessor's file is gone)"
            ),
            "{report}"
        );
        // The ordinary fold names neither `head` nor `ancestor`: neither is branched, ambiguous,
        // or rooted-here, so it earns no row among the notable verdicts — only the summary counts
        // it.
        assert!(!report.contains("claude-code / head:"), "{report}");
        assert!(!report.contains("claude-code / ancestor:"), "{report}");
    }

    #[test]
    fn the_lineage_fold_count_speaks_plain_words_but_keeps_the_group_residue() {
        // `ADR-0015`'s honest negative: "Group" is the thirteenth Wave-A rename residue site and
        // stays "Group" in *both* vocabularies — fixing the rename is a separate, named change,
        // not a lexicon-table edit. Everything else in the sentence (`Card` -> `row`, `Session`
        // -> `session`, `Superseded` -> `superseded`) does translate.
        let mut tick = tick_with_lineage_facts();
        tick.config.theme.mode = agentlemancer_ui::ThemeMode::Plain;

        let report = render(&tick, None, true);

        assert!(
            report.contains(
                "0 row(s) actually folded behind a head this tick (an ancestor that is alive, \
                 hidden, or in another folder keeps its own row)"
            ),
            "{report}"
        );
        assert!(!report.contains("Card row(s)"), "{report}");
        assert!(
            report.contains(
                "claude-code / branched-anc: branched (more than one session confirmed as \
                 continuing it; superseded, folded behind neither)"
            ),
            "{report}"
        );
    }

    #[test]
    fn a_tick_with_no_lineage_facts_says_so_rather_than_printing_nothing() {
        let tick = base_tick();

        let report = render(&tick, None, true);

        assert!(
            report.contains(
                "0 session(s) with lineage facts, 0 superseded, 0 ancestor(s) in a resolved line"
            ),
            "{report}"
        );
        assert!(
            report.contains("(no branched, ambiguous, or rooted-here verdicts)"),
            "{report}"
        );
    }

    #[test]
    fn a_realm_with_nothing_banished_says_so() {
        // `ADR-0009`'s 2026-08-10 addendum: the realm row is read from this same tick's own
        // pane observations, nothing remembered.
        let mut tick = base_tick();
        tick.snapshot.panes = vec![observed_pane(5, "ttys004")];

        let report = render(&tick, None, true);

        assert!(
            report.contains("realm:            nothing banished"),
            "{report}"
        );
    }

    #[test]
    fn a_realm_with_banished_panes_counts_them_and_their_windows() {
        let mut tick = base_tick();
        tick.snapshot.panes = vec![
            observed_pane(5, "ttys004"),
            agentlemancer_core::ports::PaneObservation {
                is_active: false,
                window: agentlemancer_core::domain::WindowId::new(4),
                workspace: agentlemancer_core::ports::SHADOWREALM_WORKSPACE.to_owned(),
                ..observed_pane(9, "ttys009")
            },
            agentlemancer_core::ports::PaneObservation {
                is_active: false,
                window: agentlemancer_core::domain::WindowId::new(4),
                workspace: agentlemancer_core::ports::SHADOWREALM_WORKSPACE.to_owned(),
                ..observed_pane(11, "ttys011")
            },
        ];

        let report = render(&tick, None, true);

        assert!(
            report.contains("realm:            2 panes across 1 window"),
            "{report}"
        );
    }

    #[test]
    fn a_confirmed_portal_reports_the_same_pane_remembered_and_validated_with_no_gone_notice() {
        // `ADR-0007`: doctor runs the same `validate_portal` the sidebar runs, against its own
        // tick's own pane list — a witness that still matches earns an unremarkable report.
        let mut tick = base_tick();
        tick.config.arrivals.mode = ArrivalMode::Portal;
        let designated = agentlemancer_core::domain::PaneId::new(5);
        tick.portal = crate::sidecar::Portal {
            pane: Some(designated),
            witness: Some(crate::sidecar::PortalWitness {
                tty: Some(agentlemancer_core::ports::TtyName::new(
                    "ttys004".to_owned(),
                )),
                cwd: None,
            }),
        };
        tick.snapshot.panes = vec![observed_pane(5, "ttys004")];
        tick.portal_validated =
            validate_portal(&tick.portal, &tick.snapshot.panes, tick.snapshot.tick);

        let report = render(&tick, None, true);

        assert!(
            report.contains("portal:           remembered pane 5"),
            "{report}"
        );
        assert!(
            report.contains("portal:           validated  pane 5"),
            "{report}"
        );
        assert!(
            !report.contains("Portal gone"),
            "a confirmed witness has nothing to say: {report}"
        );
    }

    #[test]
    fn a_portal_whose_witness_failed_is_validated_as_gone_even_though_the_sidecar_still_remembers_it()
     {
        // The exact incident `ADR-0007` was written from: the sidecar still names pane 29 (or
        // whatever it was), but this tick's own pane list disagrees with the witness — doctor
        // must never print the remembered value as if it were current truth.
        let mut tick = base_tick();
        tick.config.arrivals.mode = ArrivalMode::Portal;
        let designated = agentlemancer_core::domain::PaneId::new(29);
        tick.portal = crate::sidecar::Portal {
            pane: Some(designated),
            witness: Some(crate::sidecar::PortalWitness {
                tty: Some(agentlemancer_core::ports::TtyName::new(
                    "ttys004".to_owned(),
                )),
                cwd: None,
            }),
        };
        // This tick's own pane list: no pane 29 at all.
        tick.snapshot.panes = Vec::new();
        tick.portal_validated =
            validate_portal(&tick.portal, &tick.snapshot.panes, tick.snapshot.tick);

        let report = render(&tick, None, true);

        assert!(
            report.contains("portal:           remembered pane 29"),
            "the raw sidecar value is still shown, honestly labelled: {report}"
        );
        assert!(
            report.contains("portal:           validated  none designated"),
            "the validated row must never repeat the stale claim: {report}"
        );
        assert!(
            report.contains("no pane 29 in this tick's pane list"),
            "the same Portal-gone notice the sidebar would show: {report}"
        );
    }

    #[test]
    fn portal_mode_with_nothing_designated_at_all_names_the_remedy() {
        let mut tick = base_tick();
        tick.config.arrivals.mode = ArrivalMode::Portal;

        let report = render(&tick, None, true);

        assert!(
            report.contains(
                crate::execute::no_portal_designated_notice(
                    agentlemancer_core::lexicon::Words::Necromancer
                )
                .detail
                .as_str()
            ),
            "{report}"
        );
    }

    #[test]
    fn append_right_mode_says_nothing_about_the_portal_even_when_the_witness_failed() {
        // Nothing rotates through the Portal under `append-right`, so a stale witness is not this
        // report's business here either — mirrors `portal::portal_gone_notice`'s own guard.
        let mut tick = base_tick();
        tick.config.arrivals.mode = ArrivalMode::AppendRight;
        tick.portal = crate::sidecar::Portal {
            pane: Some(agentlemancer_core::domain::PaneId::new(5)),
            witness: None,
        };
        tick.portal_validated =
            validate_portal(&tick.portal, &tick.snapshot.panes, tick.snapshot.tick);

        let report = render(&tick, None, true);

        assert!(
            !report.contains("Portal gone"),
            "append-right is not this notice's business: {report}"
        );
        assert!(
            !report.contains(
                crate::execute::no_portal_designated_notice(
                    agentlemancer_core::lexicon::Words::Necromancer
                )
                .detail
                .as_str()
            ),
            "append-right never asks for a Portal to be designated: {report}"
        );
    }

    #[test]
    fn an_absent_note_prints_bare_never_quoted_like_a_literal_note_of_the_same_word() {
        let mut tick = base_tick();
        tick.event_files.push(SessionEvents {
            label: "claude-code".to_owned(),
            session: SessionId::new("s1".to_owned()),
            card: Some(claude("s1")),
            path: PathBuf::from("/data/events/claude-code-s1.jsonl"),
            line_count: 2,
            newest_generation: 0,
            events: listed(vec![
                (1, wire_event("Notification", ago(60_000), None)),
                (2, wire_event("Notification", ago(30_000), Some("none"))),
            ]),
            newest: Some(1),
        });

        let report = render(&tick, None, true);

        assert!(
            report.contains("note=none "),
            "absence must render bare, unquoted: {report}"
        );
        assert!(
            report.contains("note=\"none\" "),
            "a literal note reading `none` must stay quoted, distinguishable from absence: \
             {report}"
        );
    }

    #[test]
    fn a_fresh_and_a_stale_event_are_annotated_differently() {
        let mut tick = base_tick();
        tick.event_files.push(SessionEvents {
            label: "claude-code".to_owned(),
            session: SessionId::new("s1".to_owned()),
            card: Some(claude("s1")),
            path: PathBuf::from("/data/events/claude-code-s1.jsonl"),
            line_count: 2,
            newest_generation: 0,
            events: listed(vec![
                (1, wire_event("Notification", ago(60_000), None)), // 1 min ago: fresh
                (
                    2,
                    wire_event("Notification", ago(60 * 60_000), None), // 1 hour ago: stale for attention
                ),
            ]),
            newest: Some(1),
        });

        let report = render(&tick, None, true);

        assert!(report.contains("attn=FRESH"), "{report}");
        assert!(report.contains("attn=STALE"), "{report}");
    }

    /// The dialog, from the capture itself — the same bytes `agentlemancer_core::screen` matches on.
    const DIALOG: &str =
        include_str!("../../../docs/captures/2026-08-11-claude-permission-dialog.txt");

    /// A Card as `reconcile` renders one, with just enough on it for the Engine section.
    fn screen_card(state: agentlemancer_core::domain::CardState, pane: Option<u64>) -> Card {
        Card {
            id: claude("s1"),
            state,
            reason: StateReason::NeverSignalled,
            cause: None,
            pane: pane.map(|pane| {
                agentlemancer_core::domain::VerifiedPane::for_test(
                    PaneId::new(pane),
                    TickId::new(1),
                )
            }),
            agent: None,
            title: String::new(),
            folder: PathBuf::from("/home/u/proj"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        }
    }

    /// The rule the shipped manifest picks over `screen` under `title`, and that rule's id.
    fn shipped_pick(
        title: Option<&str>,
        screen: &str,
    ) -> (agentlemancer_core::rules::RuleMatch, String) {
        let manifest = crate::rules::shared_manifest();
        let Some(matched) = manifest
            .rules
            .evaluate(&agentlemancer_core::rules::PaneSurface {
                title,
                screen: Some(screen),
            })
        else {
            panic!("the shipped manifest picks a rule for this fixture screen")
        };
        let Some(rule) = manifest.rules.rule(matched.rule) else {
            panic!("a selected index names a rule")
        };
        (matched, rule.id.clone())
    }

    /// The `== Engine ==` section of a rendered report, heading excluded.
    fn engine_section(report: &str) -> Vec<&str> {
        report
            .lines()
            .skip_while(|line| *line != "== Engine ==")
            .skip(1)
            .take_while(|line| !line.starts_with("=="))
            .collect()
    }

    // Renamed from `the_screen_section_reports_what_was_read_in_the_corroborators_own_words`
    // (Q16 seq 1 / task 10): `== Screen ==` and its quoted anchors are retired; the same facts —
    // which pane was read, that the engine's finding there is Waiting, and that it is stated in this
    // build's own words (a manifest rule id), never the screen's — now live in `== Engine ==`.
    #[test]
    fn the_engine_section_names_the_rule_that_read_the_screen_and_what_the_card_reads() {
        let mut tick = base_tick();
        let card = screen_card(agentlemancer_core::domain::CardState::Unknown, Some(5));
        tick.screen_plan = agentlemancer_core::screen::plan_probes(
            &Derived {
                tick: TickId::new(1),
                crypts: Vec::new(),
                cards: vec![card.clone()],
                hidden_crypts: Vec::new(),
            },
            None,
            agentlemancer_core::screen::SCREEN_PROBES_PER_TICK,
        );
        tick.reconciled.derived.cards = vec![Card {
            state: agentlemancer_core::domain::CardState::Waiting,
            reason: StateReason::ScreenCorroborated,
            ..card
        }];
        tick.screens_read
            .screens
            .push(agentlemancer_core::screen::ScreenObservation {
                pane: PaneId::new(5),
                at: NOW,
                text: DIALOG.to_owned(),
            });
        let (_matched, id) = shipped_pick(None, DIALOG);

        let report = render(&tick, None, true);

        assert!(report.contains("== Engine =="), "{report}");
        let row = engine_section(&report)
            .into_iter()
            .find(|line| line.contains("claude-code / s1 pane 5:"))
            .unwrap_or_default();
        assert!(
            row.contains(&format!("rule `{id}` picked over its screen")),
            "{report}"
        );
        assert!(row.contains("candidate BLOCKED (Waiting)"), "{report}");
        assert!(
            row.contains("; applied: Rule Tl's BLOCKED transform lifted"),
            "{report}"
        );
        assert!(
            row.contains("the Card reads Waiting (ScreenCorroborated)"),
            "{report}"
        );
        // In this build's own words: a rule id compiled out of the manifest, never a byte read off
        // the pane.
        assert!(!report.contains("Do you want to proceed"), "{report}");
    }

    #[test]
    fn a_screen_that_matched_nothing_speaks_plain_words() {
        let mut tick = base_tick();
        tick.config.theme.mode = agentlemancer_ui::ThemeMode::Plain;
        let card = screen_card(agentlemancer_core::domain::CardState::Unknown, Some(5));
        tick.screen_plan = agentlemancer_core::screen::plan_probes(
            &Derived {
                tick: TickId::new(1),
                crypts: Vec::new(),
                cards: vec![card],
                hidden_crypts: Vec::new(),
            },
            None,
            agentlemancer_core::screen::SCREEN_PROBES_PER_TICK,
        );
        tick.screens_read
            .screens
            .push(agentlemancer_core::screen::ScreenObservation {
                pane: PaneId::new(5),
                at: NOW,
                text: "an ordinary shell prompt, nothing that matches any anchor".to_owned(),
            });

        let report = render(&tick, None, true);

        // Q16 seq 1 / task 10: the row moved from the retired `== Screen ==` to `== Engine ==`,
        // whose no-match wording names the engine ("no rule matched") instead of the retired
        // recognizer ("matched nothing"); the plain-lexicon noun is the fact this test pins.
        assert!(
            report.contains(
                "no rule matched — which says nothing either way; the row \
                              keeps the state its other signals derived"
            ),
            "{report}"
        );
        assert!(!report.contains("the Card keeps"), "{report}");
    }

    // Renamed from `the_screen_section_says_why_a_pane_was_not_read` (Q16 seq 1 / task 10: there is
    // no Screen section). Its Busy fixture is migrated by Q18 seq 2: a Busy Claude Card with a
    // verified pane is now probe-eligible, so the decline reason is pinned on a genuinely declined
    // Idle Card, and the Busy Card is asserted planned instead.
    #[test]
    fn the_engine_section_says_why_a_pane_was_not_read() {
        let mut tick = base_tick();
        tick.screen_plan = agentlemancer_core::screen::plan_probes(
            &Derived {
                tick: TickId::new(1),
                crypts: Vec::new(),
                cards: vec![
                    screen_card(agentlemancer_core::domain::CardState::Idle, Some(5)),
                    Card {
                        id: claude("s2"),
                        ..screen_card(agentlemancer_core::domain::CardState::Busy, Some(6))
                    },
                ],
                hidden_crypts: Vec::new(),
            },
            None,
            agentlemancer_core::screen::SCREEN_PROBES_PER_TICK,
        );

        let report = render(&tick, None, true);
        let engine = engine_section(&report);

        assert!(
            engine.iter().any(|line| line.contains("claude-code / s1:")
                && line.contains("not probed: it reads Idle already")
                && line.contains("an Unknown or a Busy Card")),
            "{report}"
        );
        assert!(
            engine
                .iter()
                .any(|line| line.contains("claude-code / s2 pane 6:")
                    && line.contains("planned, but no reading came back")),
            "the Busy Claude Card is planned, not declined (Q18 seq 2): {report}"
        );
        assert!(!report.contains("reads Busy already"), "{report}");
    }

    #[test]
    fn the_report_carries_one_engine_section_and_no_screen_section() {
        // Task 10 / Q16 seq 1: `== Engine ==` replaces `== Screen ==`, and the probe census —
        // cap, budget, validity — moves with it.
        let report = render(&base_tick(), None, true);

        assert!(!report.contains("== Screen =="), "{report}");
        assert_eq!(
            report.matches("== Engine ==").count(),
            1,
            "exactly one Engine section: {report}"
        );
        assert!(
            engine_section(&report)
                .iter()
                .any(|line| line.contains("probes: cap 4 pane(s) per tick")),
            "{report}"
        );
    }

    #[test]
    fn an_engine_row_reports_the_reconciled_state_never_a_rejected_candidate() {
        // A fresh hook-reported Busy (Rule Tl's IDLE gate wants 30 s of silence) whose pane rests
        // at an idle prompt, and a Busy whose pane shows a permission dialog (BLOCKED lifts only an
        // Unknown): the engine picks IDLE and BLOCKED, Rule Tl applies neither, both Cards stay
        // Busy — and the Engine rows must say exactly that.
        let title = "✳ go";
        let prompt = "\n❯ \n";
        let (idle_pick, idle_id) = shipped_pick(Some(title), prompt);
        assert_eq!(
            idle_pick.outcome,
            agentlemancer_core::rules::RuleOutcome::Idle,
            "fixture: the shipped manifest reads a resting prompt as IDLE"
        );
        let (blocked_pick, blocked_id) = shipped_pick(Some(title), DIALOG);
        assert_eq!(
            blocked_pick.outcome,
            agentlemancer_core::rules::RuleOutcome::Blocked,
            "fixture: the shipped manifest reads the captured dialog as BLOCKED"
        );

        let mut tick = base_tick();
        let busy = |session: &str, pane: u64| Card {
            id: claude(session),
            reason: StateReason::SignalsAgree,
            ..screen_card(agentlemancer_core::domain::CardState::Busy, Some(pane))
        };
        let cards = vec![busy("s1", 5), busy("s2", 6)];
        tick.screen_plan = agentlemancer_core::screen::plan_probes(
            &Derived {
                tick: TickId::new(1),
                crypts: Vec::new(),
                cards: cards.clone(),
                hidden_crypts: Vec::new(),
            },
            None,
            agentlemancer_core::screen::SCREEN_PROBES_PER_TICK,
        );
        tick.reconciled.derived.cards = cards;
        tick.snapshot.panes = vec![
            agentlemancer_core::ports::PaneObservation {
                pane_title: Some(title.to_owned()),
                ..observed_pane(5, "ttys005")
            },
            agentlemancer_core::ports::PaneObservation {
                pane_title: Some(title.to_owned()),
                ..observed_pane(6, "ttys006")
            },
        ];
        for (pane, text) in [(5, prompt), (6, DIALOG)] {
            tick.screens_read
                .screens
                .push(agentlemancer_core::screen::ScreenObservation {
                    pane: PaneId::new(pane),
                    at: NOW,
                    text: text.to_owned(),
                });
        }

        let report = render(&tick, None, true);
        let engine = engine_section(&report);
        let row = |label: &str| {
            engine
                .iter()
                .find(|line| line.contains(label))
                .copied()
                .unwrap_or_default()
        };

        let idle_row = row("claude-code / s1 pane 5:");
        assert!(idle_row.contains(&format!("rule `{idle_id}`")), "{report}");
        assert!(idle_row.contains("candidate IDLE (Idle)"), "{report}");
        assert!(idle_row.contains("not applied"), "{report}");
        assert!(
            idle_row.contains("the Card reads Busy (SignalsAgree)"),
            "{report}"
        );
        let blocked_row = row("claude-code / s2 pane 6:");
        assert!(
            blocked_row.contains(&format!("rule `{blocked_id}`")),
            "{report}"
        );
        assert!(
            blocked_row.contains("candidate BLOCKED (Waiting)"),
            "{report}"
        );
        assert!(blocked_row.contains("not applied"), "{report}");
        assert!(
            blocked_row.contains("the Card reads Busy (SignalsAgree)"),
            "{report}"
        );
        for claim in ["the Card reads Idle", "the Card reads Waiting"] {
            assert!(
                !engine.iter().any(|line| line.contains(claim)),
                "a rejected candidate is never presented as the Card's state: {report}"
            );
        }
    }

    #[test]
    fn a_foreign_session_id_or_mux_error_cannot_forge_an_engine_row() {
        // ADR-0026: a session id and a mux error are other programs' text, minted inert at the
        // interpolation, so a newline inside either cannot start a line of its own.
        let mut tick = base_tick();
        let hostile = |session: &str, pane: Option<u64>| Card {
            id: claude(session),
            ..screen_card(agentlemancer_core::domain::CardState::Unknown, pane)
        };
        tick.screen_plan = agentlemancer_core::screen::plan_probes(
            &Derived {
                tick: TickId::new(1),
                crypts: Vec::new(),
                cards: vec![
                    hostile("sid\nFORGED-PROBE-ROW pane 1: read", Some(5)),
                    hostile("sid\nFORGED-DECLINED-ROW: not probed", None),
                ],
                hidden_crypts: Vec::new(),
            },
            None,
            agentlemancer_core::screen::SCREEN_PROBES_PER_TICK,
        );
        tick.screens_read
            .failures
            .push(crate::gather::ScreenProbeFailure {
                card: claude("sid\nFORGED-PROBE-ROW pane 1: read"),
                pane: PaneId::new(5),
                error: "no such pane\nFORGED-ERROR-ROW".to_owned(),
            });

        let report = render(&tick, None, true);

        assert!(
            !report
                .lines()
                .any(|line| line.trim_start().starts_with("FORGED")),
            "{report}"
        );
        let engine = engine_section(&report).join("\n");
        for forged in [
            "sid<U+000A>FORGED-PROBE-ROW",
            "sid<U+000A>FORGED-DECLINED-ROW",
            "no such pane<U+000A>FORGED-ERROR-ROW",
        ] {
            assert!(engine.contains(forged), "{forged}: {report}");
        }
    }

    #[test]
    fn a_failed_focus_call_prints_the_muxs_own_words_minted_inert() {
        let mut tick = base_tick();
        tick.snapshot.focus = agentlemancer_core::ports::FocusReading::Unreachable;
        tick.focus_crossing = crate::gather::FocusCrossing {
            millis: 3,
            error: Some("FOCUS-ERROR-DETAIL\nFORGED-FOCUS-ROW".to_owned()),
        };

        let report = render(&tick, None, true);
        let focus: Vec<&str> = report
            .lines()
            .skip_while(|line| *line != "== Focus (list-clients) ==")
            .skip(1)
            .take_while(|line| !line.starts_with("=="))
            .collect();

        assert!(
            focus
                .iter()
                .any(|line| line.contains("reading: Unreachable")),
            "{report}"
        );
        assert!(
            focus
                .iter()
                .any(|line| line.contains("FOCUS-ERROR-DETAIL<U+000A>FORGED-FOCUS-ROW")),
            "{report}"
        );
        assert!(
            !report
                .lines()
                .any(|line| line.trim_start().starts_with("FORGED")),
            "{report}"
        );
        assert!(
            report.contains("wezterm cli list-clients: 3 ms"),
            "{report}"
        );
    }

    #[test]
    fn a_pane_that_could_not_be_read_says_so_and_says_nothing_was_concluded() {
        let mut tick = base_tick();
        let card = screen_card(agentlemancer_core::domain::CardState::Unknown, Some(5));
        tick.screen_plan = agentlemancer_core::screen::plan_probes(
            &Derived {
                tick: TickId::new(1),
                crypts: Vec::new(),
                cards: vec![card],
                hidden_crypts: Vec::new(),
            },
            None,
            agentlemancer_core::screen::SCREEN_PROBES_PER_TICK,
        );
        tick.screens_read
            .failures
            .push(crate::gather::ScreenProbeFailure {
                card: claude("s1"),
                pane: PaneId::new(5),
                error: "`wezterm [\"cli\", \"get-text\"]` failed: no such pane".to_owned(),
            });

        let report = render(&tick, None, true);

        assert!(report.contains("not read (`wezterm"), "{report}");
        assert!(report.contains("nothing was concluded from it"), "{report}");
    }

    #[test]
    fn explain_event_lines_name_the_reporters_pid_when_the_line_carries_one() {
        // ADR-0039, E2: a reorder by pid is visible when diagnosing one. A line
        // without a pid reads exactly as before.
        let mut tick = base_tick();
        tick.event_files.push(SessionEvents {
            label: "omp".to_owned(),
            session: SessionId::new("s1".to_owned()),
            card: Some(claude("s1")),
            path: PathBuf::from("/data/events/omp-s1.jsonl"),
            line_count: 2,
            newest_generation: 0,
            events: listed(vec![
                (
                    1,
                    HookEventV1 {
                        pid: Some(3_496_141),
                        ..wire_event("tool_execution_start", ago(1_000), None)
                    },
                ),
                (2, wire_event("tool_execution_end", ago(500), None)),
            ]),
            newest: Some(1),
        });

        let explained = render(&tick, Some("s1"), true);
        let lines: Vec<&str> = explained
            .lines()
            .filter(|line| line.trim_start().starts_with("line "))
            .collect();
        match lines.as_slice() {
            [stamped, unstamped] => {
                assert!(stamped.ends_with(" pid 3496141"), "{stamped}");
                assert!(!unstamped.contains("pid"), "{unstamped}");
            }
            other => panic!("two event lines, got {other:?} in {explained}"),
        }
    }

    #[test]
    fn explain_expands_every_event_and_spells_out_the_freshness_verdict() {
        let mut tick = base_tick();
        tick.event_files.push(SessionEvents {
            label: "claude-code".to_owned(),
            session: SessionId::new("s1".to_owned()),
            card: Some(claude("s1")),
            path: PathBuf::from("/data/events/claude-code-s1.jsonl"),
            line_count: 6,
            newest_generation: 0,
            events: listed(
                (1..=6)
                    .map(|line| (line, wire_event("SessionStart", ago(1_000), None)))
                    .collect(),
            ),
            newest: Some(5),
        });
        tick.reconciled.derived.cards.push(Card {
            id: claude("s1"),
            state: agentlemancer_core::domain::CardState::Unknown,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: String::new(),
            folder: PathBuf::from("/home/u/proj"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });

        let default_report = render(&tick, None, true);
        let explained = render(&tick, Some("s1"), true);

        assert_eq!(
            default_report.matches("line ").count(),
            5,
            "the unfiltered report shows only the last five"
        );
        assert_eq!(
            explained.matches("line ").count(),
            6,
            "--explain shows every event for the matching session"
        );
        assert!(
            explained.contains("state signal validity"),
            "the spelled-out verdict names its window: {explained}"
        );
    }

    #[test]
    fn a_known_card_with_no_event_file_is_reported_as_an_honest_absence() {
        let mut tick = base_tick();
        tick.reconciled.derived.cards.push(Card {
            id: claude("s-no-events"),
            state: agentlemancer_core::domain::CardState::Unknown,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: String::new(),
            folder: PathBuf::from("/home/u/proj"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });

        let report = render(&tick, None, true);

        assert!(
            report.contains("no event file for this session"),
            "{report}"
        );
    }

    #[test]
    fn an_unknown_explain_prefix_lists_the_known_ids_and_never_panics() {
        let mut tick = base_tick();
        tick.reconciled.derived.cards.push(Card {
            id: claude("real-session"),
            state: agentlemancer_core::domain::CardState::Unknown,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: String::new(),
            folder: PathBuf::from("/home/u/proj"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });

        let report = render(&tick, Some("nope-not-here"), true);

        assert!(report.contains("== Explain =="), "{report}");
        assert!(report.contains("real-session"), "{report}");
        assert!(
            !report.contains("== Derived"),
            "sections 4-7 are replaced, not appended"
        );
    }

    #[test]
    fn known_session_ids_gathers_from_every_source() {
        let mut tick = base_tick();
        tick.reconciled.derived.cards.push(Card {
            id: claude("from-derived"),
            state: agentlemancer_core::domain::CardState::Unknown,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: String::new(),
            folder: PathBuf::from("/w"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });
        tick.tracking = TrackingState::from_parts(TrackingStateParts {
            tracked: BTreeSet::from([claude("from-tracking")]),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: Vec::new(),
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::new(),
            lineage_expanded: std::collections::BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        });

        let ids = known_session_ids(&tick);

        assert!(ids.contains("from-derived"));
        assert!(ids.contains("from-tracking"));
    }

    #[test]
    fn a_verified_pane_and_a_group_are_reported_in_the_derived_section() {
        let mut tick = base_tick();
        tick.reconciled.derived.crypts.push(Crypt {
            id: CryptId::new(PathBuf::from("/w")),
            title: "proj".to_owned(),
            cards: vec![claude("s1")],
            kind: agentlemancer_core::domain::CryptKind::Folder,
            hidden: false,
            chambers: Vec::new(),
        });
        tick.reconciled.derived.cards.push(Card {
            id: claude("s1"),
            state: agentlemancer_core::domain::CardState::Idle,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: Some(VerifiedPane::for_test(PaneId::new(3), TickId::new(1))),
            agent: None,
            title: "hello".to_owned(),
            folder: PathBuf::from("/w"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });

        let report = render(&tick, None, true);

        assert!(report.contains("group=proj"), "{report}");
        assert!(report.contains("pane 3"), "{report}");
        assert!(
            !report.contains("pane-link=STALE — verified"),
            "no event file at all is not evidence of a stale link: {report}"
        );
    }

    #[test]
    fn the_derived_section_spells_out_the_state_reason_in_full_and_says_when_a_card_is_detached() {
        // `render.rs`'s Card abbreviates `StateReason` to a few words on its own second line
        // (`theme::reason_label`); `gentle doctor` prints the whole enum, so the finding beneath the
        // abbreviation is never lost (ADR-0006). Both the default report and `--explain` call
        // the same `render_derived`, so this covers both without needing two tests.
        let mut tick = base_tick();
        tick.reconciled.derived.crypts.push(Crypt {
            id: CryptId::new(PathBuf::from("/w")),
            title: "proj".to_owned(),
            cards: vec![claude("s1")],
            kind: agentlemancer_core::domain::CryptKind::Folder,
            hidden: false,
            chambers: Vec::new(),
        });
        tick.reconciled.derived.cards.push(Card {
            id: claude("s1"),
            state: agentlemancer_core::domain::CardState::Unknown,
            reason: StateReason::NoSignal { millis: 46_800_000 },
            cause: None,
            pane: None,
            agent: None,
            title: "hello".to_owned(),
            folder: PathBuf::from("/w"),
            worktree: None,
            shadowrealm: false,
            detached: true,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });

        let default_report = render(&tick, None, true);
        assert!(
            default_report.contains("reason=NoSignal { millis: 46800000 }"),
            "the default report prints the whole enum, not the Card's abbreviated label: \
             {default_report}"
        );
        assert!(
            default_report.contains("detached: alive with no terminal of its own"),
            "{default_report}"
        );

        let explained = render(&tick, Some("s1"), true);
        assert!(
            explained.contains("reason=NoSignal { millis: 46800000 }"),
            "--explain narrows the sections, but the reason is still spelled out in full: \
             {explained}"
        );
    }

    #[test]
    fn a_banished_card_says_so_in_the_derived_section_beside_its_state() {
        // The report a user brings to "where did my agent go?" must be able to answer it: the
        // Shadowrealm badge is a `Card` field of its own, carried by neither `state` nor
        // `reason`, so it gets its own line exactly as `detached` and `contested` do.
        let mut tick = base_tick();
        tick.reconciled.derived.crypts.push(Crypt {
            id: CryptId::new(PathBuf::from("/w")),
            title: "proj".to_owned(),
            cards: vec![claude("s1")],
            kind: agentlemancer_core::domain::CryptKind::Folder,
            hidden: false,
            chambers: Vec::new(),
        });
        tick.reconciled.derived.cards.push(Card {
            id: claude("s1"),
            state: agentlemancer_core::domain::CardState::Idle,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: Some(VerifiedPane::for_test(PaneId::new(23), TickId::new(1))),
            agent: None,
            title: "hello".to_owned(),
            folder: PathBuf::from("/w"),
            worktree: None,
            shadowrealm: true,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });

        let report = render(&tick, None, true);

        assert!(
            report.contains("shadowrealm: its pane is parked in the Shadowrealm workspace"),
            "{report}"
        );
        assert!(
            report.contains("state=Idle") && report.contains("pane=pane 23"),
            "a badge beside the state and the pane, never instead of either: {report}"
        );
    }

    #[test]
    fn a_banished_card_speaks_plain_words_and_an_empty_derived_section_reads_no_rows() {
        let mut tick = base_tick();
        tick.config.theme.mode = agentlemancer_ui::ThemeMode::Plain;

        // Nothing derived yet: the empty-list line is `Term::Card`'s plain word, not "Cards".
        assert!(
            render(&tick, None, true).contains("(no rows)"),
            "{}",
            render(&tick, None, true)
        );

        tick.reconciled.derived.crypts.push(Crypt {
            id: CryptId::new(PathBuf::from("/w")),
            title: "proj".to_owned(),
            cards: vec![claude("s1")],
            kind: agentlemancer_core::domain::CryptKind::Folder,
            hidden: false,
            chambers: Vec::new(),
        });
        tick.reconciled.derived.cards.push(Card {
            id: claude("s1"),
            state: agentlemancer_core::domain::CardState::Idle,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: Some(VerifiedPane::for_test(PaneId::new(23), TickId::new(1))),
            agent: None,
            title: "hello".to_owned(),
            folder: PathBuf::from("/w"),
            worktree: None,
            shadowrealm: true,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });

        let report = render(&tick, None, true);

        assert!(
            report.contains("shadowrealm: its pane is parked, out of sight"),
            "{report}"
        );
        assert!(!report.contains("(no rows)"), "{report}");
        assert!(!report.contains("(no Cards)"), "{report}");
    }

    #[test]
    fn a_contested_card_names_its_panes_in_the_derived_section() {
        // `card.state`/`card.reason`'s own `{:?}` prints above never carry this field — it is
        // its own line, the same way `detached`/the worktree badge get their own, so a reader
        // never has to guess that `contested` is even non-empty (CONTEXT.md "Contested").
        let mut tick = base_tick();
        tick.reconciled.derived.crypts.push(Crypt {
            id: CryptId::new(PathBuf::from("/w")),
            title: "proj".to_owned(),
            cards: vec![claude("s1")],
            kind: agentlemancer_core::domain::CryptKind::Folder,
            hidden: false,
            chambers: Vec::new(),
        });
        tick.reconciled.derived.cards.push(Card {
            id: claude("s1"),
            state: agentlemancer_core::domain::CardState::Waiting,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: "hello".to_owned(),
            folder: PathBuf::from("/w"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: Some(Contested {
                first: PaneId::new(3),
                second: PaneId::new(7),
                rest: Vec::new(),
            }),
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });

        let report = render(&tick, None, true);

        assert!(report.contains("contested: panes 3, 7"), "{report}");
    }

    #[test]
    fn a_pane_verified_despite_a_stale_hook_link_says_so() {
        // A card can now show `pane-link=stale` on its own newest event yet still carry a
        // verified pane this tick (Rule V's stale-link revalidation, or the agreement clause
        // minting on two links that are both old). Doctor cannot read *which* — that mechanism
        // is `agentlemancer-core`'s own `pub(crate)` bookkeeping — but it can and must say the two
        // facts it does know: the link was stale, and the pane was verified anyway.
        let mut tick = base_tick();
        tick.event_files.push(SessionEvents {
            label: "claude-code".to_owned(),
            session: SessionId::new("s1".to_owned()),
            card: Some(claude("s1")),
            path: PathBuf::from("/data/events/claude-code-s1.jsonl"),
            line_count: 1,
            newest_generation: 0,
            events: listed(vec![(
                1,
                HookEventV1 {
                    pane: Some(PaneId::new(3)),
                    ..wire_event("Stop", ago(PANE_LINK_VALIDITY_MILLIS + 1), None)
                },
            )]),
            newest: Some(0),
        });
        tick.reconciled.derived.cards.push(Card {
            id: claude("s1"),
            state: agentlemancer_core::domain::CardState::Idle,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: Some(VerifiedPane::for_test(PaneId::new(3), TickId::new(1))),
            agent: None,
            title: "hello".to_owned(),
            folder: PathBuf::from("/w"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });

        let report = render(&tick, None, true);

        assert!(
            report.contains(
                "pane 3 (verified tick 1; note: this card's own newest hook-claimed link to \
                 it is pane-link=STALE"
            ),
            "{report}"
        );
    }

    #[test]
    fn a_fresh_hook_link_earns_no_stale_note_even_on_a_verified_pane() {
        let mut tick = base_tick();
        tick.event_files.push(SessionEvents {
            label: "claude-code".to_owned(),
            session: SessionId::new("s1".to_owned()),
            card: Some(claude("s1")),
            path: PathBuf::from("/data/events/claude-code-s1.jsonl"),
            line_count: 1,
            newest_generation: 0,
            events: listed(vec![(
                1,
                HookEventV1 {
                    pane: Some(PaneId::new(3)),
                    ..wire_event("Stop", ago(1_000), None)
                },
            )]),
            newest: Some(0),
        });
        tick.reconciled.derived.cards.push(Card {
            id: claude("s1"),
            state: agentlemancer_core::domain::CardState::Idle,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: Some(VerifiedPane::for_test(PaneId::new(3), TickId::new(1))),
            agent: None,
            title: "hello".to_owned(),
            folder: PathBuf::from("/w"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });

        let report = render(&tick, None, true);

        assert!(
            !report.contains("pane-link=STALE — verified"),
            "a fresh link earns no annotation: {report}"
        );
    }

    /// ADR-0039 in the stale-link note: inside one omp spawn run a fresh pid-102 line followed
    /// physically by a stale pid-101 line (901 ms apart, across the pane-link freshness
    /// boundary) has the fresh line as its newest — so no STALE note. Without pids the
    /// physically last, stale line is the newest and the note stands. Grouped by the production
    /// `group_event_files` from a real read, so the order key is the one the event log computed.
    #[test]
    fn the_stale_link_note_reads_the_newest_event_by_the_order_key() {
        let card_id = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("s1".to_owned()),
        };
        let report_for = |pids: [Option<u32>; 2]| {
            let dir = match tempfile::TempDir::new() {
                Ok(dir) => dir,
                Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
            };
            let log = match super::EventLog::open(dir.path().join("events")) {
                Ok(log) => log,
                Err(error) => panic!("the event root must open, got {error:?}"),
            };
            let ages = [
                PANE_LINK_VALIDITY_MILLIS - 450,
                PANE_LINK_VALIDITY_MILLIS + 451,
            ];
            for (pid, age) in pids.into_iter().zip(ages) {
                let appended = log.append(&HookEventV1 {
                    program: "omp".to_owned(),
                    pane: Some(PaneId::new(3)),
                    pid,
                    ..wire_event("tool_execution_end", ago(age), None)
                });
                assert!(appended.is_ok(), "{appended:?}");
            }
            let read = match log.read_all() {
                Ok(read) => read,
                Err(error) => panic!("the event file must be readable, got {error:?}"),
            };
            let mut tick = base_tick();
            tick.event_files = super::group_event_files(&log, &read.events, &read.skipped);
            tick.reconciled.derived.cards.push(Card {
                id: card_id.clone(),
                state: agentlemancer_core::domain::CardState::Busy,
                reason: StateReason::SignalsAgree,
                cause: None,
                pane: Some(VerifiedPane::for_test(PaneId::new(3), TickId::new(1))),
                agent: None,
                title: "hello".to_owned(),
                folder: PathBuf::from("/w"),
                worktree: None,
                shadowrealm: false,
                detached: false,
                contested: None,
                lineage: agentlemancer_core::domain::CardLineage::default(),
            });
            render(&tick, None, true)
        };

        let reordered = report_for([Some(102), Some(101)]);
        assert!(
            !reordered.contains("pane-link=STALE — verified"),
            "the fresh pid-102 line is the run's newest: {reordered}"
        );
        let unstamped = report_for([None, None]);
        assert!(
            unstamped.contains("pane-link=STALE — verified"),
            "without pids the physically last, stale line is the newest: {unstamped}"
        );
    }

    /// The raw listing is the file as written, `(generation, line)`; only `newest`
    /// follows the delivered order key. An omp spawn run whose second physical line carries the
    /// lower pid is older by the order key — and still listed second, so the inversion the
    /// operator is diagnosing stays visible. Real appends, real grouping, real render.
    #[test]
    fn an_inverted_spawn_run_is_listed_physically_while_newest_follows_the_order_key() {
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let log = match super::EventLog::open(dir.path().join("events")) {
            Ok(log) => log,
            Err(error) => panic!("the event root must open, got {error:?}"),
        };
        let at = ago(1_000);
        for (pid, note) in [(501, "physical-first"), (500, "physical-second")] {
            let appended = log.append(&HookEventV1 {
                program: "omp".to_owned(),
                pid: Some(pid),
                ..wire_event("tool_execution_end", at, Some(note))
            });
            assert!(appended.is_ok(), "{appended:?}");
        }
        let read = match log.read_all() {
            Ok(read) => read,
            Err(error) => panic!("the event file must be readable, got {error:?}"),
        };
        let mut tick = base_tick();
        tick.event_files = super::group_event_files(&log, &read.events, &read.skipped);

        let group = match tick.event_files.as_slice() {
            [group] => group,
            groups => panic!("one Session's file forms one group, got {}", groups.len()),
        };
        assert_eq!(
            group
                .events
                .iter()
                .map(|listed| (listed.line, listed.event.pid))
                .collect::<Vec<_>>(),
            [(1, Some(501)), (2, Some(500))],
            "listed as written"
        );
        assert_eq!(
            group.newest,
            Some(0),
            "by the order key the higher pid, physical line 1, is the newest"
        );

        let explained = render(&tick, Some("s1"), true);
        let lines: Vec<&str> = explained
            .lines()
            .filter(|line| line.trim_start().starts_with("line "))
            .collect();
        match lines.as_slice() {
            [first, second] => {
                assert!(
                    first.trim_start().starts_with("line 1: ")
                        && first.contains("note=\"physical-first\"")
                        && first.ends_with(" pid 501"),
                    "{explained}"
                );
                assert!(
                    second.trim_start().starts_with("line 2: ")
                        && second.contains("note=\"physical-second\"")
                        && second.ends_with(" pid 500"),
                    "{explained}"
                );
            }
            other => panic!("two event lines, got {other:?} in {explained}"),
        }
    }

    /// A real rotated Session — filled through `EventLog::append` past
    /// `EVENT_FILE_MAX_BYTES`, `rotate()`d into generation 0, then two live appends — lists
    /// physically: every archive line before the live ones, the live file's own count, and on a
    /// group spanning generations each line names its generation. Line numbers restart per
    /// generation, so a line-only sort put the archive's high numbers last.
    #[test]
    fn a_rotated_sessions_listing_reads_archive_then_live() {
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let log = match super::EventLog::open(dir.path().join("events")) {
            Ok(log) => log,
            Err(error) => panic!("the event root must open, got {error:?}"),
        };
        let path = log.event_file("claude-code", &SessionId::new("s1".to_owned()));
        let mut archived = 0_u64;
        while std::fs::metadata(&path).map_or(0, |metadata| metadata.len())
            <= agentlemancer_event_log::EVENT_FILE_MAX_BYTES
        {
            let appended = log.append(&wire_event("PostToolUse", ago(60_000), Some("archived")));
            assert!(appended.is_ok(), "{appended:?}");
            archived += 1;
        }
        let rotated = log.rotate();
        assert!(
            rotated
                .as_ref()
                .is_ok_and(|rotated| rotated.len() == 1 && rotated[0].generation == 0),
            "one archive, generation 0: {rotated:?}"
        );
        for note in ["live-1", "live-2"] {
            let appended = log.append(&wire_event("Notification", ago(1_000), Some(note)));
            assert!(appended.is_ok(), "{appended:?}");
        }
        let read = match log.read_all() {
            Ok(read) => read,
            Err(error) => panic!("the event files must be readable, got {error:?}"),
        };
        let mut tick = base_tick();
        tick.event_files = super::group_event_files(&log, &read.events, &read.skipped);

        let group = match tick.event_files.as_slice() {
            [group] => group,
            groups => panic!("one Session's files form one group, got {}", groups.len()),
        };
        let total = usize::try_from(archived + 2).unwrap_or(usize::MAX);
        assert_eq!(group.events.len(), total);
        assert_eq!(
            group.newest,
            Some(total - 1),
            "the second live event is the newest"
        );
        assert_eq!(
            group
                .newest
                .and_then(|index| group.events.get(index))
                .and_then(|listed| listed.event.note.as_deref()),
            Some("live-2")
        );

        let full = render(&tick, None, true);
        assert!(full.contains("  lines: 2 (generation 1)\n"), "{full}");
        let listed: Vec<&str> = full
            .lines()
            .filter(|line| line.starts_with("  line "))
            .collect();
        assert_eq!(
            listed.len(),
            5,
            "the default view shows the last five: {full}"
        );
        assert!(
            listed[3].starts_with("  line 1 (generation 1): Notification note=\"live-1\""),
            "{full}"
        );
        assert!(
            listed[4].starts_with("  line 2 (generation 1): Notification note=\"live-2\""),
            "{full}"
        );
        assert!(
            listed[2].starts_with(&format!("  line {archived} (generation 0): PostToolUse")),
            "{full}"
        );

        let explained = render(&tick, Some("s1"), true);
        let generations: Vec<&str> = explained
            .lines()
            .filter(|line| line.starts_with("  line "))
            .map(|line| {
                if line.contains(" (generation 0): ") {
                    "archive"
                } else if line.contains(" (generation 1): ") {
                    "live"
                } else {
                    "unlabelled"
                }
            })
            .collect();
        let archive = usize::try_from(archived).unwrap_or(usize::MAX);
        let mut expected = vec!["archive"; archive];
        expected.extend(["live", "live"]);
        assert!(
            generations == expected,
            "every archive line, labelled, before every live line: {explained}"
        );
    }

    #[test]
    fn the_title_source_distinguishes_native_from_derived_using_the_adapters_own_flag() {
        let listing = |session: &str, title: &str, title_is_derived: bool| SessionListing {
            id: claude(session),
            title: title.to_owned(),
            title_is_derived,
            folder: PathBuf::from("/w"),
            last_active: None,
        };
        let mut tick = base_tick();
        tick.snapshot.programs.push(HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: NOW,
            reach: HarnessReach::Read,
            sessions: vec![
                listing("s-native", "rewrite auth", false),
                listing("s-derived", "hello there", true),
            ],
            signals: Vec::new(),
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        });
        for (session, title) in [("s-native", "rewrite auth"), ("s-derived", "hello there")] {
            tick.reconciled.derived.cards.push(Card {
                id: claude(session),
                state: agentlemancer_core::domain::CardState::Idle,
                reason: StateReason::SignalsAgree,
                cause: None,
                pane: None,
                agent: None,
                title: title.to_owned(),
                folder: PathBuf::from("/w"),
                worktree: None,
                shadowrealm: false,
                detached: false,
                contested: None,
                lineage: agentlemancer_core::domain::CardLineage::default(),
            });
        }
        // A title that matches neither the alias (there is none) nor any native listing read
        // this tick — the genuinely-inferred fallback.
        tick.reconciled.derived.cards.push(Card {
            id: claude("s-unclear"),
            state: agentlemancer_core::domain::CardState::Idle,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: "mystery title".to_owned(),
            folder: PathBuf::from("/w"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });

        let report = render(&tick, None, true);

        assert!(
            report.contains("title=\"rewrite auth\" (title source: native)"),
            "{report}"
        );
        assert!(
            report.contains("title=\"hello there\" (title source: derived)"),
            "{report}"
        );
        assert!(
            report.contains(
                "title=\"mystery title\" (title source: unclear (inferred) — matches neither \
                 the alias nor the native title read this tick)"
            ),
            "{report}"
        );
    }

    #[test]
    fn a_notices_scope_is_rendered_as_its_curated_label_not_a_debug_name() {
        let mut tick = base_tick();
        tick.notices.push(Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Mux,
            summary: "mux unreadable".to_owned(),
            detail: "expected panes, found: wezterm not found".to_owned(),
        });
        tick.notices.push(Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Harness(HarnessKind::Opencode),
            summary: "opencode store unreadable".to_owned(),
            detail: "expected a readable session store, found: permission denied".to_owned(),
        });

        let report = render(&tick, None, true);

        assert!(
            report.contains("wezterm cli"),
            "the curated label, not `Mux`: {report}"
        );
        assert!(
            report.contains("opencode store"),
            "the curated label, not `Harness(Opencode)`: {report}"
        );
        assert!(report.contains("mux unreadable"), "{report}");
        assert!(!report.contains("Mux]"), "no raw variant name: {report}");
    }

    #[test]
    fn a_notices_catalog_and_portal_scope_speak_plain_words_matching_the_sidebars_own_footer() {
        // `notice_scope_label` is a hand-written copy of `agentlemancer_ui::notice::scope_label`
        // (that one is private) — the two must never disagree about what a scope is called, in
        // either vocabulary, or this report would show a word the footer never showed.
        let mut tick = base_tick();
        tick.config.theme.mode = agentlemancer_ui::ThemeMode::Plain;
        tick.notices.push(Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Catalog,
            summary: "fell back to the last known list".to_owned(),
            detail: "detail".to_owned(),
        });
        tick.notices.push(Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Portal,
            summary: "gone".to_owned(),
            detail: "detail".to_owned(),
        });

        let report = render(&tick, None, true);

        assert!(report.contains("session list"), "{report}");
        assert!(report.contains("landing pane"), "{report}");
        assert!(!report.contains("] Catalog:"), "{report}");
        assert!(!report.contains("] Portal:"), "{report}");
    }

    fn temp() -> tempfile::TempDir {
        match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        }
    }

    #[test]
    fn is_entry_start_recognizes_the_wezterm_gui_log_timestamp_shape_and_nothing_else() {
        // The exact shape verified live on this project's own development machine
        // (`paths::wezterm_data_dir`'s doc comment).
        assert!(is_entry_start(
            "14:00:42.493  ERROR  wezterm_gui::termwindow        > while processing \
             user-defined-1 event: pane id 13 not found in mux"
        ));
        assert!(!is_entry_start("stack traceback:"));
        assert!(!is_entry_start(
            "\t[string \"/Users/u/.wezterm.lua\"]:251: in function <...>"
        ));
        assert!(!is_entry_start(""));
    }

    #[test]
    fn matching_wezterm_entries_keeps_only_error_entries_naming_a_config_callback() {
        let tail = "\
14:00:42.493  ERROR  wezterm_gui::termwindow        > while processing user-defined-1 event: pane id 13 not found in mux
stack traceback:
\t[C]: in field 'get_pane'
\t[string \"/Users/u/.wezterm.lua\"]:251: in function <[string \"/Users/u/.wezterm.lua\"]:239>

14:03:33.675  INFO   logging                        > lua: dev.wezterm: init: dev.wezterm plugin path found
15:00:22.607  ERROR  wezterm_mux_server_impl::local > writing pdu data buffer: Broken pipe (os error 32)
";
        let entries = matching_wezterm_entries(tail);

        assert_eq!(
            entries.len(),
            1,
            "the INFO line and the unrelated broken-pipe ERROR must both be excluded: {entries:?}"
        );
        assert!(entries[0].contains("user-defined-1"), "{entries:?}");
        assert!(
            entries[0].contains(".wezterm.lua"),
            "the traceback line, kept alongside the ERROR summary line: {entries:?}"
        );
    }

    #[test]
    fn matching_wezterm_entries_finds_a_config_reference_with_no_user_defined_event() {
        // The other half of the "or" in the module docs: a `.lua"]` reference alone qualifies,
        // even with no `user-defined-` event named on the same entry.
        let tail = "10:00:00.000  ERROR  wezterm_gui::termwindow        > lua error\n\
                     \t[string \"/Users/u/.wezterm.lua\"]:10: some failure\n";

        let entries = matching_wezterm_entries(tail);

        assert_eq!(entries.len(), 1, "{entries:?}");
    }

    #[test]
    fn bounded_entries_keeps_only_the_most_recent() {
        let entries: Vec<String> = (0..8).map(|n| format!("entry {n}")).collect();

        let kept = bounded_entries(entries);

        assert_eq!(kept.len(), super::WEZTERM_LOG_MAX_ENTRIES);
        assert_eq!(kept.first().map(String::as_str), Some("entry 3"));
        assert_eq!(kept.last().map(String::as_str), Some("entry 7"));
    }

    #[test]
    fn pick_wezterm_gui_log_chooses_the_most_recently_modified_matching_file() {
        let dir = temp();
        let older = dir.path().join("wezterm-gui-log-111.txt");
        let newer = dir.path().join("wezterm-gui-log-222.txt");
        let unrelated = dir.path().join("wezterm-mux-server-log-333.txt");
        for path in [&older, &newer, &unrelated] {
            if let Err(error) = std::fs::write(path, "x") {
                panic!("writing the fixture must succeed, got {error:?}");
            }
        }
        // `mtime` resolution can be coarse on some filesystems; force an observable gap rather
        // than relying on write order alone.
        let now = std::time::SystemTime::now();
        if let Err(error) = filetime_set(&older, now - std::time::Duration::from_mins(1)) {
            panic!("setting the fixture's mtime must succeed, got {error:?}");
        }
        if let Err(error) = filetime_set(&newer, now) {
            panic!("setting the fixture's mtime must succeed, got {error:?}");
        }

        let picked = pick_wezterm_gui_log(dir.path());

        assert_eq!(
            picked,
            Some(newer),
            "the mux-server log must never be picked"
        );
    }

    /// Sets a file's modification time — no `filetime` crate in the workspace's pinned set, so
    /// this reaches through `std::fs::File::set_modified`, stable since Rust 1.75.
    fn filetime_set(path: &std::path::Path, when: std::time::SystemTime) -> std::io::Result<()> {
        let file = std::fs::OpenOptions::new().write(true).open(path)?;
        file.set_modified(when)
    }

    #[test]
    fn pick_wezterm_gui_log_returns_none_for_an_absent_directory() {
        let dir = temp();
        let absent = dir.path().join("does-not-exist");

        assert_eq!(pick_wezterm_gui_log(&absent), None);
    }

    #[test]
    fn wezterm_log_in_reports_no_gui_log_found_for_an_empty_directory() {
        let dir = temp();

        let finding = wezterm_log_in(dir.path());

        assert_eq!(finding.path, None);
        assert!(
            finding.entries.is_empty(),
            "expected `finding.entries` to be empty, got {:?}",
            finding.entries
        );
    }

    #[test]
    fn wezterm_log_in_reads_a_fixture_file_and_reports_its_matching_entries() {
        let dir = temp();
        let log = dir.path().join("wezterm-gui-log-999.txt");
        let content = "14:00:42.493  ERROR  wezterm_gui::termwindow        > while processing \
                        user-defined-1 event: pane id 13 not found in mux\nstack traceback:\n\t\
                        [string \"/Users/u/.wezterm.lua\"]:251: in function <...>\n";
        if let Err(error) = std::fs::write(&log, content) {
            panic!("writing the fixture must succeed, got {error:?}");
        }

        let finding = wezterm_log_in(dir.path());

        assert_eq!(finding.path, Some(log));
        assert_eq!(finding.entries.len(), 1);
        assert!(finding.entries[0].contains("user-defined-1"));
    }

    #[test]
    fn the_wezterm_log_section_reports_a_clean_tail_and_an_absent_log_honestly() {
        let mut clean = base_tick();
        clean.wezterm_log = WeztermLogFinding {
            path: Some(PathBuf::from("/data/wezterm/wezterm-gui-log-1.txt")),
            entries: Vec::new(),
        };
        let clean_report = render(&clean, None, true);
        assert!(
            clean_report.contains(
                "== WezTerm config callbacks (heuristic; read from \
                 /data/wezterm/wezterm-gui-log-1.txt) =="
            ),
            "{clean_report}"
        );
        assert!(
            clean_report.contains("(none found in the tail)"),
            "{clean_report}"
        );

        let absent = base_tick();
        let absent_report = render(&absent, None, true);
        assert!(
            absent_report.contains("== WezTerm config callbacks (heuristic) =="),
            "{absent_report}"
        );
        assert!(
            absent_report.contains("(no GUI log found)"),
            "{absent_report}"
        );
    }

    #[test]
    fn the_wezterm_log_section_prints_matching_entries_verbatim() {
        let mut tick = base_tick();
        tick.wezterm_log = WeztermLogFinding {
            path: Some(PathBuf::from("/data/wezterm/wezterm-gui-log-1.txt")),
            entries: vec![
                "14:00:42.493  ERROR  wezterm_gui::termwindow        > while processing \
                 user-defined-1 event: pane id 13 not found in mux\nstack traceback:\n\t[string \
                 \"/Users/u/.wezterm.lua\"]:251: in function <...>"
                    .to_owned(),
            ],
        };

        let report = render(&tick, None, true);

        assert!(report.contains("pane id 13 not found in mux"), "{report}");
        assert!(
            report.contains("/Users/u/.wezterm.lua"),
            "the Lua source reference must survive verbatim: {report}"
        );
    }

    /// Other programs' bytes cannot supply a line of this report (ADR-0026): a newline inside a
    /// session id, an event kind, a folder, a pane's cwd, an error text or a `WezTerm` log line is
    /// encoded or scrubbed where it is interpolated, so it never starts a forged header.
    #[test]
    fn no_foreign_value_can_forge_a_line_of_the_report() {
        const FORGED: &str = "== Forged ==";
        let hostile = format!("x\n{FORGED}");
        let mut tick = base_tick();
        tick.snapshot.panes = vec![agentlemancer_core::ports::PaneObservation {
            cwd: Some(PathBuf::from(&hostile)),
            ..observed_pane(5, "ttys004")
        }];
        tick.event_files.push(SessionEvents {
            label: hostile.clone(),
            session: SessionId::new(hostile.clone()),
            card: None,
            path: PathBuf::from("/data/events/x.jsonl"),
            line_count: 1,
            newest_generation: 0,
            events: listed(vec![(1, wire_event(&hostile, ago(1_000), None))]),
            newest: Some(0),
        });
        tick.log_read_error = Some(hostile.clone());
        tick.opencode_integration.status = Err(hostile.clone());
        tick.snapshot.panes_reach = PortReach::Unreadable {
            expected: "a JSON pane list".to_owned(),
            found: hostile.clone(),
        };
        tick.notices = super::notices_for(&tick.snapshot, Words::Necromancer);
        tick.wezterm_log = WeztermLogFinding {
            path: Some(PathBuf::from("/data/wezterm/wezterm-gui-log-1.txt")),
            entries: vec![format!("ERROR {hostile}")],
        };
        tick.reconciled.derived.cards.push(Card {
            id: claude(&hostile),
            state: agentlemancer_core::domain::CardState::Idle,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: "hello".to_owned(),
            folder: PathBuf::from(&hostile),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });
        // Rule Tr's rows (`ADR-0040`) print stamps and pids beside fixed labels, never what the
        // transcript or the status file said — even when the store's own signals carry the text.
        tick.reconciled.refusals.insert(
            claude(&hostile),
            RefusalReading {
                refused_at: Some(ago(3_000)),
                idle_since: vec![(agentlemancer_core::ports::Pid::new(4242), ago(2_958))],
                verdict: RuleTrVerdict::Applied,
            },
        );
        tick.snapshot.programs.push(HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: NOW,
            reach: HarnessReach::Read,
            sessions: Vec::new(),
            signals: vec![agentlemancer_core::ports::SessionSignal {
                session: SessionId::new(hostile.clone()),
                source: agentlemancer_core::ports::SignalSource::StatusFile,
                observed_at: Some(ago(2_958)),
                evidence: agentlemancer_core::ports::Evidence::Activity(
                    agentlemancer_core::ports::ActivityHint::Unrecognized {
                        found: hostile.clone(),
                    },
                ),
            }],
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        });

        for report in [render(&tick, None, true), render(&tick, Some("x"), true)] {
            assert!(
                !report.lines().any(|line| line.trim_start() == FORGED),
                "a foreign newline started a line of its own: {report}"
            );
            assert!(report.contains("x<U+000A>== Forged =="), "{report}");
            let rule_tr_rows: Vec<&str> = report
                .lines()
                .filter(|line| {
                    line.starts_with("    transcript: ")
                        || line.starts_with("    status file ")
                        || line.starts_with("    rule Tr: ")
                })
                .collect();
            assert_eq!(rule_tr_rows.len(), 3, "{report}");
            assert!(
                rule_tr_rows.iter().all(|line| !line.contains("Forged")),
                "{rule_tr_rows:?}"
            );
        }
    }

    #[test]
    fn the_explain_rows_name_the_gates_the_review_added() {
        let mut tick = base_tick();
        let id = claude("refused");
        tick.reconciled.derived.cards.push(Card {
            id: id.clone(),
            state: agentlemancer_core::domain::CardState::Waiting,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: "hello".to_owned(),
            folder: PathBuf::from("/w/proj"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });
        for (verdict, line) in [
            (
                RuleTrVerdict::DialogOnScreen,
                "    rule Tr: not applied (G2): its own pane's fresh screen still shows a dialog",
            ),
            (
                RuleTrVerdict::NoUnansweredRequest,
                "    rule Tr: not applied (G2): its newest hook is not an attention request",
            ),
            (
                RuleTrVerdict::ProcessNotClaudeCode,
                "    rule Tr: not applied (G4): a pid it counts as alive is not positively a Claude \
                 Code process",
            ),
        ] {
            tick.reconciled.refusals.insert(
                id.clone(),
                RefusalReading {
                    refused_at: Some(ago(3_000)),
                    idle_since: vec![(agentlemancer_core::ports::Pid::new(4242), ago(2_958))],
                    verdict,
                },
            );
            let report = render(&tick, Some("refused"), true);
            assert!(report.contains(line), "{verdict:?}: {report}");
        }
    }

    #[test]
    fn the_explain_rows_name_both_refusal_facts_and_the_gate_that_declined() {
        let mut tick = base_tick();
        let id = claude("refused");
        tick.reconciled.derived.cards.push(Card {
            id: id.clone(),
            state: agentlemancer_core::domain::CardState::Waiting,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: "hello".to_owned(),
            folder: PathBuf::from("/w/proj"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        });
        let mut reading = RefusalReading {
            refused_at: Some(Timestamp::new(NOW.as_millis() - 3_000)),
            idle_since: Vec::new(),
            verdict: RuleTrVerdict::NotEveryLiveProcessIdle,
        };
        tick.reconciled.refusals.insert(id.clone(), reading.clone());
        let report = render(&tick, Some("refused"), true);
        assert!(
            report.contains(&format!(
                "    transcript: the turn ended with the user's refusal at {} (3s ago)",
                human_utc(Timestamp::new(NOW.as_millis() - 3_000))
            )),
            "{report}"
        );
        assert!(
            report.contains(
                "    rule Tr: not applied (G4): not every live process's status file says idle \
                 after the newest hook"
            ),
            "{report}"
        );
        assert!(!report.contains("    status file "), "{report}");

        reading.idle_since = vec![(agentlemancer_core::ports::Pid::new(4242), ago(2_958))];
        reading.verdict = RuleTrVerdict::Applied;
        tick.reconciled.refusals.insert(id.clone(), reading);
        let report = render(&tick, Some("refused"), true);
        assert!(
            report.contains(&format!(
                "    status file 4242: idle since {} (2s ago)",
                human_utc(ago(2_958))
            )),
            "{report}"
        );
        assert!(report.contains("    rule Tr: applied: "), "{report}");

        // A Card neither record speaks of, and Rule Tr did not touch, prints no Rule Tr row.
        tick.reconciled.refusals.insert(
            id,
            RefusalReading {
                refused_at: None,
                idle_since: Vec::new(),
                verdict: RuleTrVerdict::NoUnansweredRequest,
            },
        );
        let report = render(&tick, Some("refused"), true);
        assert!(!report.contains("rule Tr:"), "{report}");
    }

    // -- The Integration (opencode) section (ADR-0011) -------------------------------------

    #[test]
    fn nothing_installed_reports_both_halves_absent_honestly() {
        // `base_tick()`'s own default: every artifact Absent, no tui.json/tui.jsonc at all.
        let tick = base_tick();

        let report = render(&tick, None, true);

        assert!(report.contains("== Integration (opencode) =="), "{report}");
        assert!(
            report.contains("server plugin (v4):      absent"),
            "{report}"
        );
        assert!(
            report.contains("manifest (package.json): absent"),
            "{report}"
        );
        assert!(
            report.contains("entry (tui.js):          absent"),
            "{report}"
        );
        assert!(
            report.contains(
                "tui.json entry:           MISSING — neither tui.json nor tui.jsonc exists"
            ),
            "{report}"
        );
    }

    #[test]
    fn a_fully_installed_integration_reports_both_halves_matching() {
        let mut tick = base_tick();
        tick.opencode_integration = OpencodeIntegrationTick {
            status: Ok(OpencodeIntegrationFindings {
                server_plugin: (
                    PathBuf::from("/config/opencode/plugins/agentlemancer.js"),
                    ArtifactMatch::Matches,
                ),
                tui_manifest: (
                    PathBuf::from("/data/agentlemancer/integrations/opencode-tui/package.json"),
                    ArtifactMatch::Matches,
                ),
                tui_entry: (
                    PathBuf::from("/data/agentlemancer/integrations/opencode-tui/tui.js"),
                    ArtifactMatch::Matches,
                ),
                tui_config_entry: TuiConfigEntryFinding::Present {
                    path: PathBuf::from("/config/opencode/tui.json"),
                },
            }),
        };

        let report = render(&tick, None, true);

        assert!(
            report.contains(
                "server plugin (v4):      present, matches this build \
                 (/config/opencode/plugins/agentlemancer.js)"
            ),
            "{report}"
        );
        assert!(
            report.contains(
                "tui.json entry:           present, points at this exact package \
                 (/config/opencode/tui.json)"
            ),
            "{report}"
        );
    }

    #[test]
    fn a_stale_or_hand_edited_artifact_is_told_apart_from_absent_or_matching() {
        let mut tick = base_tick();
        tick.opencode_integration = OpencodeIntegrationTick {
            status: Ok(OpencodeIntegrationFindings {
                server_plugin: (PathBuf::from("/p/agentlemancer.js"), ArtifactMatch::Differs),
                tui_manifest: (PathBuf::from("/p/package.json"), ArtifactMatch::Absent),
                tui_entry: (PathBuf::from("/p/tui.js"), ArtifactMatch::Absent),
                tui_config_entry: TuiConfigEntryFinding::Missing {
                    path: PathBuf::from("/p/tui.json"),
                },
            }),
        };

        let report = render(&tick, None, true);

        assert!(
            report.contains("does not match this build — stale, hand-edited, or a stranger's file"),
            "{report}"
        );
        assert!(
            report.contains(
                "tui.json entry:           MISSING — /p/tui.json does not name this package"
            ),
            "{report}"
        );
    }

    #[test]
    fn an_unresolvable_opencode_root_degrades_to_one_honest_line() {
        let mut tick = base_tick();
        tick.opencode_integration = OpencodeIntegrationTick {
            status: Err("$HOME is not set".to_owned()),
        };

        let report = render(&tick, None, true);

        assert!(report.contains("== Integration (opencode) =="), "{report}");
        assert!(
            report.contains("could not resolve opencode's own roots: $HOME is not set"),
            "{report}"
        );
    }

    #[test]
    fn an_unparseable_tui_json_is_reported_rather_than_treated_as_absent() {
        let mut tick = base_tick();
        tick.opencode_integration = OpencodeIntegrationTick {
            status: Ok(OpencodeIntegrationFindings {
                server_plugin: (PathBuf::from("/p/agentlemancer.js"), ArtifactMatch::Matches),
                tui_manifest: (PathBuf::from("/p/package.json"), ArtifactMatch::Matches),
                tui_entry: (PathBuf::from("/p/tui.js"), ArtifactMatch::Matches),
                tui_config_entry: TuiConfigEntryFinding::Unreadable {
                    path: PathBuf::from("/p/tui.json"),
                    reason: "expected value at line 1 column 1".to_owned(),
                },
            }),
        };

        let report = render(&tick, None, true);

        assert!(
            report.contains(
                "tui.json entry:           unreadable at /p/tui.json: expected JSON, found: \
                 expected value at line 1 column 1"
            ),
            "{report}"
        );
    }

    #[test]
    fn matching_package_files_read_current_only_when_the_tui_config_names_the_package() {
        // Criterion 25: `current` needs both files byte-for-byte AND the user config's entry; a
        // missing, unreadable or wrong-shaped registration never reads current.
        let verdict_with = |tui_config_entry: TuiConfigEntryFinding| {
            let mut tick = base_tick();
            tick.opencode_integration = OpencodeIntegrationTick {
                status: Ok(OpencodeIntegrationFindings {
                    server_plugin: (PathBuf::from("/p/agentlemancer.js"), ArtifactMatch::Matches),
                    tui_manifest: (PathBuf::from("/p/package.json"), ArtifactMatch::Matches),
                    tui_entry: (PathBuf::from("/p/tui.js"), ArtifactMatch::Matches),
                    tui_config_entry,
                }),
            };
            render(&tick, None, true)
                .lines()
                .find(|line| line.starts_with("  tui package: "))
                .unwrap_or_default()
                .to_owned()
        };
        let tui_json = || PathBuf::from("/p/tui.json");

        assert!(
            verdict_with(TuiConfigEntryFinding::Present { path: tui_json() })
                .starts_with("  tui package: current"),
        );
        for (finding, remedy) in [
            (TuiConfigEntryFinding::NoConfigFile, "adds the entry"),
            (
                TuiConfigEntryFinding::Missing { path: tui_json() },
                "adds the entry",
            ),
            (
                TuiConfigEntryFinding::Unreadable {
                    path: tui_json(),
                    reason: "expected value".to_owned(),
                },
                "fixed by hand",
            ),
            (
                TuiConfigEntryFinding::WrongShape { path: tui_json() },
                "fixed by hand",
            ),
            (TuiConfigEntryFinding::PackageNotUtf8, "not valid UTF-8"),
        ] {
            let verdict = verdict_with(finding);
            assert!(
                verdict.starts_with("  tui package: unregistered"),
                "{verdict}"
            );
            assert!(verdict.contains(remedy), "{verdict}");
        }
    }

    /// `gentle` and `agentlemancer` are one CLI built twice, and an Integration names whichever one
    /// installed it: an extension `gentle` wrote matches this build when doctor runs as `agentlemancer`.
    /// Only while the twin is there — a file naming a binary that is gone runs nothing.
    #[test]
    fn an_integration_the_twin_binary_wrote_matches_this_build_while_the_twin_is_there() {
        let dir = temp();
        let bin_dir = dir.path().join("bin");
        let agent_dir = dir.path().join("agent");
        let events_root = dir.path().join("events");
        let ag = bin_dir.join("gentle");
        let agentlemancer = bin_dir.join("agentlemancer");
        let installed =
            agentlemancer_agents::omp::Omp::new(&agent_dir, ag.clone(), events_root.clone());
        let (Some(source), path) = (installed.extension_source(), installed.extension_path())
        else {
            panic!("UTF-8 roots render");
        };
        for (file, bytes) in [
            (&ag, "bin"),
            (&agentlemancer, "bin"),
            (&path, source.as_str()),
        ] {
            if let Some(parent) = file.parent()
                && let Err(error) = std::fs::create_dir_all(parent)
            {
                panic!("{parent:?}: {error:?}");
            }
            if let Err(error) = std::fs::write(file, bytes) {
                panic!("{file:?}: {error:?}");
            }
        }

        let finding =
            |bin: &PathBuf| super::omp_extension_finding(&agent_dir, bin.clone(), &events_root).1;
        assert_eq!(
            finding(&ag),
            ArtifactMatch::Matches,
            "the installer's own name"
        );
        assert_eq!(
            finding(&agentlemancer),
            ArtifactMatch::Matches,
            "the twin's name"
        );
        assert_eq!(
            finding(&bin_dir.join("agentlemancer-old")),
            ArtifactMatch::Differs,
            "a third name is not this build's"
        );
        if let Err(error) = std::fs::remove_file(&ag) {
            panic!("{error:?}");
        }
        assert_eq!(
            finding(&agentlemancer),
            ArtifactMatch::Differs,
            "a file naming a twin that is gone is not current"
        );
    }

    // -----------------------------------------------------------------------------------------
    // `== GitHub ==` (Arc 16, R18, R25, R27, R44). Hermetic: a stand-in `gh` in the
    // test's own `TempDir` with `ChildEnv::Exact` (its `PATH` is the stand-in's directory and
    // `/usr/bin:/bin`, `HOME` and every `XDG_*` inside the `TempDir`); the stand-in appends each
    // argv to a log. Every test asserts that log never holds an `api` call.

    use super::render_github;
    use agentlemancer_core::domain::{Chamber, ChamberId, ListingProvenance, Location, TreeKind};
    use agentlemancer_core::git_facts::{BranchName, ChamberFacts, GitAnswer, GitFailure};
    use agentlemancer_core::github::{GhUnknown, GithubHosts};
    use agentlemancer_core::tick_schedule::ElapsedMillis;
    use agentlemancer_system::github::GhCli;
    use agentlemancer_system::worktree_probe::{
        CallOutcome, GitCall, GitRunner, ProcessGitRunner, WorktreeProbe,
    };
    use std::path::Path;
    use std::time::Duration;

    /// gh's stderr canary: the report must never show it.
    const GH_STDERR_CANARY: &str = "gh-stderr-canary-7f3e";

    /// The `== GitHub ==` section of a lane that is off, starting nothing — `base_tick`'s.
    fn off_github_section() -> String {
        let mut out = String::new();
        render_github(
            &mut out,
            false,
            &GhCli::new(
                PathBuf::from("/nonexistent/agentlemancer-test/gh"),
                Duration::from_secs(1),
                agentlemancer_system::github::ChildEnv::Exact(Vec::new()),
            ),
            &counting_probe(),
            &GithubHosts::default(),
            &super::Here::NotARepository,
        );
        out
    }

    /// A git runner that runs nothing and counts what it was asked.
    #[derive(Default)]
    struct CountingGit {
        calls: std::cell::Cell<usize>,
    }

    impl GitRunner for CountingGit {
        fn run(&self, _call: &GitCall, _timeout: Duration) -> CallOutcome {
            self.calls.set(self.calls.get() + 1);
            CallOutcome::Unavailable {
                reason: "no git in this test".to_owned(),
            }
        }
    }

    fn counting_probe() -> WorktreeProbe<CountingGit> {
        WorktreeProbe::new(
            CountingGit::default(),
            agentlemancer_system::worktree_probe::ChildEnv::from_parent(Vec::new()),
        )
    }

    /// A stand-in `gh` that logs each argv as one line and answers from `stdout` and `exit`.
    struct GhStandIn {
        dir: tempfile::TempDir,
    }

    impl GhStandIn {
        fn new(stdout: &str, exit: i32) -> Self {
            let dir = match tempfile::TempDir::new() {
                Ok(dir) => dir,
                Err(error) => panic!("a temp dir: {error:?}"),
            };
            let root = dir.path();
            for sub in ["bin", "home/.config", "gh-config"] {
                if let Err(error) = std::fs::create_dir_all(root.join(sub)) {
                    panic!("{sub}: {error:?}");
                }
            }
            for (file, content) in [("stdout", stdout.to_owned()), ("exit", exit.to_string())] {
                if let Err(error) = std::fs::write(root.join(file), content) {
                    panic!("{file}: {error:?}");
                }
            }
            write_stub(
                &root.join("bin/gh"),
                &format!(
                    "#!/bin/sh\n\
                     printf '%s\\n' \"$*\" >> '{root}/argv.log'\n\
                     cat '{root}/stdout'\n\
                     echo '{GH_STDERR_CANARY}' >&2\n\
                     exit \"$(cat '{root}/exit')\"\n",
                    root = root.display()
                ),
            );
            Self { dir }
        }

        fn program(&self) -> PathBuf {
            self.dir.path().join("bin/gh")
        }

        /// The exact child environment: nothing from this process.
        fn env(&self) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
            let root = self.dir.path();
            let inside = |sub: &str| root.join(sub).into_os_string();
            vec![
                (
                    "PATH".into(),
                    format!("{}:/usr/bin:/bin", root.join("bin").display()).into(),
                ),
                ("HOME".into(), inside("home")),
                ("XDG_CONFIG_HOME".into(), inside("home/.config")),
                ("XDG_DATA_HOME".into(), inside("home/.local/share")),
                ("XDG_STATE_HOME".into(), inside("home/.local/state")),
                ("XDG_CACHE_HOME".into(), inside("home/.cache")),
                ("GH_CONFIG_DIR".into(), inside("gh-config")),
            ]
        }

        fn cli_for(&self, program: PathBuf) -> GhCli {
            GhCli::new(
                program,
                Duration::from_secs(10),
                agentlemancer_system::github::ChildEnv::Exact(self.env()),
            )
        }

        fn cli(&self) -> GhCli {
            self.cli_for(self.program())
        }

        /// Every argv the stand-in ran with, one space-joined line per call; asserts none was
        /// an `api` call (R18).
        fn calls(&self) -> Vec<String> {
            let log = std::fs::read_to_string(self.dir.path().join("argv.log")).unwrap_or_default();
            let calls: Vec<String> = log.lines().map(str::to_owned).collect();
            assert!(
                !calls
                    .iter()
                    .any(|call| call.split(' ').any(|arg| arg == "api")),
                "doctor never queries GitHub (R18): {calls:?}"
            );
            calls
        }
    }

    /// Writes an executable stub through [`agentlemancer_testkit::write_executable`], so this
    /// process never holds it open for writing (a sibling test's fork would carry the descriptor
    /// and fail the exec with `ETXTBSY`).
    fn write_stub(script: &Path, body: &str) {
        if let Err(error) = agentlemancer_testkit::write_executable(script, body) {
            panic!("the stub writer must succeed, got {error:?}");
        }
    }

    /// A listed working-tree row at `path` on `branch`, every other fact unasked.
    fn chamber_at(path: &Path, branch: Option<&str>) -> Chamber {
        Chamber {
            id: ChamberId::new(path.to_path_buf()),
            short: "estate".to_owned(),
            title: "estate".to_owned(),
            branch: branch.map(|name| BranchName::new(name.to_owned())),
            main: true,
            tree: TreeKind::Working,
            folder: GitAnswer::NotAsked,
            hidden: false,
            created: GitAnswer::NotAsked,
            head: GitAnswer::NotAsked,
            locked: GitAnswer::NotAsked,
            prunable: GitAnswer::NotAsked,
            listing: ListingProvenance::Fresh {
                sampled: ElapsedMillis::new(0),
            },
            location: GitAnswer::NotAsked,
            upstream: GitAnswer::NotAsked,
            facts: ChamberFacts::not_asked(),
            cards: Vec::new(),
            places: Vec::new(),
        }
    }

    // REWRITTEN (Arc 17 R9, ADR-0035): the lane asks for every worktree row the list draws, in
    // every layout, plus the worktree the detail pane or `i` shows.
    const ASKS_ROW: &str = "asks: PR and checks of every worktree row the list draws, in every \
                            layout, and of the worktree the detail pane or i shows · at most \
                            every 60 s per branch, at once after a push or commit · 10 s \
                            timeout · config.toml is read at start\n";

    /// [`render_github`]'s section with no `[github] hosts` entry.
    fn rendered<R: GitRunner>(
        pull_requests: bool,
        gh: &GhCli,
        probe: &WorktreeProbe<R>,
        here: &super::Here<'_>,
    ) -> String {
        let mut out = String::new();
        render_github(
            &mut out,
            pull_requests,
            gh,
            probe,
            &GithubHosts::default(),
            here,
        );
        out
    }

    fn section<R: GitRunner>(
        pull_requests: bool,
        gh: &GhCli,
        probe: &WorktreeProbe<R>,
        here: Option<(&Chamber, &Path)>,
    ) -> String {
        let here = here.map_or(super::Here::NotARepository, |(chamber, worktree)| {
            super::Here::Drawn(chamber, worktree)
        });
        rendered(pull_requests, gh, probe, &here)
    }

    #[test]
    fn github_off_starts_no_gh_and_asks_git_nothing() {
        let stand_in = GhStandIn::new("gh version 2.99.0 (2026-01-01)\n", 0);
        let probe = counting_probe();
        let worktree = PathBuf::from("/nonexistent/estate");
        let chamber = chamber_at(&worktree, Some("main"));
        let out = section(false, &stand_in.cli(), &probe, Some((&chamber, &worktree)));
        assert_eq!(
            out,
            format!(
                "== GitHub ==\n\
                 lane: off — config.toml [github] pull_requests = false; no gh process is \
                 started\n\
                 {ASKS_ROW}\
                 this folder: not asked (off)\n\n"
            )
        );
        assert!(!out.contains("\ngh:"), "{out}");
        assert_eq!(stand_in.calls(), Vec::<String>::new(), "no gh process");
        assert_eq!(probe.runner().calls.get(), 0, "no git process");
    }

    #[test]
    fn github_on_names_the_gh_that_ran_and_its_first_version_line() {
        let stand_in = GhStandIn::new(
            "gh version 2.99.0 (2026-01-01)\nhttps://github.com/cli/cli/releases/tag/v2.99.0\n",
            0,
        );
        let out = section(true, &stand_in.cli(), &counting_probe(), None);
        assert_eq!(
            out,
            format!(
                "== GitHub ==\n\
                 lane: on (default) — config.toml [github] pull_requests = false turns it off\n\
                 gh: {} · gh version 2.99.0 (2026-01-01)\n\
                 {ASKS_ROW}\
                 this folder: not in a repository\n\n",
                stand_in.program().display()
            )
        );
        assert_eq!(stand_in.calls(), vec!["--version".to_owned()]);
    }

    #[test]
    fn github_on_without_gh_says_not_installed() {
        let stand_in = GhStandIn::new("", 0);
        let missing = stand_in.cli_for(stand_in.dir.path().join("bin/no-such-gh"));
        let out = section(true, &missing, &counting_probe(), None);
        assert!(
            out.contains("\ngh: not installed (no gh on PATH)\n"),
            "{out}"
        );
        assert_eq!(stand_in.calls(), Vec::<String>::new());
    }

    #[test]
    fn github_on_with_a_failing_version_names_the_exit_and_never_its_message() {
        let stand_in = GhStandIn::new("gh-stdout-canary\n", 3);
        let out = section(true, &stand_in.cli(), &counting_probe(), None);
        assert!(
            out.contains("\ngh: --version failed (exit 3; its message is not shown)\n"),
            "{out}"
        );
        assert!(!out.contains(GH_STDERR_CANARY), "{out}");
        assert!(!out.contains("gh-stdout-canary"), "{out}");
        assert_eq!(stand_in.calls(), vec!["--version".to_owned()]);
    }

    #[test]
    fn this_folder_reads_pr_applicability_without_asking_git_when_there_is_no_branch() {
        let stand_in = GhStandIn::new("gh version 2.99.0 (2026-01-01)\n", 0);
        let worktree = PathBuf::from("/nonexistent/estate");
        let detached = Chamber {
            location: GitAnswer::Known {
                value: Location::Detached,
                learned: ElapsedMillis::new(0),
            },
            ..chamber_at(&worktree, None)
        };
        let bare = Chamber {
            tree: TreeKind::Bare,
            ..chamber_at(&worktree, None)
        };
        let plain = Chamber {
            listing: ListingProvenance::PlainFolder,
            ..chamber_at(&worktree, None)
        };
        let failure = GitFailure {
            expected: "`git worktree list` to answer".to_owned(),
            found: "exit 128".to_owned(),
            at: ElapsedMillis::new(0),
        };
        let unknown = Chamber {
            location: GitAnswer::Unknown(failure.clone()),
            ..chamber_at(&worktree, None)
        };
        for (chamber, row) in [
            (
                &detached,
                "this folder: no branch (detached HEAD)".to_owned(),
            ),
            (&bare, "this folder: bare repository: no branch".to_owned()),
            (&plain, "this folder: no git facts: plain folder".to_owned()),
            (
                &unknown,
                format!(
                    "this folder: Unknown — {}",
                    GhUnknown::BranchNotKnown(failure.clone()).words()
                ),
            ),
        ] {
            let probe = counting_probe();
            let out = section(true, &stand_in.cli(), &probe, Some((chamber, &worktree)));
            assert!(out.contains(&format!("\n{row}\n")), "{row:?} in:\n{out}");
            assert_eq!(probe.runner().calls.get(), 0, "{row}: no git process");
        }
        assert_eq!(stand_in.calls().len(), 4, "one --version per section");
    }

    #[test]
    fn this_folder_names_the_push_repository_git_resolves_or_why_it_cannot() {
        use agentlemancer_e2e::git_fixture::GitSandbox;

        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir: {error:?}"),
        };
        let sandbox = match GitSandbox::new(&dir.path().join("sandbox")) {
            Ok(sandbox) => sandbox,
            Err(error) => panic!("a sandbox: {error:?}"),
        };
        let git = |cwd: &Path, args: &[&str]| {
            if let Err(error) = sandbox.git(cwd, args) {
                panic!("git {args:?}: {error:?}");
            }
        };
        let repo = sandbox.root().join("estate");
        let lonely = sandbox.root().join("lonely");
        git(sandbox.root(), &["init", "--quiet", "estate"]);
        if let Err(error) = sandbox.commit_file(&repo, "a", "a\n", "first") {
            panic!("a commit: {error:?}");
        }
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/fixture-owner/estate.git",
            ],
        );
        git(&repo, &["config", "branch.main.remote", "origin"]);
        git(&repo, &["config", "branch.main.merge", "refs/heads/main"]);
        git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "lonely",
                &lonely.to_string_lossy(),
            ],
        );
        let probe = WorktreeProbe::new(
            ProcessGitRunner::on_path(),
            agentlemancer_system::worktree_probe::ChildEnv::from_parent(sandbox.parent_env())
                .with_fixture_vars(sandbox.config_guards()),
        );
        let stand_in = GhStandIn::new("gh version 2.99.0 (2026-01-01)\n", 0);

        let main = chamber_at(&repo, Some("main"));
        let out = section(true, &stand_in.cli(), &probe, Some((&main, &repo)));
        assert!(
            out.contains("\nthis folder: main → asks fixture-owner/estate for main\n"),
            "{out}"
        );

        let unpushed = chamber_at(&lonely, Some("lonely"));
        let out = section(true, &stand_in.cli(), &probe, Some((&unpushed, &lonely)));
        assert!(
            out.contains(&format!(
                "\nthis folder: Unknown — {}\n",
                GhUnknown::NoPushDestination.words()
            )),
            "{out}"
        );
        assert!(
            out.contains(
                "\nthis folder: Unknown — git names no push destination for this branch\n"
            ),
            "{out}"
        );
        assert_eq!(
            stand_in.calls(),
            vec!["--version".to_owned(), "--version".to_owned()]
        );
    }

    /// Slice 6 r1 F-4: a folder no drawn worktree holds is asked of git itself — a repository
    /// agentlemancer has not catalogued is said so, with git's own push destination for its branch; a
    /// folder git says is in no repository is "not in a repository"; a folder git could not be
    /// asked about is Unknown, never "not in a repository".
    #[test]
    fn an_uncatalogued_folder_is_asked_of_git_and_never_called_a_non_repository_by_guess() {
        use agentlemancer_e2e::git_fixture::GitSandbox;

        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir: {error:?}"),
        };
        let sandbox = match GitSandbox::new(&dir.path().join("sandbox")) {
            Ok(sandbox) => sandbox,
            Err(error) => panic!("a sandbox: {error:?}"),
        };
        let git = |cwd: &Path, args: &[&str]| {
            if let Err(error) = sandbox.git(cwd, args) {
                panic!("git {args:?}: {error:?}");
            }
        };
        let repo = sandbox.root().join("estate");
        let detached = sandbox.root().join("detached");
        git(sandbox.root(), &["init", "--quiet", "estate"]);
        if let Err(error) = sandbox.commit_file(&repo, "a", "a\n", "first") {
            panic!("a commit: {error:?}");
        }
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/fixture-owner/estate.git",
            ],
        );
        git(&repo, &["config", "branch.main.remote", "origin"]);
        git(&repo, &["config", "branch.main.merge", "refs/heads/main"]);
        git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                &detached.to_string_lossy(),
            ],
        );
        let plain = sandbox.root().join("plain");
        if let Err(error) = std::fs::create_dir_all(plain.join("deep")) {
            panic!("a plain folder: {error:?}");
        }
        let env = || {
            agentlemancer_system::worktree_probe::ChildEnv::from_parent(sandbox.parent_env())
                .with_fixture_vars(sandbox.config_guards())
        };
        let probe = WorktreeProbe::new(ProcessGitRunner::on_path(), env());
        let repos = agentlemancer_system::repo_probe::RepoProbe::with_env(env().vars().to_vec());
        let stand_in = GhStandIn::new("gh version 2.99.0 (2026-01-01)\n", 0);
        let nothing_drawn = agentlemancer_core::reconcile::Derived {
            tick: agentlemancer_core::domain::TickId::new(0),
            crypts: Vec::new(),
            cards: Vec::new(),
            hidden_crypts: Vec::new(),
        };
        let row = |cwd: Option<&Path>, repos: &agentlemancer_system::repo_probe::RepoProbe| {
            let here = super::observe_here(&nothing_drawn, repos, &probe, cwd);
            let out = rendered(true, &stand_in.cli(), &probe, &here);
            out.lines()
                .find(|line| line.starts_with("this folder: "))
                .map_or_else(|| panic!("a this folder row: {out}"), str::to_owned)
        };

        assert_eq!(
            row(Some(&repo.join(".")), &repos),
            "this folder: a repository agentlemancer has not catalogued — main → asks \
             fixture-owner/estate for main"
        );
        assert_eq!(
            row(Some(&detached), &repos),
            "this folder: a repository agentlemancer has not catalogued — no branch (detached HEAD)"
        );
        assert_eq!(
            row(Some(&plain.join("deep")), &repos),
            "this folder: not in a repository"
        );
        // git cannot be run: Unknown, never "not in a repository".
        let broken =
            agentlemancer_system::repo_probe::RepoProbe::at(dir.path().join("no-such-git"));
        let unknown = row(Some(&repo), &broken);
        assert!(
            unknown.starts_with("this folder: Unknown — the folder could not be observed: "),
            "{unknown}"
        );
        assert_eq!(
            row(None, &repos),
            "this folder: Unknown — the folder could not be observed: the current folder could \
             not be read"
        );
        assert!(
            stand_in.calls().iter().all(|call| call == "--version"),
            "doctor never queries GitHub: {:?}",
            stand_in.calls()
        );
    }

    /// The `== Integration (<name>) ==` block of a rendered report, heading included, up to the
    /// next heading.
    fn integration_block(report: &str, name: &str) -> String {
        let heading = format!("== Integration ({name}) ==");
        report
            .split_inclusive('\n')
            .skip_while(|line| line.trim_end() != heading)
            .take_while(|line| line.trim_end() == heading || !line.starts_with("== "))
            .collect()
    }

    #[test]
    fn the_environment_rows_name_both_directories() {
        let tick = base_tick();
        let report = render(&tick, None, false);
        let environment: Vec<&str> = report.lines().take_while(|line| !line.is_empty()).collect();
        assert_eq!(environment[0], "== Environment ==");
        assert_eq!(environment[1], "data dir:    /data");
        assert_eq!(environment[2], "config dir:  /home/u/.config/agentlemancer");
        assert!(environment[3].starts_with("events root: "), "{report}");
    }

    #[test]
    fn the_first_shell_word_is_read_back_exactly_as_install_quoted_it() {
        assert_eq!(
            first_shell_word("'/usr/local/bin/gentle' 'hook' 'claude' '--events-root' '/d/events'"),
            Some("/usr/local/bin/gentle".to_owned())
        );
        assert_eq!(
            first_shell_word(r"'/opt/it'\''s here/gentle' 'hook' 'claude'"),
            Some("/opt/it's here/gentle".to_owned()),
            "install's `'\\''` for an embedded quote"
        );
        assert_eq!(
            first_shell_word(r#""/x/agentlemancer" hook claude"#),
            Some("/x/agentlemancer".to_owned())
        );
        assert_eq!(
            first_shell_word("  /x/gentle hook claude"),
            Some("/x/gentle".to_owned())
        );
        assert_eq!(first_shell_word(""), None);
        assert_eq!(first_shell_word("'unterminated hook claude"), None);
    }

    /// A `settings.json` holding one agentlemancer hook command per event naming `binary`, plus
    /// a foreign command that must be ignored.
    fn settings_naming(binary: &str) -> String {
        let command = format!("'{binary}' 'hook' 'claude' '--events-root' '/d/events'");
        serde_json::json!({
            "hooks": {
                "SessionStart": [{"hooks": [
                    {"type": "command", "command": "/usr/bin/somebody-elses-hook"},
                    {"type": "command", "command": command}
                ]}],
                "Stop": [{"matcher": "", "hooks": [{"type": "command", "command": command}]}]
            }
        })
        .to_string()
    }

    #[test]
    fn the_claude_hook_binary_row_says_present_current_present_other_missing_or_unknown() {
        // Every answer the row can give, from hermetic fixtures.
        let dir = temp();
        let settings = dir.path().join("settings.json");
        let current = dir.path().join("gentle");
        let wrapper = dir.path().join("mywrapper");
        for bin in [&current, &wrapper] {
            if let Err(error) = std::fs::write(bin, b"") {
                panic!("writing {}: {error}", bin.display());
            }
        }
        let row_for = |contents: &str| {
            if let Err(error) = std::fs::write(&settings, contents) {
                panic!("writing settings: {error}");
            }
            let mut tick = base_tick();
            tick.claude_hooks = Ok((settings.clone(), claude_hook_binary_rows(&settings)));
            integration_block(&render(&tick, None, false), "claude")
        };
        let settings_prose = settings.display().to_string();

        let block = row_for(&settings_naming(&current.display().to_string()));
        assert!(
            block.contains(&format!("  settings: {settings_prose}\n")),
            "{block}"
        );
        assert_eq!(
            block.matches("  hook binary: ").count(),
            1,
            "one binary named twice is one row: {block}"
        );
        assert!(
            block.contains(&format!(
                "  hook binary: {} — present, a current name (named in {settings_prose})\n",
                current.display()
            )),
            "{block}"
        );
        assert!(!block.contains("re-run"), "{block}");

        let block = row_for(&settings_naming(&wrapper.display().to_string()));
        assert!(
            block.contains(&format!(
                "  hook binary: {} — present, not one of this tool's binaries (named in \
                 {settings_prose})\n",
                wrapper.display()
            )),
            "{block}"
        );
        assert!(!block.contains("re-run"), "{block}");

        let missing = dir.path().join("gone").join("gentle");
        let block = row_for(&settings_naming(&missing.display().to_string()));
        assert!(
            block.contains(&format!(
                "  hook binary: {} — missing — nothing at that path, a current name; re-run \
                 `gentle integration install claude` (named in {settings_prose})\n",
                missing.display()
            )),
            "{block}"
        );

        let block = row_for(
            "{\"hooks\": {\"Stop\": [{\"hooks\": [{\"type\": \"command\", \
                              \"command\": \"/usr/bin/somebody-elses-hook\"}]}]}}",
        );
        assert!(
            block.contains(&format!(
                "  hook binary: none — {settings_prose} carries no agentlemancer hook command; \
                 `gentle integration install claude` adds one\n"
            )),
            "{block}"
        );

        let block = row_for("{ not json");
        assert!(
            block.contains(&format!(
                "  hook binary: unknown — could not read the binary out of {settings_prose}: \
                 not JSON: "
            )),
            "{block}"
        );

        if let Err(error) = std::fs::remove_file(&settings) {
            panic!("removing settings: {error}");
        }
        let mut tick = base_tick();
        tick.claude_hooks = Ok((settings.clone(), claude_hook_binary_rows(&settings)));
        let block = integration_block(&render(&tick, None, false), "claude");
        assert!(
            block.contains(&format!(
                "  hook binary: none — nothing at {settings_prose}; `gentle integration install \
                 claude` writes it\n"
            )),
            "{block}"
        );

        tick.claude_hooks = Err("$HOME is not set".to_owned());
        let block = integration_block(&render(&tick, None, false), "claude");
        assert!(
            block.contains("  could not resolve Claude Code's home: $HOME is not set\n"),
            "{block}"
        );
    }

    #[test]
    fn the_claude_block_names_an_install_whose_post_tool_use_is_off_its_matcher() {
        // An install from before the narrowing keeps Claude Code from detaching WebFetch and
        // WebSearch; the block says so with the remedy, and says nothing for a current install.
        let mut tick = base_tick();
        tick.claude_off_matcher = vec!["PostToolUse"];
        let block = integration_block(&render(&tick, None, false), "claude");
        assert!(
            block.contains(
                "  matcher: PostToolUse is installed without its matcher, so Claude Code cannot \
                 move a running WebFetch or WebSearch to the background (\"send now\" cancels it \
                 instead); `gentle integration install claude` narrows it in place\n"
            ),
            "{block}"
        );

        tick.claude_off_matcher = Vec::new();
        let block = integration_block(&render(&tick, None, false), "claude");
        assert!(!block.contains("matcher:"), "{block}");
    }

    #[test]
    fn the_argv_line_is_the_only_thing_read_out_of_a_generated_plugin() {
        // opencode's plugin, its TUI entry and omp's extension all spawn the reporter from one
        // `const ARGV = [...];` line; that line is read, the JavaScript around it is not.
        let dir = temp();
        let current = dir.path().join("agentlemancer");
        if let Err(error) = std::fs::write(&current, b"") {
            panic!("writing the binary: {error}");
        }
        let plugin = dir.path().join("agentlemancer.js");
        let write = |contents: String| {
            if let Err(error) = std::fs::write(&plugin, contents) {
                panic!("writing the plugin: {error}");
            }
            argv_hook_binary_row(plugin.clone()).finding
        };
        let argv = |binary: &str| {
            format!(
                "// agentlemancer-integration v4\n//\n// comment\nimport x from \"y\";\n\nconst \
                 ARGV = {};\nconst EVENTS = [\"a\"];\n",
                serde_json::json!([binary, "hook", "opencode", "--events-root", "/d/events"])
            )
        };
        assert_eq!(
            write(argv(&current.display().to_string())),
            HookBinaryFinding::Named {
                binary: current.clone(),
                present: true,
                name: BinaryName::Current,
            }
        );
        assert_eq!(
            write(argv("/nowhere/gentleman")),
            HookBinaryFinding::Named {
                binary: PathBuf::from("/nowhere/gentleman"),
                present: false,
                name: BinaryName::Other,
            }
        );
        assert_eq!(
            write("// marker\nconst ARGV = \"not an array\";\n".to_owned()),
            HookBinaryFinding::Unknown {
                reason: "the ARGV line is not a JSON array of strings: invalid type: string \
                         \"not an array\", expected a sequence at line 1 column 14"
                    .to_owned()
            }
        );
        assert_eq!(
            write("// marker\nconst ARGV = [];\n".to_owned()),
            HookBinaryFinding::Unknown {
                reason: "the ARGV array is empty".to_owned()
            }
        );
        assert_eq!(
            write("// marker\nexport default {};\n".to_owned()),
            HookBinaryFinding::Unknown {
                reason: "no `const ARGV = [...]` line to read the binary from".to_owned()
            }
        );
        if let Err(error) = std::fs::remove_file(&plugin) {
            panic!("removing the plugin: {error}");
        }
        assert_eq!(
            argv_hook_binary_row(plugin.clone()).finding,
            HookBinaryFinding::NoArtifact
        );
        assert_eq!(
            argv_hook_binary_row(dir.path().to_path_buf()).finding,
            match std::fs::read_to_string(dir.path()) {
                Ok(_) => panic!("a directory never reads as a string"),
                Err(error) => HookBinaryFinding::Unknown {
                    reason: error.to_string()
                },
            },
            "a directory in the way is unknown, never absent"
        );
    }

    #[test]
    fn the_opencode_and_omp_blocks_carry_one_hook_binary_row_per_artifact() {
        // ADR-0046 door 1: when nothing is there, one row names the path install would write;
        // an installed artifact's row reads the binary its argv names.
        let dir = temp();
        let extensions = dir.path().join("extensions");
        if let Err(error) = std::fs::create_dir_all(&extensions) {
            panic!("creating extensions: {error}");
        }
        let rows = omp_hook_binary_rows(dir.path());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].artifact, extensions.join("agentlemancer.js"));
        assert_eq!(rows[0].finding, HookBinaryFinding::NoArtifact);

        let extension = extensions.join("agentlemancer.js");
        if let Err(error) = std::fs::write(
            &extension,
            "// agentlemancer-integration omp-v2\nconst ARGV = [\"/old/gentle\",\"hook\",\"omp\"];\n",
        ) {
            panic!("writing the extension: {error}");
        }
        let rows = omp_hook_binary_rows(dir.path());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].artifact, extension);
        assert_eq!(
            rows[0].finding,
            HookBinaryFinding::Named {
                binary: PathBuf::from("/old/gentle"),
                present: false,
                name: BinaryName::Current,
            }
        );
        let mut out = String::new();
        render_hook_binary_rows(&mut out, "extension binary", &rows, HarnessKind::Omp);
        assert_eq!(
            out,
            format!(
                "  extension binary: /old/gentle — missing — nothing at that path, a current name; \
                 re-run `gentle integration install omp` (named in {})\n",
                extension.display()
            )
        );

        let mut tick = base_tick();
        tick.opencode_hook_binaries = vec![HookBinaryRow {
            artifact: PathBuf::from("/config/opencode/plugins/agentlemancer.js"),
            finding: HookBinaryFinding::Named {
                binary: PathBuf::from("/usr/local/bin/gentle"),
                present: true,
                name: BinaryName::Current,
            },
        }];
        let block = integration_block(&render(&tick, None, false), "opencode");
        assert!(
            block.contains(
                "  hook binary: /usr/local/bin/gentle — present, a current name (named in \
                 /config/opencode/plugins/agentlemancer.js)\n"
            ),
            "{block}"
        );
    }
}

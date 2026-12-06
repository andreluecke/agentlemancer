//! **Finder v2b, spell-targeting** (`ADR-0017`) as a spec: what `ctrl-t` arms, what `esc` takes
//! off, what the banner and the picker draw, what a touched pane resolves to, and what a cast
//! becomes — an `Intent` aimed at a pane, or a refusal that names the program and shakes.
//!
//! Pure tests — no terminal beyond `TestBackend`, no I/O, no temp dirs. The fixture is one
//! sidebar-shaped `Derived` over a Catalog wider than it, plus a handful of panes with occupants,
//! because every claim here is about the join between the two.

use std::path::PathBuf;

use agentlemancer_core::domain::{
    AttributedProcess, Card, CardId, CardLineage, CardState, Crypt, CryptId, HarnessKind, PaneId,
    Placement, SessionId, Standing, StateReason, TabId, TickId, Timestamp, TrackingState,
    VerifiedPane, WindowId,
};
use agentlemancer_core::finder::Enrichment;
use agentlemancer_core::lexicon::{Phrase, Term, Words};
use agentlemancer_core::plan::{ConfirmationDefault, Intent};
use agentlemancer_core::ports::{PaneObservation, Pid, SHADOWREALM_WORKSPACE, TtyName};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{
    ActionOutcome, CatalogEntry, CatalogView, CockpitFacts, EscapeLayer, FinderPick, FlashTone,
    KeyCode, KeyEvent, KeyModifiers, KeyOutcome, MouseButton, MouseEvent, MouseEventKind, Notices,
    Overlay, PaneOccupant, StateSince, TargetMode, UiState, UiView, cast_at, draw, escape_layer,
    handle_key, handle_mouse, touched_pane,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

const TICK: u64 = 7;
const PROJ: &str = "/w/proj";
const REFRESHED: i64 = 1_700_000_000_000;

/// agentlemancer's own pane, which may never be a destination.
const OWN: u64 = 1;
/// A bare idle shell — the costless case.
const SHELL: u64 = 2;
/// Somebody's editor — refused, by name.
const EDITOR: u64 = 3;
/// A Raised Session's own pane — eligible, because its Card is the way back.
const RAISED: u64 = 4;
/// A shell with a job under it — refused, naming both.
const BUSY: u64 = 5;
/// A pane parked in the Shadowrealm — never offered and never touched.
const PARKED: u64 = 6;

// ---- fixture -----------------------------------------------------------------------------------

fn claude(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn typed(ch: char) -> KeyEvent {
    key(KeyCode::Char(ch))
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn card(id: CardId, state: CardState, title: &str, pane: Option<u64>) -> Card {
    Card {
        id,
        state,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: pane.map(|pane| VerifiedPane::for_test(PaneId::new(pane), TickId::new(TICK))),
        agent: None,
        title: title.to_owned(),
        folder: PathBuf::from(PROJ),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

fn entry(id: CardId, title: &str, standing: Option<Standing>) -> CatalogEntry {
    CatalogEntry {
        id,
        title: title.to_owned(),
        alias: None,
        folder: PathBuf::from(PROJ),
        last_active: Some(Timestamp::new(REFRESHED - 1_000)),
        standing,
        superseded: false,
    }
}

fn pane(id: u64, active: bool) -> PaneObservation {
    PaneObservation {
        pane: PaneId::new(id),
        tab: TabId::new(id),
        window: WindowId::new(0),
        workspace: if id == PARKED {
            SHADOWREALM_WORKSPACE.to_owned()
        } else {
            "default".to_owned()
        },
        cwd: Some(PathBuf::from(PROJ)),
        tty: Some(TtyName::new(format!("/dev/ttys{id:03}"))),
        tab_title: None,
        is_active: active,
        pane_title: None,
        is_zoomed: false,
    }
}

fn occupant(id: u64, harness: Option<HarnessKind>, commands: &[&str]) -> PaneOccupant {
    PaneOccupant {
        pane: PaneId::new(id),
        harness,
        card_title: None,
        command: match commands {
            [only] => Some((*only).to_owned()),
            _ => None,
        },
        commands: commands.iter().map(|word| (*word).to_owned()).collect(),
    }
}

struct Fixture {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    panes: Vec<PaneObservation>,
    occupants: Vec<PaneOccupant>,
    since: StateSince,
}

impl Fixture {
    fn new() -> Self {
        let derived = Derived {
            tick: TickId::new(TICK),
            crypts: vec![Crypt {
                id: CryptId::new(PathBuf::from(PROJ)),
                title: "proj".to_owned(),
                cards: vec![claude("s-live"), claude("s-dead")],
                kind: agentlemancer_core::domain::CryptKind::Folder,
                hidden: false,
                chambers: Vec::new(),
            }],
            cards: vec![
                card(claude("s-live"), CardState::Idle, "parser rewrite", None),
                card(claude("s-dead"), CardState::Dead, "docs pass", None),
                // The Session sitting in `RAISED`, which is what makes that pane eligible.
                card(
                    claude("s-here"),
                    CardState::Busy,
                    "in the pane",
                    Some(RAISED),
                ),
            ],
            hidden_crypts: Vec::new(),
        };
        let catalog = CatalogView {
            entries: vec![
                entry(claude("s-live"), "parser rewrite", Some(Standing::Raised)),
                entry(claude("s-dead"), "docs pass", Some(Standing::Raised)),
                entry(claude("s-here"), "in the pane", Some(Standing::Raised)),
            ],
            skipped: Vec::new(),
            refreshed_at: Some(Timestamp::new(REFRESHED)),
            home: None,
            enrichment: Enrichment::new(),
        };
        Self {
            derived,
            tracking: TrackingState::default(),
            catalog,
            notices: Notices::none(),
            // `OWN` is active — the user is typing in the sidebar — and so is `RAISED`, which is
            // therefore in the ignored set and cannot be touched without leaving and returning.
            panes: vec![
                pane(OWN, true),
                pane(SHELL, false),
                pane(EDITOR, false),
                pane(RAISED, true),
                pane(BUSY, false),
                pane(PARKED, false),
            ],
            occupants: vec![
                occupant(OWN, None, &["agentlemancer"]),
                occupant(SHELL, None, &["-zsh"]),
                occupant(EDITOR, None, &["hx"]),
                occupant(RAISED, Some(HarnessKind::ClaudeCode), &["claude"]),
                occupant(BUSY, None, &["zsh", "psql"]),
                occupant(PARKED, None, &["-zsh"]),
            ],
            since: StateSince::default(),
        }
    }

    fn view(&self) -> UiView<'_> {
        UiView {
            derived: &self.derived,
            tracking: &self.tracking,
            catalog: &self.catalog,
            notices: &self.notices,
            panes: &self.panes,
            own_pane: Some(PaneId::new(OWN)),
            occupants: &self.occupants,
            since: &self.since,
            now: None,
            cockpit: &CockpitFacts::EMPTY,
        }
    }

    /// Marks `pane` active and every other non-`OWN` pane inactive — one focus change, as a tick
    /// would observe it.
    fn focus(&mut self, pane: u64) {
        for observed in &mut self.panes {
            if observed.pane != PaneId::new(OWN) {
                observed.is_active = observed.pane == PaneId::new(pane);
            }
        }
    }

    /// Adds a pane that did not exist when the arming happened, **inactive** — so the only rule
    /// that can refuse it later is "it was not born before the arming".
    ///
    /// `split-pane`'s own shape leaves a newcomer active, which is what [`Self::spawn_pane`]
    /// mimics; this is the harder case, and it is the one that isolates the clause.
    fn spawn_pane_inactive(&mut self, id: u64) {
        let mut born = pane(id, false);
        "default".clone_into(&mut born.workspace);
        self.panes.push(born);
        self.occupants.push(occupant(id, None, &["-zsh"]));
    }

    /// Adds a pane that did not exist when the arming happened — `split-pane`'s own shape, which
    /// leaves its newcomer **active**.
    fn spawn_pane(&mut self, id: u64) {
        let mut born = pane(id, true);
        "default".clone_into(&mut born.workspace);
        self.panes.push(born);
        self.occupants.push(occupant(id, None, &["-zsh"]));
    }
}

/// One quiet tick: the arming observes `fixture`, and then `fixture` is mutated and observed
/// again — which is the only way an inactive→active transition can exist at all.
fn settle(ui: &mut UiState, fixture: &Fixture) {
    ui.observe_panes(&fixture.panes);
}

impl Fixture {
    /// Every pane inactive except agentlemancer's own — the state a user is in while typing into the
    /// Finder, and the baseline a genuine focus is a transition away from.
    fn nobody_focused(&mut self) {
        for observed in &mut self.panes {
            observed.is_active = observed.pane == PaneId::new(OWN);
        }
    }
}

/// A Finder open with `session` armed, through the real keys.
fn armed_finder(fixture: &Fixture, session: &str) -> UiState {
    let mut ui = UiState::new();
    assert_eq!(
        handle_key(typed('f'), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    select(&mut ui, session);
    assert_eq!(
        handle_key(ctrl('t'), &mut ui, &fixture.view()),
        KeyOutcome::Handled,
        "`ctrl-t` arms"
    );
    ui
}

/// Steps the open Finder's selection down until it names `session` — through the real `↓` key,
/// because a test that reached past the key handler would be testing a different surface.
fn select(ui: &mut UiState, session: &str) {
    let fixture = Fixture::new();
    let wanted = claude(session);
    // Walk to the top first, then down: the Finder's order is the query's
    // (`selection follows identity; ranking follows the query`), so a helper that only stepped
    // forward would depend on where the previous gesture happened to leave the caret.
    while handle_key(key(KeyCode::Up), ui, &fixture.view()) != KeyOutcome::Ignored {}
    for _ in 0..16 {
        if finder(ui).1.as_ref() == Some(&wanted) {
            return;
        }
        if handle_key(key(KeyCode::Down), ui, &fixture.view()) == KeyOutcome::Ignored {
            break;
        }
    }
    panic!(
        "{session} is not a row of this Finder; selection is {:?}",
        finder(ui).1
    );
}

/// The Finder overlay's query, selection and scope.
fn finder(ui: &UiState) -> (String, Option<CardId>) {
    match ui.overlay() {
        Overlay::Finder {
            query, selected, ..
        } => (
            query.clone(),
            selected.as_ref().map(|pick| match pick {
                FinderPick::Session(id) => id.clone(),
                FinderPick::Crypt(crypt) => {
                    panic!("the fixture hides no project, yet the Finder picked {crypt:?}")
                }
            }),
        ),
        other => panic!("the Finder is not open: {other:?}"),
    }
}

fn render(fixture: &Fixture, ui: &UiState, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height))
        .unwrap_or_else(|_| panic!("a TestBackend terminal"));
    terminal
        .draw(|frame| draw(frame, &fixture.view(), ui))
        .unwrap_or_else(|_| panic!("a frame"));
    let buffer = terminal.backend().buffer().clone();
    (0..buffer.area.height)
        .map(|row| {
            (0..buffer.area.width)
                .map(|col| buffer[(col, row)].symbol().to_owned())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The one rendered line holding `needle`, or a panic naming what was on screen instead — so a
/// row-level assertion compares a row rather than a whole frame.
fn row_named<'a>(frame: &'a str, needle: &str) -> &'a str {
    frame
        .lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no line holding {needle:?} in\n{frame}"))
}

fn flash(ui: &UiState) -> (&str, FlashTone) {
    let flash = ui.flash().unwrap_or_else(|| panic!("a flash"));
    (flash.text.full.as_str(), flash.tone)
}

// ---- arming ------------------------------------------------------------------------------------

#[test]
fn ctrl_t_arms_the_selected_session_and_leaves_the_finder_open() {
    let fixture = Fixture::new();
    let ui = armed_finder(&fixture, "s-live");

    assert!(matches!(ui.overlay(), Overlay::Finder { .. }), "still open");
    let armed = ui.armed().unwrap_or_else(|| panic!("a Session is armed"));
    assert_eq!(armed.card(), Some(&claude("s-live")));
    assert_eq!(
        armed.mode(),
        &TargetMode::Touch,
        "arming starts in touch-to-target; `enter` is what opens the picker"
    );
}

#[test]
fn arming_keeps_the_query_the_user_typed() {
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _ = handle_key(typed('f'), &mut ui, &fixture.view());
    let _ = handle_key(typed('p'), &mut ui, &fixture.view());
    let _ = handle_key(ctrl('t'), &mut ui, &fixture.view());

    let (query, _selected) = finder(&ui);
    assert_eq!(
        query, "p",
        "arming changes nothing about what the Finder shows"
    );
}

#[test]
fn ctrl_t_on_another_row_re_arms_rather_than_queueing() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    select(&mut ui, "s-dead");
    let _ = handle_key(ctrl('t'), &mut ui, &fixture.view());

    assert_eq!(
        ui.armed().unwrap_or_else(|| panic!("armed")).card(),
        Some(&claude("s-dead")),
        "two armed Sessions and one pointing gesture is a question the user did not ask"
    );
}

#[test]
fn ctrl_t_with_nothing_selected_says_so_and_arms_nothing() {
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _ = handle_key(typed('f'), &mut ui, &fixture.view());
    // A query nothing matches, so the Finder has no selection at all.
    for ch in "zzzz".chars() {
        let _ = handle_key(typed(ch), &mut ui, &fixture.view());
    }
    let outcome = handle_key(ctrl('t'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert!(ui.armed().is_none());
    let (_text, tone) = flash(&ui);
    assert_eq!(
        tone,
        FlashTone::Unavailable,
        "nothing ran and nothing changed, so it is never a failure"
    );
}

#[test]
fn the_banner_names_the_armed_session() {
    let fixture = Fixture::new();
    let ui = armed_finder(&fixture, "s-live");

    let frame = render(&fixture, &ui, 40, 24);
    assert!(
        frame.contains(Term::Armed.display(ui.words())) && frame.contains("parser rewrite"),
        "the banner must name what is armed:\n{frame}"
    );
}

#[test]
fn the_banner_reads_in_the_plain_vocabulary_too() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    ui.set_mode(agentlemancer_ui::ThemeMode::Plain);

    let frame = render(&fixture, &ui, 40, 24);
    assert!(
        frame.contains("picked"),
        "the plain column says what it means rather than the necromancer word:\n{frame}"
    );
}

#[test]
fn a_title_carrying_a_control_byte_is_scrubbed_before_it_is_ever_remembered() {
    // Wave 30's incident, on a new surface: another program's file must never speak escape
    // sequences to our terminal. Scrubbed once, where the title stops being a row's text and
    // becomes remembered state (`Armed::title`).
    let mut ui = UiState::new();
    ui.arm(
        agentlemancer_ui::ArmedSubject::Card(claude("s-live")),
        "before\u{1b}]0;pwned\u{7}after\nnext",
        &[],
    );

    let title = ui.armed().unwrap_or_else(|| panic!("armed")).title();
    assert!(
        !title.chars().any(char::is_control),
        "no control character may survive: {title:?}"
    );
    assert_eq!(title, "before]0;pwnedafter next");
}

#[test]
fn the_banner_scrub_is_wave_30s_own_and_drops_bidi_format_characters_too() {
    // R6. The banner's first scrubber filtered `char::is_control` and nothing else, which let
    // every bidi override through — the characters that make a title render as words it does not
    // contain. A second, weaker copy of a security rule is how the first one stops being true.
    let mut ui = UiState::new();
    ui.arm(
        agentlemancer_ui::ArmedSubject::Card(claude("s-live")),
        "safe\u{202E}drawkcab\u{202C} and \u{2066}isolated\u{2069}",
        &[],
    );

    let title = ui.armed().unwrap_or_else(|| panic!("armed")).title();
    for ch in [
        '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}',
        '\u{2068}', '\u{2069}', '\u{200E}', '\u{200F}',
    ] {
        assert!(!title.contains(ch), "{ch:?} survived: {title:?}");
    }
    assert_eq!(title, "safedrawkcab and isolated");
}

#[test]
fn the_banner_scrub_keeps_the_zero_width_joiner_so_emoji_survive() {
    // The carve-out the shared scrubber is built around: `Cf` also holds ZWJ, and dropping that
    // would break an emoji sequence a user legitimately named a Session with.
    let mut ui = UiState::new();
    ui.arm(
        agentlemancer_ui::ArmedSubject::Card(claude("s-live")),
        "\u{1F468}\u{200D}\u{1F4BB} ship it",
        &[],
    );

    assert_eq!(
        ui.armed().unwrap_or_else(|| panic!("armed")).title(),
        "\u{1F468}\u{200D}\u{1F4BB} ship it"
    );
}

// ---- layered esc -------------------------------------------------------------------------------

#[test]
fn escape_layers_are_one_press_each() {
    let mut ui = UiState::new();
    assert_eq!(escape_layer(ui.armed()), EscapeLayer::CloseFinder);

    ui.arm(
        agentlemancer_ui::ArmedSubject::Card(claude("s-live")),
        "t",
        &[],
    );
    assert_eq!(escape_layer(ui.armed()), EscapeLayer::Disarm);

    ui.set_target_mode(TargetMode::Picker { selected: None });
    assert_eq!(escape_layer(ui.armed()), EscapeLayer::ClosePicker);
}

#[test]
fn esc_peels_picker_then_arming_then_the_finder_and_never_two_at_once() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());
    assert!(matches!(
        ui.armed().unwrap_or_else(|| panic!("armed")).mode(),
        TargetMode::Picker { .. }
    ));

    let _ = handle_key(key(KeyCode::Esc), &mut ui, &fixture.view());
    assert_eq!(
        ui.armed().unwrap_or_else(|| panic!("still armed")).mode(),
        &TargetMode::Touch,
        "closing the picker must not also disarm: the user may still want to point with a mouse"
    );

    let _ = handle_key(key(KeyCode::Esc), &mut ui, &fixture.view());
    assert!(ui.armed().is_none(), "the second press disarms");
    assert!(
        matches!(ui.overlay(), Overlay::Finder { .. }),
        "and leaves the Finder, with its query, exactly where it was"
    );

    let _ = handle_key(key(KeyCode::Esc), &mut ui, &fixture.view());
    assert!(matches!(ui.overlay(), Overlay::None), "the third closes it");
}

#[test]
fn closing_the_finder_any_other_way_also_disarms() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    ui.close_overlay();

    assert!(
        ui.armed().is_none(),
        "an arming belongs to the Finder that made it, and there is no surface outside it that \
         could show a user what they are still pointing"
    );
}

#[test]
fn opening_any_other_overlay_disarms_structurally() {
    let mut ui = UiState::new();
    ui.arm(
        agentlemancer_ui::ArmedSubject::Card(claude("s-live")),
        "t",
        &[],
    );
    ui.arm_confirmation(agentlemancer_core::plan::Confirmation {
        on_confirm: Intent::Jump {
            card: claude("s-live"),
        },
        reason: agentlemancer_core::plan::ConfirmationReason::SlayLive {
            card: claude("s-live"),
            state: CardState::Idle,
            process: AttributedProcess::for_test(
                Pid::new(4321),
                TickId::new(TICK),
                HarnessKind::ClaudeCode,
            ),
            title: "parser rewrite".to_owned(),
        },
        default: ConfirmationDefault::Yes,
    });

    assert!(ui.armed().is_none());
}

// ---- touch-to-target ---------------------------------------------------------------------------

#[test]
fn a_pane_focused_after_arming_is_the_touch() {
    let mut fixture = Fixture::new();
    fixture.nobody_focused();
    let ui = armed_finder(&fixture, "s-live");
    fixture.focus(SHELL);

    assert_eq!(
        touched_pane(
            ui.armed().unwrap_or_else(|| panic!("armed")),
            &fixture.view()
        ),
        Some(PaneId::new(SHELL))
    );
}

#[test]
fn a_pane_already_active_when_the_arming_happened_is_ignored_not_refused() {
    let fixture = Fixture::new();
    let ui = armed_finder(&fixture, "s-live");

    // `RAISED` is active in the untouched fixture, so it was in the ignored set at arm time — and
    // is therefore not a touch even though it is otherwise a perfectly eligible destination.
    assert_eq!(
        touched_pane(
            ui.armed().unwrap_or_else(|| panic!("armed")),
            &fixture.view()
        ),
        None,
        "no instant self-target: agentlemancer cannot know which tab-active pane the user was looking \
         at, so it ignores all of them"
    );
}

#[test]
fn agentlemancers_own_pane_is_never_the_touch() {
    let mut fixture = Fixture::new();
    // Arm while the sidebar is *not* active, so a genuine transition exists for it and only the
    // own-pane rule can keep it out.
    fixture.nobody_focused();
    fixture.panes[0].is_active = false;
    let ui = armed_finder(&fixture, "s-live");
    fixture.panes[0].is_active = true;

    assert_eq!(
        touched_pane(
            ui.armed().unwrap_or_else(|| panic!("armed")),
            &fixture.view()
        ),
        None,
        "arming happens in the sidebar; without this it would instantly target itself"
    );
}

#[test]
fn a_pane_in_the_shadowrealm_is_never_the_touch() {
    let mut fixture = Fixture::new();
    fixture.nobody_focused();
    let ui = armed_finder(&fixture, "s-live");
    fixture.focus(PARKED);

    assert_eq!(
        touched_pane(
            ui.armed().unwrap_or_else(|| panic!("armed")),
            &fixture.view()
        ),
        None,
        "a pane the user cannot see is not a pane they focused"
    );
}

#[test]
fn an_ineligible_pane_is_still_a_touch_because_missing_is_not_the_same_as_not_pointing() {
    // Eligibility is `cast_at`'s question, not this one's: a user who focuses their editor
    // pointed at it, and must be told why it cannot be taken rather than silently ignored.
    let mut fixture = Fixture::new();
    fixture.nobody_focused();
    let ui = armed_finder(&fixture, "s-live");
    fixture.focus(EDITOR);

    assert_eq!(
        touched_pane(
            ui.armed().unwrap_or_else(|| panic!("armed")),
            &fixture.view()
        ),
        Some(PaneId::new(EDITOR))
    );
}

#[test]
fn a_pane_that_did_not_exist_when_the_arming_happened_can_never_be_a_touch() {
    // B2, the defect QA drove live: a brand-new pane — spawned by `split-pane`, which leaves its
    // newcomer ACTIVE, and never focused by anybody — completed a cast and Banished a bystander
    // with zero user gesture. "Not in the arm snapshot" is not evidence of a focus.
    //
    // The pane is spawned **inactive** and activated on a later, quiet tick, which is the shape
    // that isolates this clause: every other condition is satisfied — the tick is quiet, the
    // transition is real, the pane is pickable — and only "it was not there when you armed"
    // refuses. Spawning it active would be caught by the transition rule instead, and the pin
    // would pass with this clause deleted.
    let mut fixture = Fixture::new();
    fixture.nobody_focused();
    let mut ui = armed_finder(&fixture, "s-live");
    fixture.spawn_pane_inactive(77);
    settle(&mut ui, &fixture);
    fixture.focus(77);

    assert_eq!(
        touched_pane(
            ui.armed().unwrap_or_else(|| panic!("armed")),
            &fixture.view()
        ),
        None,
        "a pane the user never focused can never be cast at"
    );
}

#[test]
fn a_pane_born_active_is_not_a_touch_either() {
    // The shape QA actually drove: `split-pane` leaves its newcomer active, so the pane arrives
    // already looking like a focus.
    let mut fixture = Fixture::new();
    fixture.nobody_focused();
    let mut ui = armed_finder(&fixture, "s-live");
    fixture.spawn_pane(78);
    settle(&mut ui, &fixture);

    assert_eq!(
        touched_pane(
            ui.armed().unwrap_or_else(|| panic!("armed")),
            &fixture.view()
        ),
        None
    );
}

#[test]
fn a_tick_whose_pane_set_changed_casts_nothing_at_all() {
    // B2's churn rule. `WezTerm` activates a neighbour when a pane closes and leaves a newcomer
    // active when a pane splits, so a tick whose shape moved cannot tell a person's focus from the
    // mux's own bookkeeping. Suppressing the whole tick closes that class without enumerating it.
    let mut fixture = Fixture::new();
    fixture.nobody_focused();
    let ui = armed_finder(&fixture, "s-live");
    // A genuine focus AND a structural change in the same tick.
    fixture.focus(SHELL);
    fixture.spawn_pane(78);

    assert_eq!(
        touched_pane(
            ui.armed().unwrap_or_else(|| panic!("armed")),
            &fixture.view()
        ),
        None,
        "the accepted cost: a genuine focus during a churn tick is missed, and the picker is the \
         remedy"
    );
}

#[test]
fn a_pane_that_vanished_also_suppresses_the_tick() {
    let mut fixture = Fixture::new();
    fixture.nobody_focused();
    let ui = armed_finder(&fixture, "s-live");
    fixture.focus(SHELL);
    fixture.panes.retain(|pane| pane.pane != PaneId::new(BUSY));

    assert_eq!(
        touched_pane(
            ui.armed().unwrap_or_else(|| panic!("armed")),
            &fixture.view()
        ),
        None
    );
}

#[test]
fn a_pane_that_stays_active_across_ticks_is_not_touched_twice() {
    // A level is not a transition. Without this, one focus would keep being a "touch" for as long
    // as the user left that pane focused.
    let mut fixture = Fixture::new();
    fixture.nobody_focused();
    let mut ui = armed_finder(&fixture, "s-live");
    fixture.focus(SHELL);
    assert_eq!(
        touched_pane(
            ui.armed().unwrap_or_else(|| panic!("armed")),
            &fixture.view()
        ),
        Some(PaneId::new(SHELL))
    );

    settle(&mut ui, &fixture);

    assert_eq!(
        touched_pane(
            ui.armed().unwrap_or_else(|| panic!("armed")),
            &fixture.view()
        ),
        None,
        "the transition already happened; a level cannot be it a second time"
    );
}

// ---- the cast ----------------------------------------------------------------------------------

#[test]
fn casting_a_living_session_moves_its_pane_to_the_target() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");

    let outcome = cast_at(&mut ui, &fixture.view(), PaneId::new(SHELL));

    assert_eq!(
        outcome,
        KeyOutcome::Act(Intent::Call {
            card: claude("s-live"),
            placement: Placement::AtPane(PaneId::new(SHELL)),
        }),
        "casting is not a new verb: it is Call, aimed"
    );
}

#[test]
fn casting_a_dead_session_resurrects_it_there_and_never_pre_confirms() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-dead");

    let outcome = cast_at(&mut ui, &fixture.view(), PaneId::new(SHELL));

    assert_eq!(
        outcome,
        KeyOutcome::Act(Intent::Resurrect {
            card: claude("s-dead"),
            placement: Placement::AtPane(PaneId::new(SHELL)),
            confirmed: false,
        }),
        "`confirmed: true` only ever comes back through a Confirmation the shell armed"
    );
}

#[test]
fn an_emitted_cast_stays_armed_until_its_outcome_settles_it() {
    // B3. Eligibility is only the FIRST of three defence lines: `plan`'s `TargetUnobserved` and
    // the mux's own orphan guard both answer after this `Intent` has left. Disarming here left
    // those refusals landing on a plain Finder with the user's intent already thrown away — QA
    // reproduced exactly that.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let outcome = cast_at(&mut ui, &fixture.view(), PaneId::new(SHELL));

    assert!(matches!(outcome, KeyOutcome::Act(_)));
    assert!(
        ui.armed().is_some(),
        "the arming survives the keystroke; it is the outcome that clears it"
    );
}

#[test]
fn a_landed_cast_clears_the_arming_and_leaves_the_finder_open() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = cast_at(&mut ui, &fixture.view(), PaneId::new(SHELL));

    ui.settle_cast(true);

    assert!(ui.armed().is_none(), "one cast per arming");
    assert!(
        matches!(ui.overlay(), Overlay::Finder { .. }),
        "cast A into pane 1, then B into pane 2, with no reopen in between"
    );
}

#[test]
fn a_cast_refused_after_it_was_emitted_stays_armed_and_shakes() {
    // B3's second half: a plan-level or mux-level refusal must land on a Finder that still knows
    // what the user was pointing.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = cast_at(&mut ui, &fixture.view(), PaneId::new(SHELL));

    ui.settle_cast(false);

    assert!(
        ui.armed().is_some(),
        "a refused target stays armed at every defence line, not only the first"
    );
    assert_eq!(
        ui.shake()
            .unwrap_or_else(|| panic!("a refused cast shakes"))
            .card(),
        Some(&claude("s-live"))
    );
}

#[test]
fn settling_a_cast_nobody_started_changes_nothing() {
    // Total, and it has to be: a tick-observed touch and a picker `enter` both route through
    // `settle_cast`, and neither may settle a cast the other started.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");

    ui.settle_cast(true);

    assert!(
        ui.armed().is_some(),
        "no Intent was emitted for this arming, so there is nothing to settle"
    );
}

#[test]
fn a_raised_sessions_pane_may_be_taken_because_its_card_is_the_way_back() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");

    let outcome = cast_at(&mut ui, &fixture.view(), PaneId::new(RAISED));

    assert!(
        matches!(outcome, KeyOutcome::Act(_)),
        "the Card wears the shadowrealm badge and the come-here gesture brings it out: {outcome:?}"
    );
}

#[test]
fn casting_at_an_editor_is_refused_naming_the_program_and_stays_armed() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");

    let outcome = cast_at(&mut ui, &fixture.view(), PaneId::new(EDITOR));

    assert_eq!(
        outcome,
        KeyOutcome::Handled,
        "nothing ran and nothing moved"
    );
    assert!(
        ui.armed().is_some(),
        "the user missed; their intent did not change"
    );
    let (text, tone) = flash(&ui);
    assert_eq!(tone, FlashTone::Unavailable);
    assert!(
        text.contains("hx"),
        "'that pane is not eligible' tells a user nothing they can act on: {text}"
    );
}

#[test]
fn casting_at_a_shell_with_a_job_in_it_names_the_job() {
    // Amended by B1: the refusal names what a Banish would *hide*. A shell is never that, and
    // neither is the prompt's own daemon.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");

    let _ = cast_at(&mut ui, &fixture.view(), PaneId::new(BUSY));

    let (text, _tone) = flash(&ui);
    assert!(
        text.contains("psql"),
        "the refusal must name what taking the pane would hide: {text}"
    );
}

#[test]
fn casting_at_a_real_machines_idle_shell_pane_is_permitted() {
    // B1, at the UI seam: the measured shape (four `zsh` plus powerlevel10k's git daemon) was
    // refused on every pane of the author's machine before the prompt-helper carve-out.
    let mut fixture = Fixture::new();
    fixture.occupants = vec![occupant(
        SHELL,
        None,
        &["zsh", "zsh", "zsh", "zsh", "gitstatusd-darwi"],
    )];
    let mut ui = armed_finder(&fixture, "s-live");

    let outcome = cast_at(&mut ui, &fixture.view(), PaneId::new(SHELL));

    assert!(
        matches!(outcome, KeyOutcome::Act(_)),
        "an idle p10k shell pane is costless: {outcome:?}"
    );
}

#[test]
fn casting_a_session_at_the_pane_it_is_already_in_is_refused_in_its_own_words() {
    // B4. Without this the gesture fell through to the mux's orphan guard, whose refusal is
    // written for the **Portal** — QA saw "already in the Portal's own tab" in a playground with
    // no Portal designated at all.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-here");

    let outcome = cast_at(&mut ui, &fixture.view(), PaneId::new(RAISED));

    assert_eq!(
        outcome,
        KeyOutcome::Handled,
        "nothing ran and nothing moved"
    );
    let (text, tone) = flash(&ui);
    assert_eq!(tone, FlashTone::Unavailable);
    assert!(
        text.contains("already"),
        "it must say what actually happened: {text}"
    );
    assert!(
        !text.contains("Portal") && !text.contains("landing pane"),
        "and must never name a mechanism the user did not use: {text}"
    );
    assert!(ui.armed().is_some(), "and it must not disarm");
}

#[test]
fn no_cast_refusal_carries_a_run_of_spaces() {
    // D6. `already_there` was written with a wrapped string literal whose continuation was not
    // escaped, so both vocabularies rendered fourteen literal spaces mid-sentence. Nothing in the
    // wording assertions could see it — they check which words are present, and a space run is an
    // absence of one. This checks the shape of every sentence the cast can refuse with, in both
    // vocabularies, so the next wrapped literal cannot do it again quietly.
    let fixture = Fixture::new();
    for words in [Words::Necromancer, Words::Plain] {
        for (session, target) in [
            ("s-here", RAISED), // already there
            ("s-live", EDITOR), // one program
            ("s-live", BUSY),   // a shell with a job
        ] {
            let mut ui = armed_finder(&fixture, session);
            ui.set_mode(match words {
                Words::Plain => agentlemancer_ui::ThemeMode::Plain,
                Words::Necromancer => agentlemancer_ui::ThemeMode::Immersive,
            });
            let _ = cast_at(&mut ui, &fixture.view(), PaneId::new(target));

            let (text, _tone) = flash(&ui);
            assert!(
                !text.contains("  "),
                "{words:?} refusing {session} at pane {target} runs spaces together: {text:?}"
            );
        }
    }
}

#[test]
fn a_refused_cast_shakes_the_armed_row() {
    // Wave 31's lesson: a row that can be refused must be able to shake, or a refusal whose words
    // have already been spent under `hints = "once"` has no visible half left at all.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = cast_at(&mut ui, &fixture.view(), PaneId::new(EDITOR));

    let shake = ui
        .shake()
        .unwrap_or_else(|| panic!("a refused cast shakes"));
    assert_eq!(
        shake.card(),
        Some(&claude("s-live")),
        "the shake follows the armed Session"
    );
}

#[test]
fn a_refused_casts_shake_actually_moves_the_frame() {
    // B5, and the reason the test above is not enough: `cast_at` set shake state that **no Finder
    // surface read**. `draw_finder` and `draw_finder_card` never called `ui.shake()`, so the state
    // was true and the screen was identical — wave 31's exact defect, on a new surface.
    //
    // The comparison is shaken-frame against settled-frame rather than against the frame before
    // the refusal: both of these carry the same footer message, so the only thing left that can
    // differ is the nudge itself. It also pins the other half — the nudge is **bounded**, and a
    // Finder that never stopped shaking would be a worse defect than one that never started.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");

    let _ = cast_at(&mut ui, &fixture.view(), PaneId::new(EDITOR));
    let shaken = render(&fixture, &ui, 40, 24);
    ui.advance_shake(agentlemancer_ui::SHAKE_FRAMES);
    let settled = render(&fixture, &ui, 40, 24);

    assert_ne!(
        shaken, settled,
        "a refused cast must nudge something a user can see, not only a field"
    );
}

#[test]
fn the_finder_row_of_the_refused_session_shakes_too() {
    // B5 has **two** surfaces, and one pin covering both would let either regress silently: the
    // banner (always on screen while armed) and the row itself (what the sidebar's own Cards do).
    // This one is the row, isolated by rendering a body tall enough to hold it and comparing the
    // row's own line rather than the whole frame.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = cast_at(&mut ui, &fixture.view(), PaneId::new(EDITOR));

    let shaken_frame = render(&fixture, &ui, 40, 24);
    let shaken = row_named(&shaken_frame, "parser rewrite").to_owned();
    ui.advance_shake(agentlemancer_ui::SHAKE_FRAMES);
    let settled_frame = render(&fixture, &ui, 40, 24);
    let settled = row_named(&settled_frame, "parser rewrite").to_owned();

    assert_ne!(
        shaken, settled,
        "the refused Session's own row must nudge, not only the banner"
    );
}

#[test]
fn the_armed_banner_shakes_too() {
    // B5's other surface, isolated the same way. The banner is the one thing always on screen
    // while armed, so a refused cast whose row has scrolled out of the body would otherwise nudge
    // nothing the user can see.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = cast_at(&mut ui, &fixture.view(), PaneId::new(EDITOR));

    let shaken_frame = render(&fixture, &ui, 40, 24);
    let shaken = row_named(&shaken_frame, Term::Armed.display(ui.words())).to_owned();
    ui.advance_shake(agentlemancer_ui::SHAKE_FRAMES);
    let settled_frame = render(&fixture, &ui, 40, 24);
    let settled = row_named(&settled_frame, Term::Armed.display(ui.words())).to_owned();

    assert_ne!(shaken, settled, "the banner must nudge with its Session");
}

#[test]
fn casting_with_nothing_armed_is_ignored_rather_than_a_panic() {
    // Total: the shell calls this from a tick, and a tick can arrive after the user disarmed.
    let fixture = Fixture::new();
    let mut ui = UiState::new();

    assert_eq!(
        cast_at(&mut ui, &fixture.view(), PaneId::new(SHELL)),
        KeyOutcome::Ignored
    );
}

#[test]
fn a_refusal_reads_in_the_plain_vocabulary_too() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    ui.set_mode(agentlemancer_ui::ThemeMode::Plain);
    let _ = cast_at(&mut ui, &fixture.view(), PaneId::new(EDITOR));

    let (text, _tone) = flash(&ui);
    assert!(
        text.contains("parking") || text.contains("row"),
        "the plain column says the same thing in its own words: {text}"
    );
    assert!(
        !text.contains("Banish") && !text.contains("Card"),
        "and never in the necromancer's: {text}"
    );
}

// ---- the picker --------------------------------------------------------------------------------

#[test]
fn enter_while_armed_opens_the_picker_inside_the_same_overlay() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert!(
        matches!(ui.overlay(), Overlay::Finder { .. }),
        "`Overlay` is a single enum and stays one: no stacking machinery for one case"
    );
    assert!(matches!(
        ui.armed().unwrap_or_else(|| panic!("armed")).mode(),
        TargetMode::Picker { .. }
    ));
}

#[test]
fn the_picker_offers_neither_agentlemancers_own_pane_nor_a_parked_one() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    let frame = render(&fixture, &ui, 40, 30);
    assert!(
        !frame.contains(&format!("pane {OWN}")) && !frame.contains(&format!("pane {PARKED}")),
        "the picker draws exactly what `pickable_panes` offers:\n{frame}"
    );
}

#[test]
fn the_picker_does_not_edit_the_query() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());
    let (before, _) = finder(&ui);

    let outcome = handle_key(typed('x'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Ignored);
    let (after, _) = finder(&ui);
    assert_eq!(
        before, after,
        "a query field that kept taking characters while its rows were off screen would be a \
         field editing something nobody can see"
    );
}

#[test]
fn j_and_k_step_the_picker() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());
    let first = match ui.armed().unwrap_or_else(|| panic!("armed")).mode() {
        TargetMode::Picker { selected } => *selected,
        TargetMode::Touch => panic!("the picker is not open"),
    };

    let _ = handle_key(typed('j'), &mut ui, &fixture.view());
    let second = match ui.armed().unwrap_or_else(|| panic!("armed")).mode() {
        TargetMode::Picker { selected } => *selected,
        TargetMode::Touch => panic!("the picker is not open"),
    };

    assert_ne!(first, second, "`j` moves the highlighted pane");
}

#[test]
fn enter_in_the_picker_casts_at_the_highlighted_pane() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());
    let highlighted = match ui.armed().unwrap_or_else(|| panic!("armed")).mode() {
        TargetMode::Picker { selected } => {
            selected.unwrap_or_else(|| panic!("a pane is highlighted"))
        }
        TargetMode::Touch => panic!("the picker is not open"),
    };

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    match outcome {
        KeyOutcome::Act(Intent::Call { placement, .. }) => {
            assert_eq!(placement, Placement::AtPane(highlighted));
        }
        // The first pickable pane may be an ineligible one, in which case the honest outcome is
        // the refusal — either way the cast went through one function.
        KeyOutcome::Handled => assert!(ui.armed().is_some(), "a refused target stays armed"),
        other => panic!("expected a cast or a refusal, got {other:?}"),
    }
}

// ---- the key line and the banner's own row -----------------------------------------------------

#[test]
fn the_key_line_names_what_enter_and_esc_do_while_armed() {
    let fixture = Fixture::new();
    let ui = armed_finder(&fixture, "s-live");

    let frame = render(&fixture, &ui, 40, 24);
    assert!(
        frame.contains("enter pick a pane")
            && frame.contains(Phrase::FinderActionUnarm.display(ui.words())),
        "the key line must name the verb before it is pressed:\n{frame}"
    );
}

#[test]
fn the_key_line_changes_again_inside_the_picker() {
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    let frame = render(&fixture, &ui, 40, 30);
    assert!(
        frame.contains(Phrase::TargetPickerKeys.display(ui.words())),
        "the picker's own key line:\n{frame}"
    );
}

#[test]
fn the_banner_costs_the_body_one_row_and_never_the_query_line() {
    // The shared layout answer, so a click can never select a card the screen drew elsewhere.
    let tall = ratatui::layout::Rect::new(0, 1, 40, 10);
    let (body, row) = agentlemancer_ui::finder_banner_row(tall, true);
    assert_eq!(body.height, 9);
    assert_eq!(row, Some(10));

    let (unarmed, none) = agentlemancer_ui::finder_banner_row(tall, false);
    assert_eq!(unarmed, tall);
    assert_eq!(none, None);

    let single = ratatui::layout::Rect::new(0, 1, 40, 1);
    let (kept, refused) = agentlemancer_ui::finder_banner_row(single, true);
    assert_eq!(
        (kept, refused),
        (single, None),
        "a banner that cost the query line would hide the thing the user is typing into"
    );
}

#[test]
fn nothing_is_armed_before_ctrl_t_and_the_finder_draws_exactly_as_it_always_did() {
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _ = handle_key(typed('f'), &mut ui, &fixture.view());

    assert!(ui.armed().is_none());
    let frame = render(&fixture, &ui, 40, 24);
    assert!(
        !frame.contains("armed"),
        "an unarmed Finder is byte-for-byte the v2a one:\n{frame}"
    );
}

#[test]
fn an_unavailable_cast_is_never_reported_as_a_failure() {
    // `Failed` says a `Command` ran at a port and did not work. Nothing ran here.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = cast_at(&mut ui, &fixture.view(), PaneId::new(EDITOR));

    match ui.flash().unwrap_or_else(|| panic!("a flash")).tone {
        FlashTone::Unavailable => {}
        other => panic!("a refused target never ran anything: {other:?}"),
    }
    // And the outcome type agrees with the tone.
    let mut probe = UiState::new();
    probe.report(ActionOutcome::Unavailable {
        action: "cast".to_owned(),
        reason: "x".to_owned(),
    });
    assert_eq!(
        probe.flash().unwrap_or_else(|| panic!("a flash")).tone,
        FlashTone::Unavailable
    );
}

#[test]
fn the_picker_binds_no_mouse() {
    // Exactly as the Portal picker binds none — and the honest half is hit-testing: while the
    // picker has the body there are no Finder rows on screen, so any click answer would name a
    // card the frame did not draw.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 2,
        row: 4,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(
        handle_mouse(click, &mut ui, &fixture.view(), 40, 30),
        KeyOutcome::Ignored
    );

    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 2,
        row: 4,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(
        handle_mouse(wheel, &mut ui, &fixture.view(), 40, 30),
        KeyOutcome::Ignored,
        "scrolling a list nobody can see is a gesture with no feedback"
    );
}

#[test]
fn a_click_on_a_finder_row_still_selects_while_merely_armed() {
    // Armed is not the picker: the Finder is still fully usable, which is the pair use case.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");

    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 2,
        row: 3,
        modifiers: KeyModifiers::NONE,
    };
    let outcome = handle_mouse(click, &mut ui, &fixture.view(), 40, 30);
    assert!(
        matches!(outcome, KeyOutcome::Handled | KeyOutcome::Ignored),
        "a click inside an armed Finder selects or does nothing — it never acts: {outcome:?}"
    );
    assert!(ui.armed().is_some(), "and it never disarms");
}

// ---- the layout answers the shell reads --------------------------------------------------------

#[test]
fn the_body_height_the_shell_plans_against_shrinks_while_armed() {
    // R1. `finder_body_height`'s own doc promises "the number the renderer *used*, never a number
    // that looks like it". An armed banner costs the body its last row, so a height that ignored
    // the arming had the shell planning probes against a row nobody drew and anchoring a scroll
    // against a list one row longer than the screen.
    let fixture = Fixture::new();
    let mut plain = UiState::new();
    let _ = handle_key(typed('f'), &mut plain, &fixture.view());
    let unarmed = agentlemancer_ui::finder_body_height(&fixture.view(), &plain, 40, 24);

    let armed = armed_finder(&fixture, "s-live");
    let while_armed = agentlemancer_ui::finder_body_height(&fixture.view(), &armed, 40, 24);

    assert_eq!(
        while_armed,
        unarmed - 1,
        "the banner takes the body's last row, and the shell must be told"
    );
}

#[test]
fn the_body_height_is_zero_while_the_picker_has_the_body() {
    // The picker draws the pane list and **no Finder rows at all**, so the honest number of drawn
    // rows is zero. Anything else would have the shell probing folders for rows off screen.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    assert_eq!(
        agentlemancer_ui::finder_body_height(&fixture.view(), &ui, 40, 24),
        0
    );
}

#[test]
fn the_picker_draws_no_sort_indicator_and_no_count() {
    // R9. `ctrl-s` is `Ignored` while the picker is open and a click on the title row is
    // `Ignored`, so an indicator drawn there would be a control offering a choice it cannot make
    // — "a control that changes nothing is a control that lies" (`ADR-0016`), applied to the
    // state that made it inert. The count goes with it: it is a claim about rows not on screen.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let before = render(&fixture, &ui, 40, 30);
    assert!(
        before.contains(" of "),
        "the count is there unarmed:\n{before}"
    );

    let _ = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());
    let picking = render(&fixture, &ui, 40, 30);

    assert!(
        !picking.contains(" of "),
        "no count while the rows it counts are off screen:\n{picking}"
    );
    for word in ["match", "age", "best", "newest"] {
        assert!(
            !picking.contains(word),
            "no sort indicator while it is inert: {word} in\n{picking}"
        );
    }
}

#[test]
fn the_close_button_stays_live_while_the_picker_is_open() {
    // The other half of R9: it is drawn there, so it must work there. A drawn button that does
    // nothing is the exact defect the sort indicator was removed for.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());
    let frame = render(&fixture, &ui, 40, 30);
    assert!(frame.contains('✕'), "it is drawn:\n{frame}");

    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 39,
        row: 0,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(
        handle_mouse(click, &mut ui, &fixture.view(), 40, 30),
        KeyOutcome::Handled
    );
    assert!(matches!(ui.overlay(), Overlay::None), "so it must work");
}

#[test]
fn the_finder_key_line_teaches_ctrl_t() {
    // R5. Arming had no discoverable spelling anywhere: not on the Finder's own key line, not in
    // the `?` overlay. A gesture nothing names is a gesture nobody finds.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _ = handle_key(typed('f'), &mut ui, &fixture.view());

    let frame = render(&fixture, &ui, 40, 24);
    assert!(frame.contains("ctrl-t"), "{frame}");
    assert!(
        agentlemancer_ui::KEY_HELP
            .iter()
            .any(|entry| entry.keys == "ctrl+t"),
        "and the key map lists it too"
    );
    assert!(
        agentlemancer_ui::key_help(Words::Plain)
            .iter()
            .any(|entry| entry.keys == "ctrl+t"),
        "in both vocabularies"
    );
}

#[test]
fn the_cast_refusal_shake_decays_back_to_the_baseline() {
    // D12, QA's own repro: arm → picker → cast at your own pane → refusal. The banner shifted one
    // column and **stayed there for the rest of the arming**, while the sidebar's Card rows decayed
    // correctly in the same session — a permanent "something just went wrong" on a surface where
    // nothing was still going wrong.
    //
    // A shake is two halves in two crates: `start_shake` sets frame zero, and only the shell can
    // make time pass. This pins the half this crate owns — that the frames run out and the surface
    // returns to baseline — at the level a user sees. The shell's own half (scheduling the wakes)
    // is `Shell::drive_shake`.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-here");
    let _ = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());
    let _ = cast_at(&mut ui, &fixture.view(), PaneId::new(RAISED));
    let refused = ui.flash().is_some();
    assert!(refused, "the repro must actually be refused");

    let shaken_frame = render(&fixture, &ui, 40, 30);
    let shaken = row_named(&shaken_frame, Phrase::TargetPickerTitle.display(ui.words())).to_owned();

    // Every frame of the animation, then one past it — exactly what the shell's bounded wakes do.
    for _ in 0..agentlemancer_ui::SHAKE_FRAMES {
        ui.advance_shake(1);
    }
    let settled_frame = render(&fixture, &ui, 40, 30);
    let settled = row_named(
        &settled_frame,
        Phrase::TargetPickerTitle.display(ui.words()),
    )
    .to_owned();

    assert!(
        ui.shake().is_none(),
        "the animation is bounded: it must end on its own"
    );
    assert!(
        !settled.starts_with(' '),
        "and the surface must come back to column zero, not keep a leading space: {settled:?}"
    );
    assert_ne!(shaken, settled, "the shake was visible while it ran");
}

#[test]
fn a_shake_that_has_run_its_course_ignores_further_frames() {
    // The other half of "bounded": coalesced or duplicated wakes end it sooner, never later, which
    // is what makes `Shell::drive_shake` safe to call from more than one site.
    let fixture = Fixture::new();
    let mut ui = armed_finder(&fixture, "s-live");
    let _ = cast_at(&mut ui, &fixture.view(), PaneId::new(EDITOR));

    ui.advance_shake(agentlemancer_ui::SHAKE_FRAMES * 3);

    assert!(ui.shake().is_none());
    let settled = render(&fixture, &ui, 40, 24);
    assert!(
        !row_named(&settled, Term::Armed.display(ui.words())).starts_with(' '),
        "{settled}"
    );
}

// ---- the `find` literal e2e depends on ---------------------------------------------------------

#[test]
fn the_finder_title_row_begins_with_find_in_every_state() {
    // Fast-gate pin for a coupling that lives outside this crate: `agentlemancer-e2e`'s
    // `journeys.rs::finder_open` (used by three e2e predicates, including J11's own wait-for-close)
    // keys entirely on "the Finder's title row is the only line beginning with `find`" — it does
    // not call into this crate at all. A rename of that literal must fail **here**, in a fast,
    // always-run test, rather than silently vacuating an `--ignored` e2e journey the way the `type
    // to filter` regression did (`ADR-0017`, D2 — see `finder_open`'s own doc comment).
    let fixture = Fixture::new();

    // Plain: unarmed, unscoped — the state most Finder journeys spend most of their time in.
    let mut plain = UiState::new();
    let _ = handle_key(typed('f'), &mut plain, &fixture.view());
    let plain_frame = render(&fixture, &plain, 40, 24);
    assert!(
        plain_frame
            .lines()
            .next()
            .is_some_and(|line| line.starts_with("find")),
        "plain Finder title row must start with `find`:\n{plain_frame}"
    );

    // Picker: armed, with the pane picker open over the Finder's own body (`ADR-0017`) — the
    // module doc for `draw_finder_title` calls out this exact state as one it still draws in.
    let mut picker = armed_finder(&fixture, "s-live");
    let _ = handle_key(key(KeyCode::Enter), &mut picker, &fixture.view());
    assert!(matches!(
        picker.armed().unwrap_or_else(|| panic!("armed")).mode(),
        TargetMode::Picker { .. }
    ));
    let picker_frame = render(&fixture, &picker, 40, 24);
    assert!(
        picker_frame
            .lines()
            .next()
            .is_some_and(|line| line.starts_with("find")),
        "picker Finder title row must start with `find`:\n{picker_frame}"
    );

    // Hint: the fourth key-line state, added by `ADR-0018` — a bare `st:` replaces the key line
    // with that key's value list. It is listed here because this test's whole job is "in **every**
    // state", and a state added after the test was written is exactly the kind of gap that makes an
    // e2e predicate quietly vacuous later (`ADR-0017`, D2 — the defect this test exists to prevent).
    let mut hint = UiState::new();
    let _ = handle_key(typed('f'), &mut hint, &fixture.view());
    for ch in "st:".chars() {
        let _ = handle_key(typed(ch), &mut hint, &fixture.view());
    }
    let hint_frame = render(&fixture, &hint, 40, 24);
    assert!(
        hint_frame.contains("dead busy waiting"),
        "the premise: the value hint has the key line:\n{hint_frame}"
    );
    assert!(
        hint_frame
            .lines()
            .next()
            .is_some_and(|line| line.starts_with("find")),
        "hinting Finder title row must start with `find`:\n{hint_frame}"
    );
}

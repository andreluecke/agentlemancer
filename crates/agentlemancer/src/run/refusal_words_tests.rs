//! `ADR-0005`'s bugfix-3 amendment (S1-A1): a refusal that shakes nothing always
//! says why, and the hint gates the words only of a refusal whose shake is **acknowledged** — a
//! painted frame in which the shake's target is displaced.
//!
//! Inline under `run` because it drives `Shell`'s private `refuse`, `report_refusal`,
//! `settle_cast`, `settle_before_paint` and `draw_then_reconcile`. Silent-class cases run over the scripted-mux fixture;
//! the shake cases over [`super::preview_lane_tests::Rig`] (the real shell and gather worker with
//! two live Cards), drawing real frames through [`draw_frame_into`].

use std::path::PathBuf;

use agentlemancer_core::domain::{ChamberId, CryptId, Fold, PaneId};
use agentlemancer_core::git_facts::GitAnswer;
use agentlemancer_core::plan::{ArchiveRefusal, Intent, Refusal, RefusalReason};
use agentlemancer_core::worktree_remove::RemovalRefusal;
use agentlemancer_ui::{
    Animation, ArmedSubject, KeyCode, KeyEvent, KeyModifiers, Overlay, PaneFocus, SHAKE_FRAMES,
    Selection,
};
use tempfile::TempDir;

use super::github_lane_tests::until;
use super::go_to_worktree_tests::shell;
use super::preview_lane_tests::{Agent, Rig, WIDE, card, draw_frame_into};
use super::{HintKind, Shell, refusal_kind};
use crate::config::HintMode;

fn group() -> CryptId {
    CryptId::new(PathBuf::from("/w/proj"))
}

fn chamber() -> ChamberId {
    ChamberId::new(PathBuf::from("/w/fix"))
}

fn refusal(reason: RefusalReason) -> Refusal {
    Refusal {
        refused: Intent::Undo { candidate: None },
        reason,
    }
}

/// One refusal per reason of the silent class (neither a Card nor a refused `h`'s header).
fn silent_class() -> Vec<Refusal> {
    let reasons = vec![
        RefusalReason::FolderUnavailable {
            folder: PathBuf::from("/gone"),
        },
        RefusalReason::UnknownCrypt { crypt: group() },
        RefusalReason::FoldUnchanged {
            fold: Fold::Crypt(group()),
            folded: true,
        },
        RefusalReason::FoldUnchanged {
            fold: Fold::Chamber(chamber()),
            folded: false,
        },
        RefusalReason::FoldUnsavable { chamber: chamber() },
        RefusalReason::AlreadyAdded { crypt: group() },
        RefusalReason::AlreadyHidden { crypt: group() },
        RefusalReason::NotHidden { crypt: group() },
        RefusalReason::CannotHideNoFolder,
        RefusalReason::UnknownChamber { chamber: chamber() },
        RefusalReason::PlaceGone {
            chamber: chamber(),
            pane: PaneId::new(3),
        },
        RefusalReason::PlaceParked {
            chamber: chamber(),
            pane: PaneId::new(3),
        },
        RefusalReason::ChamberFolderUnavailable {
            chamber: chamber(),
            folder: GitAnswer::NotAsked,
        },
        RefusalReason::NotInsideWezterm,
        RefusalReason::OwnPaneUnobserved {
            pane: PaneId::new(3),
        },
        RefusalReason::OwnPaneStale { age_millis: 2_500 },
        RefusalReason::NothingToUndo,
        RefusalReason::ArchiveRefused(ArchiveRefusal::FolderGone),
        RefusalReason::RemovalRefused(RemovalRefusal::NotObserved),
        RefusalReason::SweepNothingChecked,
    ];
    reasons.into_iter().map(refusal).collect()
}

fn flash_text(shell: &Shell) -> Option<String> {
    shell.ui.flash().map(|flash| flash.text.full.clone())
}

fn card_refusal() -> Refusal {
    refusal(RefusalReason::CardIsDead {
        card: card("a"),
        title: "agent a".to_owned(),
    })
}

/// A refused `h`: `(no folder)` cannot be hidden, naming the header of `/w/proj`.
fn header_refusal() -> Refusal {
    Refusal {
        refused: Intent::HideCrypt { crypt: group() },
        reason: RefusalReason::CannotHideNoFolder,
    }
}

/// A refused cast: the reason names no Card (`FolderUnavailable`), the armed Session shakes.
fn cast_refusal() -> Refusal {
    refusal(RefusalReason::FolderUnavailable {
        folder: PathBuf::from("/gone"),
    })
}

/// The three start sites of a shake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Site {
    Card,
    Header,
    Cast,
}

const SITES: [Site; 3] = [Site::Card, Site::Header, Site::Cast];

impl Site {
    fn refusal(self) -> Refusal {
        match self {
            Self::Card => card_refusal(),
            Self::Header => header_refusal(),
            Self::Cast => cast_refusal(),
        }
    }

    fn kind(self) -> HintKind {
        refusal_kind(&self.refusal().reason)
    }

    /// Acts the refusal the way the shell's own arms do.
    fn act(self, shell: &mut Shell) {
        match self {
            Self::Card | Self::Header => shell.refuse(&self.refusal()),
            Self::Cast => {
                shell.ui.mark_cast_pending();
                let effect = shell.settle_cast(false);
                shell.report_refusal(&self.refusal(), effect);
            }
        }
    }
}

/// The silent class, S1-A1 item 1: every reason reaches the UI's `report` every time, in `once`
/// with its kind already seen, in `always` and in `never`.
#[test]
fn every_silent_class_refusal_answers_every_time_in_every_mode() {
    for mode in [HintMode::Once, HintMode::Always, HintMode::Never] {
        for refusal in silent_class() {
            let dir = TempDir::new().unwrap_or_else(|error| panic!("{error}"));
            let (mut shell, _mux) = shell(&dir);
            shell.config.hints = mode;
            if mode == HintMode::Once {
                shell.hints.mark_seen(refusal_kind(&refusal.reason));
            }
            for turn in 0..2 {
                shell.ui.dismiss_flash();
                shell.refuse(&refusal);
                assert_eq!(
                    flash_text(&shell),
                    Some(refusal.reason.full_in(shell.ui.words())),
                    "{mode:?}, turn {turn}: {:?}",
                    refusal.reason
                );
            }
        }
    }
}

/// `hints.json` keeps its meaning (item 5): `once` records a silent-class kind at first sight and
/// writes nothing after; `always` and `never` write no file; a typed refusal writes nothing.
#[test]
fn the_sidecar_records_a_kind_exactly_as_before() {
    let path = |dir: &TempDir| crate::sidecar::hints_path_in(dir.path());
    let refusal = refusal(RefusalReason::NothingToUndo);
    {
        let dir = TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let (mut shell, _mux) = shell(&dir);
        shell.config.hints = HintMode::Once;
        shell.data_dir = dir.path().to_path_buf();
        shell.refuse(&refusal);
        let first = std::fs::read(path(&dir)).unwrap_or_else(|error| panic!("recorded: {error}"));
        let recorded = |dir: &TempDir| {
            crate::sidecar::load_hints(&path(dir))
                .is_ok_and(|hints| hints.has_seen(HintKind::NothingToUndo))
        };
        assert!(recorded(&dir), "the kind is on disk after the first sight");
        shell.refuse(&refusal);
        assert!(recorded(&dir), "and after the repeated one");
        assert_eq!(
            std::fs::read(path(&dir)).unwrap_or_default(),
            first,
            "a second sight writes nothing new"
        );
    }
    for mode in [HintMode::Always, HintMode::Never] {
        let dir = TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let (mut shell, _mux) = shell(&dir);
        shell.config.hints = mode;
        shell.data_dir = dir.path().to_path_buf();
        shell.refuse(&refusal);
        assert!(!path(&dir).exists(), "{mode:?} writes no hints file");
    }
}

/// An open surface with two live Cards drawn once at [`WIDE`], so a later size is a resize.
fn open_rig(mode: HintMode, seen: &[HintKind]) -> Rig {
    open_rig_over(
        Rig::new(&[Agent::live("a", 5), Agent::live("b", 6)]),
        mode,
        seen,
    )
}

/// [`open_rig`] over `rig`: ticked, the hint mode and seen set applied, drawn once at [`WIDE`].
fn open_rig_over(mut rig: Rig, mode: HintMode, seen: &[HintKind]) -> Rig {
    rig.tick();
    let shell = &mut rig.shell;
    shell.config.hints = mode;
    for kind in seen {
        shell.hints.mark_seen(*kind);
    }
    shell.ui.set_animation(Animation::On);
    shell.ui.set_focus(PaneFocus::Focused);
    shell.ui.select(Selection::Card(card("a")));
    shell.record_terminal_size(Some(WIDE));
    if let Err(error) = draw_frame_into(shell, WIDE, false) {
        panic!("the first frame draws: {error:?}");
    }
    shell.ui.dismiss_flash();
    rig
}

/// The armed Session `a`, as `ctrl-t` leaves it before a cast.
fn arm_a(rig: &mut Rig) {
    rig.shell
        .ui
        .arm(ArmedSubject::Card(card("a")), "agent a", &[]);
}

/// Paints through the production boundary ([`Shell::draw_then_reconcile`]) a frame the terminal
/// is given at `size`, and answers each frame's footer, one entry per draw the call made.
fn paint(shell: &mut Shell, size: (u16, u16)) -> Vec<Vec<String>> {
    let mut footers = Vec::new();
    let painted = shell.draw_then_reconcile(|shell| {
        let layout =
            agentlemancer_ui::render::drawn_frame(&shell.ui_view(), &shell.ui, size.0, size.1);
        footers.push(layout.footer_lines.clone());
        Ok(layout)
    });
    assert!(painted.is_ok(), "the frame draws: {painted:?}");
    footers
}

/// A draw the terminal refuses: nothing reached the screen.
fn paint_fails(shell: &mut Shell, size: (u16, u16)) {
    assert!(
        draw_frame_into(shell, size, true).is_err(),
        "a refused frame is an error"
    );
}

/// What the shake's flash would say for `site`.
fn words_of(rig: &Rig, site: Site) -> String {
    site.refusal().reason.full_in(rig.shell.ui.words())
}

/// S1-A1 item 2/3: a shake that is painted displaced keeps the hint's gate — a seen kind under
/// `once` shows no words — for each of the three start sites.
#[test]
fn an_acknowledged_shake_keeps_the_hint_gate() {
    for site in SITES {
        for mode in [HintMode::Once, HintMode::Never] {
            let mut rig = open_rig(mode, &[site.kind()]);
            arm_a(&mut rig);
            site.act(&mut rig.shell);
            assert!(
                rig.shell.ui.shake().is_some(),
                "{site:?}/{mode:?}: the surface is open, so the shake started"
            );
            assert_eq!(flash_text(&rig.shell), None, "{site:?}/{mode:?}: held");
            assert_eq!(paint(&mut rig.shell, WIDE).len(), 1, "{site:?}: one draw");
            let shake = rig.shell.ui.shake();
            assert!(
                shake.is_some_and(agentlemancer_ui::Shake::acknowledged),
                "{site:?}/{mode:?}: frame 0 displaces the placed target"
            );
            assert!(
                shake.is_some_and(|shake| !shake.has_held_words()),
                "{site:?}/{mode:?}: the shake answered, the words are dropped"
            );
            assert_eq!(flash_text(&rig.shell), None, "{site:?}/{mode:?}: no words");
            rig.shell.ui.advance_shake(SHAKE_FRAMES);
            paint(&mut rig.shell, WIDE);
            assert_eq!(
                flash_text(&rig.shell),
                None,
                "{site:?}/{mode:?}: the shake answered; nothing is owed afterwards"
            );
        }
    }
}

/// A due kind (first sight under `once`, any kind under `always`) is reported at the action and
/// never again at the paint: one flash, one draw.
#[test]
fn a_due_kind_is_reported_once_at_the_action() {
    for site in SITES {
        let mut rig = open_rig(HintMode::Always, &[]);
        arm_a(&mut rig);
        site.act(&mut rig.shell);
        assert!(flash_text(&rig.shell).is_some(), "{site:?}: shown at once");
        let raised = rig.shell.ui.flash().cloned();
        rig.shell.ui.advance_shake(1);
        assert_eq!(paint(&mut rig.shell, WIDE).len(), 1, "{site:?}: one draw");
        assert_eq!(
            rig.shell.ui.flash().cloned(),
            raised,
            "{site:?}: the paint adds nothing"
        );
    }
}

/// Closed surfaces at the start (item 3b): no shake starts, so the words are the only answer in
/// every mode — at the action.
#[test]
fn a_closed_surface_shows_the_words_at_once_for_each_start_site() {
    type Close = fn(&mut Rig);
    let closers: [(&str, Close); 3] = [
        ("animation off", |rig| {
            rig.shell.ui.set_animation(Animation::Off);
        }),
        ("pane unfocused", |rig| {
            rig.shell.ui.set_focus(PaneFocus::Unfocused);
        }),
        ("key-map overlay", |rig| {
            rig.key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
        }),
    ];
    for site in SITES {
        for mode in [HintMode::Once, HintMode::Never] {
            for (name, close) in &closers {
                let mut rig = open_rig(mode, &[site.kind()]);
                arm_a(&mut rig);
                close(&mut rig);
                site.act(&mut rig.shell);
                assert!(
                    rig.shell.ui.shake().is_none(),
                    "{site:?}/{mode:?}/{name}: no shake started"
                );
                assert!(
                    flash_text(&rig.shell).is_some(),
                    "{site:?}/{mode:?}/{name}: the words answer at once"
                );
            }
        }
    }
}

/// Not acknowledged by the first paint (item 3c): exactly one flash with the full words. A shake
/// Rule C ended is reported at the settle, before the first draw (one draw); one that survives
/// with an undisplaced first frame is reported after that paint, in the redraw (two draws, the
/// second frame's footer carries the words).
#[test]
fn an_unacknowledged_shake_shows_its_words_after_the_first_paint() {
    type Spoil = fn(&mut Rig) -> (u16, u16);
    let spoilers: [(&str, Spoil); 4] = [
        ("focus loss", |rig| {
            rig.shell.ui.set_focus(PaneFocus::Unfocused);
            WIDE
        }),
        ("resize", |rig| {
            let size = (WIDE.0, WIDE.1 - 3);
            rig.shell.record_terminal_size(Some(size));
            size
        }),
        ("beats ran out", |rig| {
            rig.shell.ui.advance_shake(SHAKE_FRAMES);
            WIDE
        }),
        ("coalesced onto an undisplaced frame", |rig| {
            rig.shell.ui.advance_shake(1);
            WIDE
        }),
    ];
    for site in SITES {
        for mode in [HintMode::Once, HintMode::Never] {
            for (name, spoil) in &spoilers {
                let mut rig = open_rig(mode, &[site.kind()]);
                arm_a(&mut rig);
                site.act(&mut rig.shell);
                assert_eq!(flash_text(&rig.shell), None, "{site:?}/{name}: held");
                let size = spoil(&mut rig);
                let footers = paint(&mut rig.shell, size);
                let words = words_of(&rig, site);
                assert_eq!(
                    flash_text(&rig.shell),
                    Some(words.clone()),
                    "{site:?}/{mode:?}/{name}: the words are owed once the frame does not show the shake"
                );
                if *name == "coalesced onto an undisplaced frame" {
                    let shake = rig.shell.ui.shake();
                    assert!(
                        shake.is_some_and(|shake| !shake.acknowledged()),
                        "{site:?}: the shake lives on, unacknowledged"
                    );
                    assert_eq!(footers.len(), 2, "{site:?}: the redraw shows the words");
                    assert_ne!(
                        footers[1], footers[0],
                        "{site:?}: the second frame's footer carries the words"
                    );
                } else {
                    assert_eq!(footers.len(), 1, "{site:?}/{name}: reported at the settle");
                }
                // Only the first painted frame decides: nothing more is raised afterwards.
                rig.shell.ui.dismiss_flash();
                paint(&mut rig.shell, size);
                assert_eq!(flash_text(&rig.shell), None, "{site:?}/{name}: once");
            }
        }
    }
}

/// The armed Session the selection has left, and a header the list does not place: the target is
/// not drawn, so the words are owed.
#[test]
fn a_target_the_frame_does_not_place_owes_its_words() {
    // Too short a frame to place either Card: only the first rows fit.
    let mut rig = open_rig(HintMode::Once, &[HintKind::CardIsDead]);
    rig.shell.record_terminal_size(Some((WIDE.0, 8)));
    paint(&mut rig.shell, (WIDE.0, 8));
    rig.shell.ui.dismiss_flash();
    let refused = refusal(RefusalReason::CardIsDead {
        card: card("b"),
        title: "agent b".to_owned(),
    });
    rig.shell.refuse(&refused);
    paint(&mut rig.shell, (WIDE.0, 8));
    let placed = rig
        .shell
        .ui
        .shake()
        .is_some_and(agentlemancer_ui::Shake::acknowledged);
    assert_eq!(
        flash_text(&rig.shell).is_some(),
        !placed,
        "words are owed exactly when the frame did not displace the row"
    );
}

/// A shake replaced by a newer one before its paint yields the older refusal's words.
#[test]
fn a_replaced_shake_yields_the_older_words() {
    let mut rig = open_rig(HintMode::Once, &[HintKind::CardIsDead]);
    rig.shell.refuse(&card_refusal());
    assert_eq!(flash_text(&rig.shell), None, "held on the first shake");
    let second = refusal(RefusalReason::CardIsDead {
        card: card("b"),
        title: "agent b".to_owned(),
    });
    rig.shell.refuse(&second);
    paint(&mut rig.shell, WIDE);
    assert_eq!(
        flash_text(&rig.shell),
        Some(card_refusal().reason.full_in(rig.shell.ui.words())),
        "the older refusal never had its shake painted"
    );
}

/// The Finder (item 3d): the armed Session's banner is drawn displaced in both widths, so the hint
/// gates its words; the full-screen Finder's table draws no row's shake and no Finder draws a
/// header's, so those words are owed after the first paint.
#[test]
fn the_finder_decides_by_what_it_draws() {
    for width in [40_u16, 92_u16] {
        let size = (width, 30);
        let finder_over = |site: Site, armed: bool| {
            let mut rig = open_rig(HintMode::Once, &[site.kind()]);
            rig.size.set(size);
            rig.shell.record_terminal_size(Some(size));
            rig.key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
            assert!(
                matches!(rig.shell.ui.overlay(), Overlay::Finder { .. }),
                "{width}: the Finder is open"
            );
            // Opening the Finder from the list ends an arming: arm over the open Finder.
            if armed {
                arm_a(&mut rig);
            }
            rig.shell.ui.dismiss_flash();
            site.act(&mut rig.shell);
            paint(&mut rig.shell, size);
            rig
        };
        let cast = finder_over(Site::Cast, true);
        assert!(
            cast.shell
                .ui
                .shake()
                .is_some_and(agentlemancer_ui::Shake::acknowledged),
            "{width}: the banner of the armed Session is drawn displaced"
        );
        assert_eq!(flash_text(&cast.shell), None, "{width}: the hint gates it");
        let header = finder_over(Site::Header, false);
        assert!(
            flash_text(&header.shell).is_some(),
            "{width}: no Finder draws a header's shake, so the words are owed"
        );
        let row = finder_over(Site::Card, false);
        assert!(
            flash_text(&row.shell).is_some(),
            "{width}: no listed row of this Finder shakes (the table draws none; the Catalog is not loaded), so the words are owed"
        );
    }
}

/// The narrow Finder draws a listed row's shake (item 3d): with the Catalog loaded and the
/// refused Card's row placed at 40 columns, the painted frame displaces it, so the hint gates the
/// words — a seen kind under `once` shows none.
#[test]
fn a_listed_row_of_the_narrow_finder_acknowledges_its_shake_and_keeps_the_hint_gate() {
    let size = (40_u16, 30_u16);
    let mut rig = open_rig_over(
        super::preview_lane_tests::finder_rig(),
        HintMode::Once,
        &[HintKind::CardIsDead],
    );
    rig.size.set(size);
    rig.shell.record_terminal_size(Some(size));
    rig.key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
    assert!(
        matches!(rig.shell.ui.overlay(), Overlay::Finder { .. }),
        "the Finder is open"
    );
    let frame =
        agentlemancer_ui::render::frame_at(&rig.shell.ui_view(), &rig.shell.ui, size.0, size.1);
    assert!(frame.finder.is_none(), "40 columns draw the narrow Finder");
    assert!(
        frame
            .finder_cards
            .iter()
            .any(|(pick, _)| pick.session() == Some(&card("a"))),
        "the loaded Catalog places the refused Card's row"
    );
    rig.shell.ui.dismiss_flash();
    rig.shell.refuse(&card_refusal());
    assert!(rig.shell.ui.shake().is_some(), "the shake started");
    paint(&mut rig.shell, size);
    assert!(
        rig.shell
            .ui
            .shake()
            .is_some_and(agentlemancer_ui::Shake::acknowledged),
        "the placed row is drawn displaced"
    );
    assert_eq!(flash_text(&rig.shell), None, "the hint gates the words");
}

/// A removal refusal is kept in Notices (item 4, `ADR-0055`'s convention) — in the sentence's full
/// form, once however often it is refused, whatever the hint says.
#[test]
fn a_removal_refusal_is_kept_as_one_notice_with_its_full_sentence() {
    let reasons = [
        RefusalReason::ArchiveRefused(ArchiveRefusal::FolderGone),
        RefusalReason::RemovalRefused(RemovalRefusal::NotObserved),
    ];
    for reason in reasons {
        let refusal = refusal(reason);
        let dir = TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let (mut shell, _mux) = shell(&dir);
        shell.config.hints = HintMode::Once;
        shell.hints.mark_seen(refusal_kind(&refusal.reason));
        let full = refusal.reason.full_in(shell.ui.words());
        for _ in 0..2 {
            shell.refuse(&refusal);
        }
        let kept = shell
            .action_failures
            .iter()
            .filter(|notice| notice.detail == full)
            .count();
        assert_eq!(kept, 1, "{:?}: one deduplicated Notice", refusal.reason);
    }
}

/// The painted frame, not the plan (item 3e, F-1): the settled size is [`WIDE`] and the frame the
/// terminal is actually given is another one, so the target is not drawn displaced.
#[test]
fn a_frame_drawn_at_another_size_than_the_settled_one_owes_the_words() {
    for site in SITES {
        for mode in [HintMode::Once, HintMode::Never] {
            let mut rig = open_rig(mode, &[site.kind()]);
            arm_a(&mut rig);
            site.act(&mut rig.shell);
            assert_eq!(flash_text(&rig.shell), None, "{site:?}/{mode:?}: held");
            let footers = paint(&mut rig.shell, (1, WIDE.1));
            let shake = rig.shell.ui.shake();
            assert!(
                shake.is_some_and(|shake| !shake.acknowledged()),
                "{site:?}/{mode:?}: the drawn frame does not show the target displaced"
            );
            assert_eq!(
                flash_text(&rig.shell),
                Some(words_of(&rig, site)),
                "{site:?}/{mode:?}: the words reach the user, in the redraw"
            );
            assert_eq!(footers.len(), 2, "{site:?}: drawn again with the words");
        }
    }
}

/// A frame the terminal refused decides nothing (item 3e ii/iii): the words stay held until the
/// beats run out (one flash at the next settle), or until a later paint displaces the target (no
/// flash, the words dropped).
#[test]
fn a_failed_paint_never_swallows_the_words() {
    for site in SITES {
        for mode in [HintMode::Once, HintMode::Never] {
            let mut rig = open_rig(mode, &[site.kind()]);
            arm_a(&mut rig);
            site.act(&mut rig.shell);
            paint_fails(&mut rig.shell, WIDE);
            let shake = rig.shell.ui.shake();
            assert!(
                shake.is_some_and(agentlemancer_ui::Shake::has_held_words),
                "{site:?}/{mode:?}: the words stay held on the shake"
            );
            assert_eq!(flash_text(&rig.shell), None, "{site:?}/{mode:?}: none yet");
            rig.shell.ui.advance_shake(SHAKE_FRAMES);
            rig.shell.settle_before_paint();
            assert_eq!(
                flash_text(&rig.shell),
                Some(words_of(&rig, site)),
                "{site:?}/{mode:?}: the beats ran out unpainted, so the words are owed"
            );
            rig.shell.ui.dismiss_flash();
            rig.shell.settle_before_paint();
            assert_eq!(flash_text(&rig.shell), None, "{site:?}/{mode:?}: once");

            // Control: a failed paint followed by a displaced one — the second decides.
            let mut rig = open_rig(mode, &[site.kind()]);
            arm_a(&mut rig);
            site.act(&mut rig.shell);
            paint_fails(&mut rig.shell, WIDE);
            paint(&mut rig.shell, WIDE);
            let shake = rig.shell.ui.shake();
            assert!(
                shake.is_some_and(agentlemancer_ui::Shake::acknowledged),
                "{site:?}/{mode:?}: the next, displaced paint acknowledges"
            );
            assert!(
                shake.is_some_and(|shake| !shake.has_held_words()),
                "{site:?}/{mode:?}: the words are dropped"
            );
            assert_eq!(flash_text(&rig.shell), None, "{site:?}/{mode:?}: no flash");
        }
    }
}

/// Ends the preview lane behind the shell's back, so the next draw's reconcile sees it gone and
/// wants a redraw of its own (R34).
fn end_preview_lane(rig: &Rig) {
    let sender = rig
        .shell
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.cockpit.preview.as_ref())
        .map(crate::preview_lane::PreviewLane::sender);
    let Some(sender) = sender else {
        panic!("the rig runs a preview lane");
    };
    assert!(
        sender
            .send(crate::preview_lane::LaneInput::command(
                agentlemancer_core::preview::PreviewCommand::Shutdown
            ))
            .is_ok()
    );
    until("the preview lane to end", || {
        rig.shell
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.cockpit.preview.as_ref())
            .is_some_and(crate::preview_lane::PreviewLane::is_finished)
    });
}

/// One redraw serves the words and a lane change (item 3e iv/v): at most two draws; a displaced
/// first frame with a lane redraw drops the words and never raises them in the second frame, an
/// undisplaced one raises them in that same second frame.
#[test]
fn one_redraw_serves_the_words_and_a_lane_change() {
    let mut rig = open_rig(HintMode::Once, &[HintKind::CardIsDead]);
    rig.shell.refuse(&card_refusal());
    end_preview_lane(&rig);
    let footers = paint(&mut rig.shell, WIDE);
    assert_eq!(footers.len(), 2, "the lane change redraws once");
    assert!(
        rig.shell
            .ui
            .shake()
            .is_some_and(agentlemancer_ui::Shake::acknowledged),
        "the first frame displaced the target"
    );
    assert_eq!(flash_text(&rig.shell), None, "the redraw never re-decides");

    let mut rig = open_rig(HintMode::Once, &[HintKind::CardIsDead]);
    rig.shell.refuse(&card_refusal());
    rig.shell.ui.advance_shake(1);
    end_preview_lane(&rig);
    let footers = paint(&mut rig.shell, WIDE);
    assert_eq!(
        footers.len(),
        2,
        "both reasons are one redraw, never three draws"
    );
    assert_eq!(
        flash_text(&rig.shell),
        Some(card_refusal().reason.full_in(rig.shell.ui.words())),
        "the words are in the second frame"
    );
}

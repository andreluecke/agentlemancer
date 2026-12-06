//! bugfix-3 slice 1, S1-A4 (#15): the motion gauge's stimulus readers recognise every
//! state they wait for **in every glyph tier**, pinned against frames the real renderer draws in that tier.
//!
//! Hermetic and not ignored: no `WezTerm`, no process — `agentlemancer_ui::frame_lines` (the `testkit` feature) draws the
//! cockpit's frame for an owned world, the way the shell does around one draw (the clock, the cosmetics, the layout and its
//! settle, then the paint). One test per tier, each over both presentations.

use std::collections::BTreeSet;

use agentlemancer_core::domain::{CardState, HarnessKind};
use agentlemancer_e2e::{
    NEEDS_YOU, WORKING, agent_row, draws_agent_row, draws_busy_row, draws_section_header,
    is_section_header, mascot_speaks, quiet_row, section_rows, tree_rows,
};
use agentlemancer_ui::{FRAME_MILLIS, GlyphTier, Selection, ThemeMode};

#[path = "support/motion_frames.rs"]
mod motion_frames;
use motion_frames::{H, MODES, TIP_W, W, draw, id, only, quiet, ui_of, world};

/// Every agent's state read back from the frame, its sections' headers, and the Busy row on every animation frame.
fn every_state_is_read(tier: GlyphTier, mode: ThemeMode) {
    let scene = world();
    let mut ui = ui_of(mode, tier);
    let screen = draw(&mut ui, &scene, 0, W, H);
    let say = |what: &str| format!("{tier:?} {mode:?}: {what}:\n{screen}");
    for (state, title) in [
        (CardState::Waiting, "answer me"),
        (CardState::Done, "ship it"),
        (CardState::Busy, "working hard"),
    ] {
        assert!(
            agent_row(&screen, state, title).is_some(),
            "{}",
            say(&format!("{state:?} in its section"))
        );
    }
    for (state, title) in [
        (CardState::Idle, "tidy up"),
        (CardState::Dead, "old spike"),
        (CardState::Unknown, "who knows"),
    ] {
        assert!(
            quiet_row(&screen, state, title).is_some(),
            "{}",
            say(&format!("{state:?} as a quiet row"))
        );
    }
    assert!(
        screen
            .lines()
            .any(|line| is_section_header(line, NEEDS_YOU, 2)),
        "{}",
        say("the NEEDS YOU header counting 2")
    );
    assert!(
        screen
            .lines()
            .any(|line| is_section_header(line, WORKING, 1)),
        "{}",
        say("the WORKING header counting 1")
    );
    assert_eq!(
        section_rows(&screen, NEEDS_YOU).len(),
        2,
        "{}",
        say("two rows need you")
    );
    assert!(draws_section_header(&screen), "{}", say("a section header"));
    assert!(draws_agent_row(&screen), "{}", say("an agent row"));
    assert!(!mascot_speaks(&screen), "{}", say("no bubble at the start"));

    // The turning Busy glyph (ADR-0041): read on every frame of six seconds, whichever frame is drawn.
    let mut glyph_cells = BTreeSet::new();
    let mut ms = 0_i64;
    while ms <= 6_000 {
        let frame = draw(&mut ui, &scene, ms, W, H);
        let row = agent_row(&frame, CardState::Busy, "working hard");
        assert!(
            row.is_some() && draws_busy_row(&frame),
            "{tier:?} {mode:?} at {ms} ms: the Busy row:\n{frame}"
        );
        if let Some(row) = row {
            glyph_cells.insert(row.trim_start().chars().next().unwrap_or(' '));
        }
        ms += FRAME_MILLIS;
    }
    if tier.busy_frames().len() > 1 {
        assert!(
            glyph_cells.len() > 1,
            "{tier:?} {mode:?}: the Busy glyph turned while it was read: {glyph_cells:?}"
        );
    }

    // A list scrolled past its header: the tree's rows alone still read as agent rows, and the Busy one as Busy.
    let tree: Vec<&str> = tree_rows(&screen);
    let scrolled = tree.join("\n");
    assert!(
        draws_agent_row(&scrolled),
        "{}",
        say("agent rows with no header above them")
    );
    assert!(
        draws_busy_row(&scrolled),
        "{}",
        say("the Busy agent's own row with no header")
    );
}

/// A quiet world moves nothing at 80 and at 92 columns (the immersive tip line, ascii's `* tip:`), and the mascot's
/// bubble is read at a bout's speech in the immersive presentation only.
fn a_quiet_world_moves_nothing_until_the_mascot_speaks(tier: GlyphTier, mode: ThemeMode) {
    let scene = quiet();
    for width in [W, TIP_W] {
        let mut ui = ui_of(mode, tier);
        // A selected Idle agent: `I` is its eligible tip (ADR-0054), so the immersive footer draws a tip line.
        ui.select(Selection::Card(id(HarnessKind::ClaudeCode, "idle")));
        let screen = draw(&mut ui, &scene, 0, width, H);
        let say = |what: &str| format!("{tier:?} {mode:?} at {width} columns: {what}:\n{screen}");
        assert!(
            draws_agent_row(&screen),
            "{}",
            say("the quiet rows are agent rows")
        );
        assert!(!draws_busy_row(&screen), "{}", say("no Busy row"));
        assert!(
            !draws_section_header(&screen),
            "{}",
            say("no section header")
        );
        assert!(
            !mascot_speaks(&screen),
            "{}",
            say("no bubble before a bout")
        );
        if mode == ThemeMode::Immersive && width == TIP_W {
            assert!(
                screen.contains(&format!(
                    "{} tip: ",
                    tier.motion(agentlemancer_ui::theme::Motion::Tip)
                )),
                "{}",
                say("the test's premise, the footer's tip line")
            );
        }
    }
    // A minute after the last input the bout starts (ADR-0054); its speech window holds the bubble.
    let mut ui = ui_of(mode, tier);
    draw(&mut ui, &scene, 0, W, H);
    draw(&mut ui, &scene, 60_000, W, H);
    let screen = draw(&mut ui, &scene, 61_000, W, H);
    let speaking = ui.saying().is_some();
    assert_eq!(
        speaking,
        mode == ThemeMode::Immersive,
        "{tier:?} {mode:?}: the test's premise, a bout's speech:\n{screen}"
    );
    assert_eq!(
        mascot_speaks(&screen),
        speaking,
        "{tier:?} {mode:?}: the bubble read as the renderer drew it:\n{screen}"
    );
    assert!(
        !draws_busy_row(&screen),
        "{tier:?} {mode:?}: the sprite is no Busy row:\n{screen}"
    );
}

fn tier_reads_every_stimulus(tier: GlyphTier) {
    for mode in MODES {
        every_state_is_read(tier, mode);
        a_quiet_world_moves_nothing_until_the_mascot_speaks(tier, mode);
    }
}

/// The narrowest list that draws a bubble (29 columns: a twelve-cell top rule, `render::mascot`'s `BUBBLE_MIN`) still
/// reads as speech in every tier — the recogniser's rule length is the renderer's narrowest, not one more.
fn narrowest_bubble_is_read(tier: GlyphTier) {
    let scene = quiet();
    let mut ui = ui_of(ThemeMode::Immersive, tier);
    draw(&mut ui, &scene, 0, 29, H);
    draw(&mut ui, &scene, 60_000, 29, H);
    let screen = draw(&mut ui, &scene, 61_000, 29, H);
    assert!(
        ui.saying().is_some(),
        "{tier:?}: the test's premise, a bout's speech:\n{screen}"
    );
    let pointer = tier.motion(agentlemancer_ui::theme::Motion::Pointer);
    let divider = tier.structure(agentlemancer_ui::Structure::Divider);
    let lines: Vec<&str> = screen.lines().collect();
    let at = lines
        .iter()
        .position(|line| {
            line.chars()
                .skip(15)
                .collect::<String>()
                .starts_with(pointer)
        })
        .unwrap_or_else(|| panic!("{tier:?}: no pointer in cell 15:\n{screen}"));
    let rule: String = lines[at - 1].chars().skip(16).collect();
    let cells = rule.matches(divider).count();
    assert_eq!(
        (rule.starts_with(&divider.repeat(12)), cells),
        (true, 12),
        "{tier:?}: the test's premise, a twelve-cell top rule from cell 16:\n{screen}"
    );
    assert!(
        mascot_speaks(&screen),
        "{tier:?}: the narrowest bubble read as the renderer drew it:\n{screen}"
    );
}

#[test]
fn s1_a4_the_narrowest_bubble_is_read_in_every_tier() {
    for tier in [GlyphTier::Unicode, GlyphTier::NerdFont, GlyphTier::Ascii] {
        narrowest_bubble_is_read(tier);
    }
}

#[test]
fn s1_a4_the_unicode_tier_reads_every_stimulus() {
    tier_reads_every_stimulus(GlyphTier::Unicode);
}

#[test]
fn s1_a4_the_nerdfont_tier_reads_every_stimulus() {
    tier_reads_every_stimulus(GlyphTier::NerdFont);
}

#[test]
fn s1_a4_the_ascii_tier_reads_every_stimulus() {
    tier_reads_every_stimulus(GlyphTier::Ascii);
}

/// S1-A4: an agent row is its state glyph, **one blank**, then the title — a glyph run straight into
/// the title is no row, in every tier and presentation (a `trim_start` in place of the one blank would read it).
#[test]
fn s1_a4_an_agent_row_needs_the_blank_between_its_glyph_and_its_title() {
    for tier in GlyphTier::ALL {
        for mode in MODES {
            let scene = only(CardState::Idle, "idle", "tidy up");
            let mut ui = ui_of(mode, tier);
            let screen = draw(&mut ui, &scene, 0, W, H);
            let glued = format!("{} tidy up", tier.state(CardState::Idle));
            let line = screen
                .lines()
                .find(|line| line.contains(&glued))
                .unwrap_or_else(|| panic!("{tier:?} {mode:?}: the Idle row:\n{screen}"));
            assert!(
                draws_agent_row(line),
                "{tier:?} {mode:?}: the test's premise, the drawn row reads as one:\n{screen}"
            );
            let glued_line = line.replacen(&glued, &glued.replacen(' ', "", 1), 1);
            assert_ne!(glued_line, line);
            assert!(
                !draws_agent_row(&glued_line),
                "{tier:?} {mode:?}: a glyph with no blank before the title is no row:\n{glued_line}"
            );
        }
    }
}

/// S1-A4: the speech pointer is read in cell 15 and nowhere else — the same line with its pointer
/// moved to cell 14 is no bubble, in every tier (a `contains` in place of the positioned check would read it).
#[test]
fn s1_a4_the_speech_pointer_is_read_in_cell_15_only() {
    for tier in GlyphTier::ALL {
        let scene = quiet();
        let mut ui = ui_of(ThemeMode::Immersive, tier);
        draw(&mut ui, &scene, 0, W, H);
        draw(&mut ui, &scene, 60_000, W, H);
        let screen = draw(&mut ui, &scene, 61_000, W, H);
        assert!(
            mascot_speaks(&screen),
            "{tier:?}: the test's premise, a bubble:\n{screen}"
        );
        let pointer = tier.motion(agentlemancer_ui::theme::Motion::Pointer);
        let width = pointer.chars().count();
        let moved: Vec<String> = screen
            .lines()
            .map(|line| {
                let cells: Vec<char> = line.chars().collect();
                if cells.len() > 15 + width
                    && cells[15..].iter().collect::<String>().starts_with(pointer)
                {
                    let mut out: String = cells[..14].iter().collect();
                    out.push_str(pointer);
                    out.push(' ');
                    out.extend(&cells[15 + width..]);
                    out
                } else {
                    line.to_owned()
                }
            })
            .collect();
        let moved = moved.join("\n");
        assert_ne!(moved, screen, "{tier:?}: the pointer line was found");
        assert!(
            !mascot_speaks(&moved),
            "{tier:?}: a pointer in cell 14 is no speech:\n{moved}"
        );
    }
}

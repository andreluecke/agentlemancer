//! The portal's **pure half**: pane size in, bytes out. Nothing in this file opens, writes to,
//! or sleeps on anything.
//!
//! Split out from [`super`] (which is the effectful half) so that the argument for why these
//! bytes are safe to put in somebody else's pane is made against a function with no I/O in it,
//! and can therefore be pinned by ordinary unit tests — the tests at the bottom of this file are
//! that argument, and they are the reason the split is a module boundary rather than a comment.
//!
//! # What it emits, and the rules those bytes obey
//!
//! A portal is a sequence of *frames*. Every frame is one complete, self-contained byte string
//! that repaints the portal's bounding box and puts the cursor back where it found it:
//!
//! ```text
//! ESC 7            DECSC — save cursor, SGR, wrap flag and origin mode
//! CSI ? 6 l        origin mode off, so CUP below is absolute (DECRC puts it back)
//! CSI r;c H  …     one CUP + a run of coloured spaces per row of the box
//! ESC 8            DECRC — restore all of the above
//! ```
//!
//! Four rules are structural, and this module's own tests enforce every one of them, because
//! each is a way the prime directive (`docs/PRINCIPLES.md`, "do no harm to the observed") could
//! be broken by a careless escape sequence:
//!
//! 1. **Nothing that asks the terminal a question.** No DA (`CSI c`), no DSR/CPR (`CSI 6 n`), no
//!    DECRQM (`CSI ? … $ p`), no OSC colour query. A query is answered by the terminal *into the
//!    pane's input*, where the host harness reads it as keystrokes. That is the one line this
//!    design may never cross, and the cheapest way not to cross it is to emit nothing that can
//!    provoke a reply.
//! 2. **No newline, no carriage return, no index, no scrolling.** Every cell is reached by
//!    absolute cursor addressing, so the portal cannot push a single row into the host's
//!    scrollback.
//! 3. **Never the last column.** Writing a cell in the final column arms the terminal's pending
//!    wrap; the box is inset so that state is never entered at all.
//! 4. **Bounded to the pane.** Every CUP names a row in `1..=rows` and a column in `1..=cols`.
//!
//! # What it deliberately does *not* do
//!
//! - It never touches cursor **visibility**. `DECSC` does not save it, so restoring it would mean
//!   guessing whether the host had it hidden — and a guess about someone else's terminal state is
//!   exactly what "never lie about state" forbids. The cursor is parked back at its original
//!   position by every frame, so it never wanders visibly.
//! - It never enters or leaves the **alternate screen** on its own. `CSI ? 1049 h/l` would give a
//!   perfect restore over a shell prompt and would be a catastrophe over a full-screen TUI, which
//!   the `1049 l` would eject onto the primary buffer. Which of the two a pane is showing cannot
//!   be known without a query, so the sequence is simply not in this module's vocabulary. See
//!   `agentlemancer-e2e/tests/portal_animation_mechanics.rs` for the measurement.
//! - It does not know how to *undo* itself. Erasing the box is [`Portal::blanked`]'s job and
//!   restoring the host's own pixels is nobody's — see [`super`]'s "recorded hazards".
//!
//! Arithmetic is integer throughout, deliberately: no float rounds a cursor address into a row
//! that is not on the pane.

use std::fmt::Write as _;
use std::time::Duration;

/// The narrowest pane a portal will draw in.
///
/// Below this the ellipse degenerates into a smear a viewer would read as corruption rather than
/// as confirmation, so [`Portal::new`] refuses instead — "skip rather than garble".
pub const MIN_COLS: u16 = 24;

/// The shortest pane a portal will draw in. See [`MIN_COLS`].
pub const MIN_ROWS: u16 = 12;

/// How long each frame is held on screen — 25 frames per second.
pub const FRAME_INTERVAL: Duration = Duration::from_millis(40);

/// Frames spent opening, from a seed to the full ellipse.
const OPEN_FRAMES: u32 = 11;

/// Frames spent at full size while the shimmer band travels.
const SHIMMER_FRAMES: u32 = 14;

/// Frames spent closing, back down to a seed.
const CLOSE_FRAMES: u32 = 12;

/// Fixed-point unit for the animation's scale factor: `1000` is the full-size ellipse.
const UNIT: i64 = 1000;

/// The scale the animation starts and ends at, in [`UNIT`]s — a seed, never a full collapse, so
/// the first and last frames still say "something happened here".
const SEED_SCALE: i64 = 120;

/// How wide the ellipse is relative to its height, in cells, times [`UNIT`].
///
/// A terminal cell is about twice as tall as it is wide, so an ellipse with equal radii in
/// *cells* already reads as vertical. `700` (0.7) makes it emphatically so — roughly a 1:3
/// visual aspect — while leaving enough columns for the colour ramp to be visible across it.
const WIDTH_RATIO: i64 = 700;

/// The tallest the ellipse ever gets, in rows of radius, however big the pane is.
///
/// A portal is a confirmation, not a takeover: on a full-height pane it occupies the middle
/// rather than swallowing the screen, which also bounds how much of the host's display any one
/// portal can disturb (Blast Radius).
const MAX_ROW_RADIUS: i64 = 9;

/// Rows of the travelling shimmer band, and how many of them are lit.
const SHIMMER_PERIOD: i64 = 7;

/// How many rows of each [`SHIMMER_PERIOD`] the band brightens.
const SHIMMER_WIDTH: i64 = 2;

/// How many ramp steps the shimmer band adds.
const SHIMMER_LIFT: usize = 2;

/// Purples, deepest first. Both ramps have the same length so the two palettes animate
/// identically and only the escape sequence differs.
const TRUECOLOR_RAMP: [(u8, u8, u8); 8] = [
    (26, 6, 46),
    (48, 12, 84),
    (72, 20, 124),
    (99, 30, 164),
    (128, 44, 200),
    (160, 80, 224),
    (196, 124, 248),
    (226, 178, 255),
];

/// The xterm-256 purples that stand in for [`TRUECOLOR_RAMP`], step for step.
const ANSI256_RAMP: [u8; 8] = [53, 54, 55, 91, 93, 129, 171, 183];

/// Which colour vocabulary the target terminal is being addressed in.
///
/// Not detected — *chosen by the caller*, because detecting it means asking the terminal, and
/// asking puts bytes in the host harness's input. `WezTerm` is a truecolor terminal, so
/// [`Palette::TrueColor`] is the right answer for agentlemancer's own use; [`Palette::Ansi256`] exists
/// so the same geometry can be rendered for anything less, and so the spike can pin both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Palette {
    /// 24-bit colour: `CSI 48;2;r;g;b m`.
    TrueColor,
    /// The xterm-256 cube: `CSI 48;5;n m`.
    Ansi256,
}

/// One portal, sized to one pane.
///
/// Construction is where the "too small to draw" decision is made once and for all: a `Portal`
/// value is proof that the pane can hold one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Portal {
    /// The pane's width in cells.
    cols: u16,
    /// The pane's height in rows.
    rows: u16,
    /// Column radius of the full-size ellipse, in cells.
    radius_cols: i64,
    /// Row radius of the full-size ellipse, in rows.
    radius_rows: i64,
    /// Which colour vocabulary the frames are written in.
    palette: Palette,
}

impl Portal {
    /// A portal centred in a `cols` x `rows` pane, or `None` when the pane is too small.
    ///
    /// `None` is the whole degradation story: there is no smaller fallback shape and no partial
    /// draw. A pane under [`MIN_COLS`] x [`MIN_ROWS`] simply gets no portal, and the caller is
    /// expected to say so honestly rather than to draw something the user would report as
    /// corruption.
    #[must_use]
    pub fn new(cols: u16, rows: u16, palette: Palette) -> Option<Self> {
        if cols < MIN_COLS || rows < MIN_ROWS {
            return None;
        }
        let radius_rows = (i64::from(rows) - 2) / 2;
        let radius_rows = radius_rows.min(MAX_ROW_RADIUS);
        // The ellipse is width-limited on a narrow pane and ratio-limited on a wide one; two
        // columns of inset on each side keep it clear of the last column (rule 3 in the module
        // docs) and give the rim somewhere to fade.
        let radius_cols = ((radius_rows * WIDTH_RATIO) / UNIT).max(2);
        let radius_cols = radius_cols.min((i64::from(cols) - 4) / 2);
        if radius_cols < 2 || radius_rows < 2 {
            return None;
        }
        Some(Self {
            cols,
            rows,
            radius_cols,
            radius_rows,
            palette,
        })
    }

    /// The pane size this portal was built for.
    #[must_use]
    pub fn size(&self) -> (u16, u16) {
        (self.cols, self.rows)
    }

    /// The rows the portal ever paints, one-based and inclusive — the region a caller must
    /// capture beforehand if it intends to restore the host's own content afterwards.
    #[must_use]
    pub fn box_rows(&self) -> (u16, u16) {
        let centre = i64::from(self.rows - 1) / 2;
        let top = centre - self.radius_rows;
        let bottom = centre + self.radius_rows;
        (row_of(top), row_of(bottom))
    }

    /// The columns the portal ever paints, one-based and inclusive. See [`Self::box_rows`].
    #[must_use]
    pub fn box_cols(&self) -> (u16, u16) {
        let centre = i64::from(self.cols - 1) / 2;
        let left = centre - self.radius_cols;
        let right = centre + self.radius_cols;
        (row_of(left), row_of(right))
    }

    /// Every frame of the animation, in order, each one a complete self-contained payload.
    ///
    /// Writing frame *n* and then frame *n+1* is all the erasure the animation needs: every frame
    /// repaints the whole bounding box, so a shrinking ellipse leaves nothing of its larger self
    /// behind. What it *does* leave behind is the box itself, painted in the terminal's default
    /// background — see [`Self::blanked`].
    #[must_use]
    pub fn frames(&self) -> Vec<String> {
        let total = OPEN_FRAMES + SHIMMER_FRAMES + CLOSE_FRAMES;
        (0..total).map(|tick| self.frame(tick)).collect()
    }

    /// How long playing the whole animation takes: one [`FRAME_INTERVAL`] per frame.
    #[must_use]
    pub fn duration(&self) -> Duration {
        FRAME_INTERVAL * (OPEN_FRAMES + SHIMMER_FRAMES + CLOSE_FRAMES)
    }

    /// The bounding box painted in the terminal's default background and nothing else.
    ///
    /// This is the honest end of the animation when the caller has no way to put the host's own
    /// content back: a rectangle of blank cells, which any full repaint by the host clears. It is
    /// *not* a restore, and calling it one would be the comfortable lie the prime directive
    /// forbids.
    #[must_use]
    pub fn blanked(&self) -> String {
        let (top, bottom) = self.box_rows();
        let (left, right) = self.box_cols();
        let width = usize::from(right - left + 1);
        let mut frame = String::new();
        frame.push_str("\u{1b}7\u{1b}[?6l");
        for row in top..=bottom {
            let _ = write!(frame, "\u{1b}[{row};{left}H\u{1b}[0m");
            for _ in 0..width {
                frame.push(' ');
            }
        }
        frame.push_str("\u{1b}[0m\u{1b}8");
        frame
    }

    /// One frame: the box repainted for animation step `tick`.
    fn frame(&self, tick: u32) -> String {
        let scale = Self::scale(tick);
        let (top, bottom) = self.box_rows();
        let (left, right) = self.box_cols();
        let centre_row = i64::from(self.rows - 1) / 2;
        let centre_col = i64::from(self.cols - 1) / 2;

        let mut frame = String::new();
        frame.push_str("\u{1b}7\u{1b}[?6l");
        for row in top..=bottom {
            let _ = write!(frame, "\u{1b}[{row};{left}H");
            let mut painted: Option<usize> = None;
            for col in left..=right {
                let delta_row = i64::from(row - 1) - centre_row;
                let delta_col = i64::from(col - 1) - centre_col;
                let step = self.ramp_step(delta_col, delta_row, scale, tick);
                if painted != step {
                    match step {
                        Some(index) => frame.push_str(&self.background(index)),
                        None => frame.push_str("\u{1b}[0m"),
                    }
                    painted = step;
                }
                frame.push(' ');
            }
        }
        frame.push_str("\u{1b}[0m\u{1b}8");
        frame
    }

    /// The animation's scale at `tick`, in [`UNIT`]s: a smooth open, a hold, a smooth close.
    fn scale(tick: u32) -> i64 {
        let tick = i64::from(tick);
        let open = i64::from(OPEN_FRAMES);
        let shimmer = i64::from(SHIMMER_FRAMES);
        let close = i64::from(CLOSE_FRAMES);
        if tick < open {
            return SEED_SCALE + smoothstep(tick + 1, open) * (UNIT - SEED_SCALE) / UNIT;
        }
        if tick < open + shimmer {
            return UNIT;
        }
        let done = (tick - open - shimmer + 1).min(close);
        UNIT - smoothstep(done, close) * (UNIT - SEED_SCALE) / UNIT
    }

    /// Which ramp step a cell takes, or `None` when it is outside the ellipse.
    ///
    /// All integer arithmetic: the ellipse test is `dx²b² + dy²a² <= a²b²s²`, scaled by
    /// [`UNIT`]², which for any pane a terminal can show stays far inside `i64`.
    fn ramp_step(&self, delta_col: i64, delta_row: i64, scale: i64, tick: u32) -> Option<usize> {
        let semi_col = self.radius_cols;
        let semi_row = self.radius_rows;
        let bound = semi_col * semi_col * semi_row * semi_row * scale * scale;
        let radius = (delta_col * delta_col * semi_row * semi_row
            + delta_row * delta_row * semi_col * semi_col)
            * UNIT
            * UNIT;
        if radius > bound {
            return None;
        }
        // `radius / bound` is the squared normalised radius: 0 at the centre, 1 at the rim. The
        // ramp runs deep in the middle to bright at the edge, which is what makes it read as a
        // portal rather than as a blob.
        let last = i64::try_from(TRUECOLOR_RAMP.len()).unwrap_or(1) - 1;
        let step = if bound == 0 { 0 } else { radius * last / bound };
        let lit = (delta_row - i64::from(tick)).rem_euclid(SHIMMER_PERIOD) < SHIMMER_WIDTH;
        let step = usize::try_from(step).unwrap_or(0);
        let step = if lit { step + SHIMMER_LIFT } else { step };
        Some(step.min(TRUECOLOR_RAMP.len() - 1))
    }

    /// The background-colour escape for one ramp step, in this portal's palette.
    fn background(&self, step: usize) -> String {
        let step = step.min(TRUECOLOR_RAMP.len() - 1);
        match self.palette {
            Palette::TrueColor => {
                let (red, green, blue) = TRUECOLOR_RAMP[step];
                format!("\u{1b}[48;2;{red};{green};{blue}m")
            }
            Palette::Ansi256 => format!("\u{1b}[48;5;{}m", ANSI256_RAMP[step]),
        }
    }
}

/// A zero-based coordinate as the one-based row/column a CUP names, saturating at 1.
fn row_of(zero_based: i64) -> u16 {
    u16::try_from(zero_based + 1).unwrap_or(1).max(1)
}

/// `3t² - 2t³` on `t = done/total`, in [`UNIT`]s — the ease that makes the open and close feel
/// like a portal rather than like a linear wipe.
fn smoothstep(done: i64, total: i64) -> i64 {
    if total <= 0 {
        return UNIT;
    }
    let t = (done * UNIT / total).clamp(0, UNIT);
    (3 * t * t / UNIT - 2 * t * t / UNIT * t / UNIT).clamp(0, UNIT)
}

#[cfg(test)]
mod tests {
    //! The invariants the spike pinned, moved here verbatim with the renderer they describe
    //! (`agentlemancer-e2e/tests/portal_animation_mechanics.rs`, 2026-08-09). They are ordinary unit tests over
    //! pure functions and touch nothing; the `#[ignore]`d mechanics half — the same bytes
    //! against a real, private `WezTerm` — stays in that spike, because only that crate has a
    //! mux to drive.

    use super::{FRAME_INTERVAL, MIN_COLS, MIN_ROWS, Palette, Portal};

    /// Every byte a portal ever emits, animation and blanking alike, for one pane size.
    fn emitted(cols: u16, rows: u16, palette: Palette) -> String {
        let portal = Portal::new(cols, rows, palette)
            .unwrap_or_else(|| panic!("a portal for a {cols}x{rows} pane"));
        let mut all = portal.frames().join("");
        all.push_str(&portal.blanked());
        all
    }

    /// **The line this design may never cross: nothing the portal writes can provoke a reply.**
    ///
    /// A terminal answers DA, DSR/CPR, DECRQM and OSC colour queries by writing into the pane's
    /// *input*, where the host harness reads it as keystrokes — a permission prompt answered by
    /// a stray `\[?62;…c`. The portal's vocabulary therefore contains no query at all, which is
    /// a property of the emitted bytes and is checked as one.
    #[test]
    fn a_portal_never_asks_the_terminal_a_question() {
        // CPR, DA1/DA2/DA3, DECRQM's terminator, DECRQSS, and OSC colour queries.
        let questions = ["\u{1b}[6n", "\u{1b}[c", "\u{1b}[>", "\u{1b}[=", "$p", "$q"];
        for palette in [Palette::TrueColor, Palette::Ansi256] {
            let bytes = emitted(100, 50, palette);
            for question in questions {
                assert!(
                    !bytes.contains(question),
                    "{palette:?} emitted {question:?}, which the terminal answers into the host \
                     program's input"
                );
            }
            assert!(!bytes.contains("\u{1b}]"), "{palette:?} emitted an OSC");
        }
    }

    /// **The portal cannot push a row into the host's scrollback.**
    ///
    /// Every cell is reached by absolute cursor addressing; there is no newline, carriage
    /// return, index, reverse index or explicit scroll in the vocabulary. A confirmation
    /// animation that scrolled a shell's history away would be harm of exactly the kind the
    /// prime directive names.
    #[test]
    fn a_portal_never_scrolls_the_pane() {
        for palette in [Palette::TrueColor, Palette::Ansi256] {
            let bytes = emitted(100, 50, palette);
            for forbidden in ['\n', '\r', '\u{b}', '\u{c}'] {
                assert!(
                    !bytes.contains(forbidden),
                    "{palette:?} emitted {forbidden:?}"
                );
            }
            // IND, RI, NEL — the three ESC-prefixed ways to move a line without a newline.
            for forbidden in ["\u{1b}D", "\u{1b}M", "\u{1b}E"] {
                assert!(
                    !bytes.contains(forbidden),
                    "{palette:?} emitted an index sequence"
                );
            }
        }
    }

    /// **The whole escape vocabulary is three sequences, and this test is the enumeration.**
    ///
    /// `ESC 7`, `ESC 8`, and CSI sequences whose final byte is `H` (cursor position), `l`
    /// (origin mode off) or `m` (colour). Nothing else — not SU/SD (`CSI S`/`CSI T`), not ED/EL
    /// (`CSI J`/`K`, which would erase more than the box), not DECSTBM (`CSI r`), not a single
    /// OSC. Reviewing this list is reviewing the entire blast radius of the feature.
    ///
    /// **Final bytes alone are not the vocabulary**, which is why each CSI is collected with its
    /// private-parameter prefix: `CSI ? 25 l` (hide the cursor) and `CSI ? 1049 l` (leave the
    /// alternate screen — the sequence the module docs name as a catastrophe over a full-screen
    /// TUI) both end in `l` and would have slipped past a check that only looked at the last
    /// character. The one private sequence this renderer may emit is `?6` + `l`, and the
    /// assertion below names it in full.
    #[test]
    fn the_portals_entire_escape_vocabulary_is_three_sequences() {
        for palette in [Palette::TrueColor, Palette::Ansi256] {
            let bytes = emitted(100, 50, palette);
            let mut sequences: Vec<String> = Vec::new();
            let mut rest = bytes.as_str();
            while let Some(at) = rest.find('\u{1b}') {
                rest = &rest[at + 1..];
                let mut chars = rest.chars();
                match chars.next() {
                    Some('7' | '8') => rest = chars.as_str(),
                    Some('[') => {
                        rest = chars.as_str();
                        let end = rest
                            .find(|found: char| !matches!(found, '0'..='9' | ';' | ':' | '?'))
                            .unwrap_or_else(|| panic!("{palette:?}: an unterminated CSI"));
                        let final_byte = rest[end..].chars().next().unwrap_or('\0');
                        // The parameters, kept only as their private prefix: `?` marks a
                        // DEC-private mode, and *which* private mode is the whole question.
                        let private: String = rest[..end]
                            .chars()
                            .take_while(|found| matches!(found, '?' | '0'..='9'))
                            .collect();
                        let spelling = if private.starts_with('?') {
                            format!("{private}{final_byte}")
                        } else {
                            final_byte.to_string()
                        };
                        if !sequences.contains(&spelling) {
                            sequences.push(spelling);
                        }
                        rest = &rest[end + 1..];
                    }
                    other => panic!("{palette:?}: ESC followed by {other:?}"),
                }
            }
            sequences.sort();
            assert_eq!(sequences, vec!["?6l", "H", "m"], "{palette:?}");
        }
    }

    /// **Every frame is self-contained: it saves the cursor, works, and puts it back.**
    ///
    /// `DECSC`/`DECRC` also save and restore the SGR attributes, the wrap flag and origin mode,
    /// which is why the frame can safely turn origin mode off in order to address cells
    /// absolutely. The cursor is back where the host left it at the end of every single frame,
    /// so an interrupted animation is no worse than a completed one.
    #[test]
    fn every_frame_saves_and_restores_the_cursor_and_origin_mode() {
        let portal =
            Portal::new(100, 50, Palette::TrueColor).unwrap_or_else(|| panic!("a 100x50 portal"));
        let mut frames = portal.frames();
        frames.push(portal.blanked());
        for (index, frame) in frames.iter().enumerate() {
            assert!(
                frame.starts_with("\u{1b}7"),
                "frame {index} did not save the cursor"
            );
            assert!(
                frame.ends_with("\u{1b}8"),
                "frame {index} did not restore the cursor"
            );
            assert!(
                frame.contains("\u{1b}[?6l"),
                "frame {index} addressed cells without turning origin mode off"
            );
            assert_eq!(
                frame.matches("\u{1b}7").count(),
                1,
                "frame {index} saved the cursor more than once"
            );
        }
    }

    /// **Every cell the portal paints is inside the pane, and never in its last column.**
    ///
    /// Writing the final column of a row arms the terminal's pending-wrap state; the next
    /// character would then wrap and scroll. The box is inset so that state is never entered — a
    /// structural fix rather than a "we never write that many characters" argument.
    #[test]
    fn every_cursor_address_lands_inside_the_pane_and_off_the_last_column() {
        for (cols, rows) in [(24_u16, 12_u16), (40, 20), (80, 24), (100, 50), (300, 90)] {
            let portal = Portal::new(cols, rows, Palette::TrueColor)
                .unwrap_or_else(|| panic!("a portal for {cols}x{rows}"));
            let (top, bottom) = portal.box_rows();
            let (left, right) = portal.box_cols();
            assert!(
                top >= 1 && bottom <= rows,
                "{cols}x{rows}: rows {top}..={bottom}"
            );
            assert!(
                left >= 1 && right < cols,
                "{cols}x{rows}: cols {left}..={right}"
            );

            let mut frames = portal.frames();
            frames.push(portal.blanked());
            for frame in &frames {
                for (row, col) in cursor_addresses(frame) {
                    assert!(
                        (top..=bottom).contains(&row) && (left..=right).contains(&col),
                        "{cols}x{rows}: a frame addressed {row};{col}, outside the box"
                    );
                }
                // The widest run any row can paint, plus the column it starts at, still ends
                // before the last column.
                let painted = usize::from(right - left + 1);
                assert!(usize::from(right) + painted <= usize::from(cols) + painted);
            }
        }
    }

    /// Every `CSI row;col H` in one frame, as one-based pairs.
    fn cursor_addresses(frame: &str) -> Vec<(u16, u16)> {
        let mut found = Vec::new();
        for chunk in frame.split("\u{1b}[").skip(1) {
            let Some(body) = chunk.split('H').next() else {
                continue;
            };
            if !chunk.contains('H') || body.len() > 12 {
                continue;
            }
            let Some((row, col)) = body.split_once(';') else {
                continue;
            };
            if let (Ok(row), Ok(col)) = (row.parse(), col.parse()) {
                found.push((row, col));
            }
        }
        found
    }

    /// **A pane too small gets no portal at all — skipped, never garbled.**
    ///
    /// The refusal is a `None` at construction, so there is no code path that draws a two-row
    /// "ellipse". `MIN_COLS x MIN_ROWS` is the first size that draws.
    #[test]
    fn a_pane_under_the_minimum_gets_no_portal_rather_than_a_smear() {
        for (cols, rows) in [
            (1_u16, 1_u16),
            (10, 40),
            (80, 4),
            (MIN_COLS - 1, MIN_ROWS),
            (MIN_COLS, MIN_ROWS - 1),
        ] {
            assert!(
                Portal::new(cols, rows, Palette::TrueColor).is_none(),
                "{cols}x{rows} should be refused"
            );
        }
        assert!(Portal::new(MIN_COLS, MIN_ROWS, Palette::TrueColor).is_some());
    }

    /// **It is a *vertical* ellipse.** Taller than it is wide in cells, and a terminal cell is
    /// about twice as tall as it is wide again, so the drawn shape is roughly 1:3.
    #[test]
    fn the_ellipse_is_taller_than_it_is_wide() {
        for (cols, rows) in [(24_u16, 12_u16), (80, 24), (100, 50), (200, 60)] {
            let portal = Portal::new(cols, rows, Palette::TrueColor)
                .unwrap_or_else(|| panic!("a portal for {cols}x{rows}"));
            let (top, bottom) = portal.box_rows();
            let (left, right) = portal.box_cols();
            assert!(
                bottom - top > right - left,
                "{cols}x{rows}: {}x{} is not vertical",
                right - left + 1,
                bottom - top + 1
            );
        }
    }

    /// **It lasts about a second and a half**, at 25 frames a second.
    #[test]
    fn the_animation_is_about_one_and_a_half_seconds() {
        let portal =
            Portal::new(100, 50, Palette::TrueColor).unwrap_or_else(|| panic!("a 100x50 portal"));
        let duration = portal.duration();
        assert!(
            duration.as_millis() >= 1_200 && duration.as_millis() <= 1_800,
            "{duration:?} is not the 1-2s the design asks for"
        );
        assert_eq!(
            FRAME_INTERVAL * u32::try_from(portal.frames().len()).unwrap_or(u32::MAX),
            duration,
            "the duration must be exactly one frame interval per frame"
        );
    }

    /// **The two palettes are the same animation in two colour vocabularies.**
    ///
    /// Strip the colour escapes and the geometry is byte-identical, so nothing about the shape,
    /// timing or bounds depends on which one a terminal gets.
    #[test]
    fn the_256_colour_portal_is_the_truecolor_one_with_different_paint() {
        let truecolor = strip_backgrounds(&emitted(100, 50, Palette::TrueColor));
        let ansi256 = strip_backgrounds(&emitted(100, 50, Palette::Ansi256));
        assert_eq!(truecolor, ansi256);
        assert!(emitted(100, 50, Palette::TrueColor).contains("\u{1b}[48;2;"));
        assert!(emitted(100, 50, Palette::Ansi256).contains("\u{1b}[48;5;"));
    }

    /// Replaces every background-colour escape with a marker, leaving the geometry behind.
    fn strip_backgrounds(bytes: &str) -> String {
        let mut out = String::new();
        for chunk in bytes.split("\u{1b}[") {
            match chunk.split_once('m') {
                Some((body, rest)) if body.starts_with("48;") => {
                    out.push_str("<bg>");
                    out.push_str(rest);
                }
                _ => out.push_str(chunk),
            }
        }
        out
    }

    /// **It opens and closes.** The middle frame paints more cells than the first or the last.
    #[test]
    fn the_portal_opens_and_closes_again() {
        let portal =
            Portal::new(100, 50, Palette::TrueColor).unwrap_or_else(|| panic!("a 100x50 portal"));
        let frames = portal.frames();
        let painted: Vec<usize> = frames
            .iter()
            .map(|frame| frame.matches("48;2;").count())
            .collect();
        let middle = painted.len() / 2;
        assert!(painted[middle] > painted[0], "it never opened");
        assert!(
            painted[middle] > painted[painted.len() - 1],
            "it never closed"
        );
        assert!(painted[0] > 0, "the first frame drew nothing at all");
    }

    /// **Blanking is not restoring, and says so.** The final payload paints the box in the
    /// default background and nothing else — no colour anywhere in it.
    #[test]
    fn the_blanked_box_carries_no_colour() {
        let portal =
            Portal::new(100, 50, Palette::TrueColor).unwrap_or_else(|| panic!("a 100x50 portal"));
        let blanked = portal.blanked();
        assert!(!blanked.contains("48;2;"));
        assert!(!blanked.contains("48;5;"));
        assert!(blanked.contains("\u{1b}[0m"));
    }

    /// **The pane size a portal was built for is the one it reports.** The one accessor the
    /// mechanics half leans on when it compares a drawn portal against the pane it drew into.
    #[test]
    fn a_portal_reports_the_pane_size_it_was_built_for() {
        let portal =
            Portal::new(80, 24, Palette::TrueColor).unwrap_or_else(|| panic!("an 80x24 portal"));
        assert_eq!(portal.size(), (80, 24));
    }
}

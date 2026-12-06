//! **J30 — the live preview** (Arc 16, `ADR-0034`; R29).
//!
//! Two live fixture agents and agentlemancer at 140 columns — the capped list and the detail pane's
//! curated detail that holds the preview (`ADR-0035`, `ADR-0037`; Q7 (a)): a plain
//! sidebar split of a 160-column window, resized by hand. Every read of a pane is counted by the
//! recording `wezterm`'s `preview`
//! class, with the pane it named; every "no read" is counted over a window that ends after
//! agentlemancer's ticks have listed the mux three more times, and allows **one** read whose start
//! precedes the change — the one possibly in flight (R29).
//!
//! 1. One agent selected → its pane's last rows in the preview.
//! 2. The other selected → the preview shows its rows, and the first pane is read no more.
//! 3. U+2028, U+2029, ZWJ, a tag character, a combining run and C0/C1 bytes written into the
//!    selected agent's pane → agentlemancer's screen shows the placeholders and none of those
//!    characters, and the list column is byte-identical before and after but for the rows' ages,
//!    which the clock moves.
//! 4. An alternate-screen program → its current screen.
//! 5. The agent's pane killed → one of agentlemancer's fixed labels and none of `WezTerm`'s text, then
//!    no further read of that pane.
//! 6. The info overlay over a live agent → no reads while it is drawn.
//! 7. agentlemancer narrowed to 124 (the pane's short form, which draws no preview) → no reads while it
//!    stays there; widened to 125 (the curated detail) → the preview and its reads resume
//!    (Arc 18 R12; was 119 and 120).
//!
//! `#[ignore]`d like every journey.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use agentlemancer_e2e::{
    Harness, PLAIN_LOOK, Placement, WeztermCrossings, detail_column, list_column, window_cols_lua,
};
use anyhow::{Context as _, Result, bail};

/// The skip guard, with the recording `wezterm` installed and the mux window [`WINDOW_COLS`]
/// wide.
macro_rules! harness {
    () => {
        match Harness::start_counting_wezterm_crossings_with_mux_lua(&window_cols_lua(WINDOW_COLS))?
        {
            Some(found) => found,
            None => return Ok(()),
        }
    };
}

/// The mux window's width: room for agentlemancer at [`FACTS_COLS`] beside the shell it splits.
const WINDOW_COLS: u16 = 160;

/// The width agentlemancer is resized to for the preview: the capped list and a 47-column pane drawing
/// the curated detail (Q7 (a), Arc 18 R12).
const FACTS_COLS: u64 = 140;

/// The first agent's title (its first prompt).
const ALPHA: &str = "preview alpha";
/// The second agent's title.
const BETA: &str = "preview beta";

/// How many `cli list` crossings close a "no read" window (see the module doc).
const TICKS_TO_OBSERVE: usize = 3;

/// agentlemancer's width as the mux reports it now: the width its screen was drawn at.
fn width(harness: &Harness, pane: u64) -> Result<u16> {
    Ok(u16::try_from(harness.shape(pane)?.cols)?)
}

/// The detail pane's heading, agentlemancer drawn `cols` wide: the title on its box's top border, the
/// first line right of the list column (`ADR-0035`).
fn heading(screen: &str, cols: u16) -> String {
    detail_column(screen, cols)
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// Whether the detail pane, agentlemancer drawn `cols` wide, draws the preview of `pane` with a row
/// holding `row`. The preview's header is its rule line, `── Preview · pane N · read <age> ago ───`
/// (Arc 17 slice 6 visual pass, the toy's).
fn previews(screen: &str, cols: u16, pane: u64, row: &str) -> bool {
    let detail = detail_column(screen, cols);
    detail
        .lines()
        .any(|line| line.starts_with(&format!("── Preview · pane {pane} ·")))
        && detail.lines().any(|line| line.contains(row))
}

/// Writes `bytes` to `dir/name` and answers the path.
fn screen_file(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    let path = dir.join(name);
    std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
    Ok(path)
}

/// Sixty numbered rows: more than a pane's height, so the last ones are its screen's tail.
fn tail(label: &str) -> Vec<u8> {
    let mut rows = String::new();
    for row in 1..=60 {
        let _ = writeln!(rows, "{label} tail {row:02}");
    }
    rows.into_bytes()
}

/// `list` with each row's age (`agentlemancer_ui`'s `compact_age`: `42s`, `9m`, `13h`, `4d`, `future`,
/// the row's last word, right-aligned) and the blanks aligning it replaced by ` <age>`: the one
/// part of an agent row the clock changes between two reads (`ADR-0035`). Every other
/// byte is kept, so a spill anywhere else in a row still differs.
fn ages_masked(list: &str) -> String {
    let is_age = |word: &str| {
        word == "future"
            || word
                .strip_suffix(['s', 'm', 'h', 'd'])
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    list.lines()
        .map(|line| match line.trim_end().rsplit_once(' ') {
            Some((head, word)) if is_age(word) => format!("{} <age>", head.trim_end()),
            _ => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The recorded crossings from `from` on of class `class`, naming `pane` when given.
fn count(
    crossings: &WeztermCrossings,
    from: usize,
    class: &str,
    pane: Option<u64>,
) -> Result<usize> {
    Ok(crossings
        .all()?
        .iter()
        .skip(from)
        .filter(|crossing| crossing.class == class && pane.is_none_or(|p| crossing.pane == Some(p)))
        .count())
}

/// How many crossings are recorded now: a window's start.
fn mark(crossings: &WeztermCrossings) -> Result<usize> {
    Ok(crossings.all()?.len())
}

/// Waits until agentlemancer has listed the mux [`TICKS_TO_OBSERVE`] times since `from`, then fails if
/// more than one preview read (of `pane`, or of any pane) started since `from`.
fn no_reads_since(
    harness: &Harness,
    crossings: &WeztermCrossings,
    from: usize,
    pane: Option<u64>,
    what: &str,
) -> Result<()> {
    harness.wait_for("agentlemancer's ticks to list the mux again", |_| {
        Ok((count(crossings, from, "wezterm_list", None)? >= TICKS_TO_OBSERVE).then_some(()))
    })?;
    let reads = count(crossings, from, "preview", pane)?;
    if reads > 1 {
        bail!(
            "{what}: {reads} preview reads{} started over three ticks; at most the one in flight \
             may",
            pane.map(|p| format!(" of pane {p}")).unwrap_or_default()
        );
    }
    Ok(())
}

/// Moves the selection onto the agent titled `title`, in the cockpit, every `j` confirmed by the
/// detail pane's heading changing. The pane is titled with the agent's title alone.
fn select_agent(harness: &Harness, pane: u64, title: &str) -> Result<()> {
    const MAX_ROWS: usize = 16;
    let cols = width(harness, pane)?;
    if heading(&harness.text(pane)?, cols) == title {
        return Ok(());
    }
    harness.select_first_crypt_header(pane)?;
    for _ in 0..MAX_ROWS {
        let screen = harness.text(pane)?;
        if heading(&screen, cols) == title {
            return Ok(());
        }
        let before = heading(&screen, cols);
        harness.send(pane, "j")?;
        harness.wait_for_text(pane, "the detail pane to follow the selection", |screen| {
            heading(screen, cols) != before
        })?;
    }
    bail!("no agent titled {title:?} within {MAX_ROWS} rows")
}

/// Whether `ch` is one of the characters the preview's display policy must never let reach the
/// terminal (`ADR-0034`): a C0 control other than the newline, DEL or a C1 control, a line or
/// paragraph separator, a zero-width joiner, or a tag character.
fn forbidden(ch: char) -> bool {
    (ch.is_control() && ch != '\n')
        || matches!(ch, '\u{2028}' | '\u{2029}' | '\u{200D}')
        || ('\u{E0000}'..='\u{E007F}').contains(&ch)
}

/// The journey's world: the harness, its recorder, the folder the fixtures' screens are written
/// in, agentlemancer's pane and the two agents' panes.
struct World {
    harness: Harness,
    crossings: WeztermCrossings,
    screens: PathBuf,
    sidebar: u64,
    alpha: u64,
    beta: u64,
}

impl World {
    /// Two agents, each with its tail on its own screen, and agentlemancer at [`FACTS_COLS`].
    fn start(harness: Harness, crossings: WeztermCrossings) -> Result<Self> {
        let screens = harness.work_dir().with_file_name("j30-screens");
        std::fs::create_dir_all(&screens)
            .with_context(|| format!("creating {}", screens.display()))?;
        let alpha = harness.start_fixture(Placement::NewTab, "j30-alpha")?;
        harness.send_line(alpha, &format!("prompt {ALPHA}"))?;
        let beta = harness.start_fixture(Placement::NewTab, "j30-beta")?;
        harness.send_line(beta, &format!("prompt {BETA}"))?;
        for (pane, label) in [(alpha, "alpha"), (beta, "beta")] {
            let file = screen_file(&screens, &format!("{label}.txt"), &tail(label))?;
            harness.send_line(pane, &format!("screen {}", file.display()))?;
            harness.wait_for_text(pane, &format!("{label}'s tail on its own screen"), |text| {
                text.contains(&format!("{label} tail 60"))
            })?;
        }
        let shell = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
        // EDITED (Arc 20 slice 5, ADR-0052): the journey reads the plain preview's
        // words (`── Preview · pane N ·`); it pins plain (J50 reads the immersive Journal).
        harness.write_config(PLAIN_LOOK)?;
        let sidebar = harness.start_agentlemancer(Placement::SidebarOf(shell))?;
        let cols = width(&harness, sidebar)?;
        harness.wait_for_text(sidebar, "both agents' Cards", |text| {
            let list = list_column(text, cols);
            list.contains(ALPHA) && list.contains(BETA)
        })?;
        harness.resize_to(sidebar, FACTS_COLS)?;
        Ok(Self {
            harness,
            crossings,
            screens,
            sidebar,
            alpha,
            beta,
        })
    }

    /// `cat`s `bytes` onto `pane`'s own screen through the stub's `screen` command.
    fn write_onto(&self, pane: u64, name: &str, bytes: &[u8]) -> Result<()> {
        let file = screen_file(&self.screens, name, bytes)?;
        self.harness
            .send_line(pane, &format!("screen {}", file.display()))
    }

    /// (1) One agent selected: its pane's last rows. (2) The other selected: its rows, and the
    /// first pane read no more.
    fn follows_the_selection(&self) -> Result<()> {
        let (harness, crossings) = (&self.harness, &self.crossings);
        select_agent(harness, self.sidebar, ALPHA)?;
        let cols = width(harness, self.sidebar)?;
        harness.wait_for_text(self.sidebar, "alpha's tail in the preview", |screen| {
            previews(screen, cols, self.alpha, "alpha tail 60")
        })?;

        let switched = mark(crossings)?;
        select_agent(harness, self.sidebar, BETA)?;
        harness.wait_for_text(self.sidebar, "beta's tail in the preview", |screen| {
            previews(screen, cols, self.beta, "beta tail 60") && !screen.contains("alpha tail")
        })?;
        no_reads_since(
            harness,
            crossings,
            switched,
            Some(self.alpha),
            "after the selection left alpha",
        )?;
        if count(crossings, switched, "preview", Some(self.beta))? == 0 {
            bail!("the preview of beta was drawn without a read of beta's pane");
        }
        Ok(())
    }

    /// (3) Hostile bytes into the selected agent's pane: drawn inert, nothing spills.
    fn hostile_bytes_are_inert(&self) -> Result<()> {
        let cols = width(&self.harness, self.sidebar)?;
        let list_before = ages_masked(&list_column(&self.harness.text(self.sidebar)?, cols));
        let mut hostile = Vec::new();
        hostile.extend_from_slice("h1 \u{2028} end\n".as_bytes());
        hostile.extend_from_slice("h2 \u{2029} end\n".as_bytes());
        hostile.extend_from_slice("h3 a\u{200D}b end\n".as_bytes());
        hostile.extend_from_slice("h4 \u{E0041} end\n".as_bytes());
        hostile.extend_from_slice(format!("h5 e{} end\n", "\u{301}".repeat(30)).as_bytes());
        hostile.extend_from_slice(b"h6 \x01\x02\x03\x04\x05\x06\x07\x7f end\n");
        hostile.extend_from_slice("h7 \u{80}\u{81}\u{99} end\n".as_bytes());
        hostile.extend_from_slice(b"beta after hostile\n");
        self.write_onto(self.beta, "hostile.txt", &hostile)?;
        let screen =
            self.harness
                .wait_for_text(self.sidebar, "the hostile rows drawn inert", |screen| {
                    previews(screen, cols, self.beta, "beta after hostile")
                        && ["<U+2028>", "<U+2029>", "<U+200D>", "<U+E0041>", "<U+0301>"]
                            .iter()
                            .all(|placeholder| screen.contains(placeholder))
                })?;
        if let Some(ch) = screen.chars().find(|ch| forbidden(*ch)) {
            bail!(
                "agentlemancer's screen carries U+{:04X} raw:\n{screen}",
                u32::from(ch)
            );
        }
        let list_after = ages_masked(&list_column(&screen, cols));
        if list_after != list_before {
            bail!(
                "the hostile rows spilled into the list column:\nbefore:\n{list_before}\nafter:\n\
                 {list_after}"
            );
        }
        Ok(())
    }

    /// (4) An alternate-screen program: its current screen. (5) The agent's pane killed: a fixed
    /// label, never `WezTerm`'s text, then no more reads of it.
    fn alternate_screen_then_gone(&self) -> Result<()> {
        let (harness, crossings) = (&self.harness, &self.crossings);
        let cols = width(harness, self.sidebar)?;
        let mut alternate = b"\x1b[?1049h\x1b[H".to_vec();
        alternate.extend(tail("alternate"));
        self.write_onto(self.beta, "alternate.txt", &alternate)?;
        harness.wait_for_text(
            self.sidebar,
            "the alternate screen in the preview",
            |screen| {
                previews(screen, cols, self.beta, "alternate tail 60")
                    && !screen.contains("beta after hostile")
            },
        )?;

        harness.cli(&["kill-pane", "--pane-id", &self.beta.to_string()])?;
        let labels = [
            "no verified pane".to_owned(),
            format!("pane {} not readable", self.beta),
        ];
        let screen =
            harness.wait_for_text(self.sidebar, "one of agentlemancer's fixed labels", |s| {
                let detail = detail_column(s, cols);
                labels.iter().any(|label| detail.contains(label.as_str()))
            })?;
        for wezterm_words in ["no such pane", "ERROR", "wezterm >"] {
            if screen.contains(wezterm_words) {
                bail!("WezTerm's own words reached agentlemancer's screen:\n{screen}");
            }
        }
        let gone = mark(crossings)?;
        no_reads_since(
            harness,
            crossings,
            gone,
            Some(self.beta),
            "after beta's pane went away",
        )
    }

    /// (6) The info overlay over a live agent: no reads while it is drawn. (7) Narrowed to 124,
    /// where the pane draws its short form — the agent's title in the border, no preview: no
    /// reads (but the one possibly in flight); widened to 125, the curated detail again: the
    /// preview and its reads resume — the cut is the short form's (`ADR-0037`).
    /// EDITED (Arc 18 slice 2; was 119 (M) and 120 (L)).
    fn reads_only_while_drawn(&self) -> Result<()> {
        let (harness, crossings) = (&self.harness, &self.crossings);
        let cols = width(harness, self.sidebar)?;
        let alpha_previewed = |screen: &str| previews(screen, cols, self.alpha, "alpha tail 60");
        select_agent(harness, self.sidebar, ALPHA)?;
        harness.wait_for_text(self.sidebar, "alpha's preview again", alpha_previewed)?;
        let overlaid = mark(crossings)?;
        harness.send(self.sidebar, "i")?;
        harness.wait_for_text(self.sidebar, "the info overlay over alpha", |screen| {
            // `i` on an agent's row is the info overlay on its worktree, which names the agent.
            !screen.contains("Preview · pane")
                && screen.contains("esc close")
                && screen.contains(&format!("{ALPHA} · "))
        })?;
        no_reads_since(harness, crossings, overlaid, None, "under the overlay")?;
        harness.send(self.sidebar, "\u{1b}")?;
        harness.wait_for_text(
            self.sidebar,
            "alpha's preview after the overlay",
            alpha_previewed,
        )?;

        let narrowed = mark(crossings)?;
        harness.resize_to(self.sidebar, 124)?;
        let short_cols = width(harness, self.sidebar)?;
        harness.wait_for_text(self.sidebar, "alpha's short form at 124", |screen| {
            !screen.contains("Preview · pane")
                && heading(screen, short_cols) == ALPHA
                && list_column(screen, short_cols).contains(ALPHA)
        })?;
        no_reads_since(
            harness,
            crossings,
            narrowed,
            None,
            "in the short form at 124 columns",
        )?;
        let widened = mark(crossings)?;
        harness.resize_to(self.sidebar, 125)?;
        let facts_cols = width(harness, self.sidebar)?;
        harness.wait_for_text(self.sidebar, "alpha's preview at 125", |screen| {
            previews(screen, facts_cols, self.alpha, "alpha tail 60")
        })?;
        harness.wait_for("a new read of alpha at 125", |_| {
            Ok((count(crossings, widened, "preview", Some(self.alpha))? > 0).then_some(()))
        })
    }
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j30_the_preview_follows_the_selection_draws_inert_and_reads_only_while_drawn() -> Result<()> {
    let (harness, crossings) = harness!();
    let world = World::start(harness, crossings)?;
    world.follows_the_selection()?;
    world.hostile_bytes_are_inert()?;
    world.alternate_screen_then_gone()?;
    world.reads_only_while_drawn()
}

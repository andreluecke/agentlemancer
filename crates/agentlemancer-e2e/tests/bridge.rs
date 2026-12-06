//! J17: sidebar arming and the focus-reading touch through a real agentlemancer and a private mux.
//!
//! Arc 22 slice 4's desk (ruling OP-12, ADR-0025's amendment of
//! 2026-11-13): `wezterm cli list-clients` is the cockpit's only source of a focused pane id; the bridge's focus feed is
//! retired and never read. A Card armed by a click or `ctrl-t` is cast at the pane a later reading names when **both** the
//! reading at arming and that reading are `Known` and name different panes, the pane existed at arming, is one the
//! cockpit points at (not its own, not parked) and passes the cast's own eligibility. A headless mux lists no client, so
//! the readings are scripted through a recording `wezterm` on the cockpit's `PATH` (`support/focus_shim.rs`); every
//! script is consumed as a state (two cockpit readings logged after it was written), never slept for.
//!
//! The retired feed is the control: a record a v4 module would have appended is inert.
//!
//! The touch is a **transition**, not a level (review finding D3): the arming keeps the last reading
//! it consumed and advances it on every accepted reading, a reading counts as a gesture only when its gather was
//! requested *after* the arming, and a transition is consumed even when its Cast is refused. `transitions` pins the two
//! ways a remembered level could become repeated gestures: a gather requested before the arming and delivered after it
//! (a slow GUI: the shim *holds* one reading), and a refused target that becomes eligible without another focus change.

#[path = "support/focus_shim.rs"]
mod focus_shim;

use std::path::PathBuf;

use agentlemancer_e2e::playground::{ClickButton, mouse_report};
use agentlemancer_e2e::{Harness, MUX_COLS, Marked, Placement, list_column};
use anyhow::{Context as _, Result, ensure};
use focus_shim::{calls, client_on, timed_wezterm};

const SESSION: &str = "bridge-j17-session";

/// The scripted `list-clients` answers and the log of the cockpit's calls.
struct Script {
    clients: PathBuf,
    log: PathBuf,
}

impl Script {
    /// Makes the cockpit read a GUI client looking at `pane`, and returns once it has read that answer at least twice
    /// (the first of the two may belong to a gather begun before the write; the second is fresh).
    fn focus_on(&self, harness: &Harness, pane: u64) -> Result<()> {
        let since = now_ns()?;
        std::fs::write(&self.clients, client_on(pane)).context("scripting the reading")?;
        self.await_readings(harness, since, 2, &format!("the script named pane {pane}"))
    }

    /// Returns once the cockpit has *begun* `count` readings after `since` (each is a gather requested after it).
    fn await_readings(
        &self,
        harness: &Harness,
        since: u128,
        count: usize,
        what: &str,
    ) -> Result<()> {
        harness.wait_for(&format!("{count} cockpit readings after {what}"), |_| {
            let read = calls(&self.log)?
                .iter()
                .filter(|call| call.is("list-clients") && call.at_ns > since)
                .count();
            Ok((read >= count).then_some(()))
        })
    }

    fn held_path(&self) -> PathBuf {
        PathBuf::from(format!("{}.held", self.clients.display()))
    }

    /// Scripts a reading naming `pane` and makes the cockpit's **next** reading a held one: it captures that answer,
    /// begins (its gather is requested now) and answers only after [`Self::release`]. Returns once it is in flight.
    fn hold_next_reading(&self, harness: &Harness, pane: u64) -> Result<()> {
        std::fs::write(&self.clients, client_on(pane)).context("scripting the held reading")?;
        std::fs::write(format!("{}.hold", self.clients.display()), "")
            .context("holding the next reading")?;
        harness.wait_for(
            &format!("a reading naming pane {pane} to be held in flight"),
            |_| Ok(self.held_path().exists().then_some(())),
        )
    }

    /// Lets the held reading answer, and returns once it has.
    fn release(&self, harness: &Harness) -> Result<()> {
        std::fs::write(format!("{}.release", self.clients.display()), "")
            .context("releasing the held reading")?;
        harness.wait_for("the held reading to answer", |_| {
            Ok((!self.held_path().exists()).then_some(()))
        })
    }
}

fn now_ns() -> Result<u128> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("the clock")?
        .as_nanos())
}

/// What a v4 module would have appended to the retired feed. Nothing reads it any more.
fn append_to_the_retired_feed(harness: &Harness, pane: u64) -> Result<()> {
    use std::io::Write as _;
    let observed = harness.pane(pane)?;
    let directory = harness.data_dir().join("bridge");
    std::fs::create_dir_all(&directory).context("creating the retired feed's folder")?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("focus.jsonl"))
        .context("opening the retired focus feed")?
        .write_all(
            format!(
                "{{\"v\":1,\"kind\":\"focus\",\"pane\":{},\"tab\":{},\"window\":{},\"at\":1}}\n",
                observed.pane_id, observed.tab_id, observed.window_id
            )
            .as_bytes(),
        )
        .context("appending one record to the retired focus feed")
}

fn wait_armed(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.wait_for_text(sidebar, "the sidebar armed footer", |text| {
        text.contains(armed_word(harness)) && text.contains("bridge")
    })?;
    Ok(())
}

/// The word the footer's armed clause starts with in the presentation this run chose (`armed`, or
/// `picked` in the plain words).
fn armed_word(harness: &Harness) -> &'static str {
    agentlemancer_core::lexicon::Term::Armed.display(harness.words())
}

/// The 0-based screen row of the Card's title line, searched in the list column of agentlemancer alone in its tab
/// ([`MUX_COLS`] wide, M: the list alone), so a detail pane's heading could never be counted (R20).
fn card_row(screen: &str) -> Result<u16> {
    let row = list_column(screen, MUX_COLS)
        .lines()
        .position(|line| line.contains("bridge destination"))
        .context("the Card's title line is on screen")?;
    u16::try_from(row).context("a screen row fits u16")
}

/// Selects the Session's Card with a left click: the selection is first put on the first Crypt header and the click is
/// confirmed by the selection moving onto the Card's row (`ADR-0035` Y4: a click on the selected Card arms it).
fn select_by_click(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.wait_for_text(sidebar, "the Session's Card row to be drawn", |text| {
        text.contains("bridge destination")
    })?;
    harness.select_first_crypt_header(sidebar)?;
    harness.send(
        sidebar,
        &mouse_report(
            card_row(&harness.text(sidebar)?)?,
            5,
            ClickButton::Left,
            false,
        ),
    )?;
    harness.wait_for_sidebar(sidebar, "the click to select the Card", |screen| {
        screen.marked() == Marked::Card
    })?;
    Ok(())
}

/// Arms the Session's Card by mouse: a click selects it, and a second click on the selected Card arms it.
fn arm_by_click(harness: &Harness, sidebar: u64) -> Result<()> {
    select_by_click(harness, sidebar)?;
    harness.send(
        sidebar,
        &mouse_report(
            card_row(&harness.text(sidebar)?)?,
            5,
            ClickButton::Left,
            false,
        ),
    )?;
    wait_armed(harness, sidebar)
}

fn wait_refused_cat(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.wait_for_text(
        sidebar,
        "the reading to refuse the cat pane by name",
        |text| text.contains("cat"),
    )?;
    Ok(())
}

/// Disarms (`esc`), dismisses the refusal (`esc`), makes the cockpit read a client looking at `looking_at` — the
/// reading an arming now taken is stamped with — and arms again by a click.
fn rearm_looking_at(
    harness: &Harness,
    script: &Script,
    sidebar: u64,
    looking_at: u64,
) -> Result<()> {
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(
        sidebar,
        "Escape to disarm before dismissing the refusal",
        |text| !text.contains(armed_word(harness)) && text.contains("cat"),
    )?;
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "the old cat refusal to clear", |text| {
        !text.contains("cat")
    })?;
    script.focus_on(harness, looking_at)?;
    arm_by_click(harness, sidebar)
}

struct World<'a> {
    harness: &'a Harness,
    script: &'a Script,
    sidebar: u64,
    agent: u64,
    bystander: u64,
    cat: u64,
    /// A pane that runs `cat` (refused by name) until it reads end-of-file, then `exec`s a shell: the same pane id.
    late: u64,
    destination: u64,
    spell_ready: PathBuf,
    spell_path: PathBuf,
}

fn negatives(world: &World<'_>) -> Result<()> {
    let (harness, script, sidebar) = (world.harness, world.script, world.sidebar);
    let bystander_tab = harness.pane(world.bystander)?.tab_id;

    // A pane born after arming is no touch, though a reading names it.
    let newcomer = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let newcomer_tab = harness.pane(newcomer)?.tab_id;
    script.focus_on(harness, newcomer)?;
    script.focus_on(harness, world.cat)?;
    wait_refused_cat(harness, sidebar)?;
    ensure!(
        harness.pane(newcomer)?.tab_id == newcomer_tab,
        "a pane born after arming became a touch"
    );
    // The cat refusal itself proves the arming survived; its flash outranks the armed clause.
    rearm_looking_at(harness, script, sidebar, world.bystander)?;

    // Armed while the reading named the bystander: the cockpit's own pane is never one it points at.
    let sidebar_tab = harness.pane(sidebar)?.tab_id;
    script.focus_on(harness, sidebar)?;
    script.focus_on(harness, world.cat)?;
    wait_refused_cat(harness, sidebar)?;
    ensure!(
        harness.pane(sidebar)?.tab_id == sidebar_tab,
        "the cockpit targeted itself"
    );
    rearm_looking_at(harness, script, sidebar, world.bystander)?;

    // A reading that names what it named at arming is no touch: history cannot become a gesture. Then the retired
    // feed's record naming the destination is inert.
    script.focus_on(harness, world.bystander)?;
    append_to_the_retired_feed(harness, world.destination)?;
    script.focus_on(harness, world.bystander)?;
    ensure!(
        harness.pane(world.bystander)?.tab_id == bystander_tab
            && harness.pane(world.agent)?.tab_id != harness.pane(world.destination)?.tab_id,
        "an unchanged reading or a feed record cast something"
    );
    wait_armed_or_refused(harness, sidebar)?;
    script.focus_on(harness, world.cat)?;
    wait_refused_cat(harness, sidebar)?;
    ensure!(
        harness.pane(world.bystander)?.tab_id == bystander_tab,
        "disarmed history cast later"
    );
    rearm_looking_at(harness, script, sidebar, world.bystander)
}

/// The armed clause is on screen, or the cat refusal's flash that outranks it: either way the arming stands.
fn wait_armed_or_refused(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.wait_for_text(sidebar, "the arming to stand", |text| {
        text.contains(armed_word(harness)) || text.contains("cat")
    })?;
    Ok(())
}

/// The tabs of the three panes a wrongly cast Card would move or displace.
fn tabs(world: &World<'_>) -> Result<[u64; 3]> {
    Ok([
        world.harness.pane(world.agent)?.tab_id,
        world.harness.pane(world.destination)?.tab_id,
        world.harness.pane(world.late)?.tab_id,
    ])
}

/// A transition is consumed once, and only a gather requested after the arming can be one (D3). Starts and ends armed
/// while the reading names the bystander.
fn transitions(world: &World<'_>) -> Result<()> {
    let (harness, script, sidebar) = (world.harness, world.script, world.sidebar);
    let before = tabs(world)?;

    // (1) A slow GUI: a reading naming the destination is requested *before* the click that arms, and answered after
    // it. The arming's own baseline is the earlier reading (the bystander); the late answer is history, not a gesture,
    // and the level that follows is no transition either.
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "Escape to clear the armed footer", |text| {
        !text.contains(armed_word(harness))
    })?;
    script.hold_next_reading(harness, world.destination)?;
    arm_by_click(harness, sidebar)?;
    let released = now_ns()?;
    script.release(harness)?;
    script.await_readings(harness, released, 3, "the held reading answered")?;
    ensure!(
        tabs(world)? == before,
        "a reading requested before the arming, delivered after it, cast the Card"
    );
    wait_armed_or_refused(harness, sidebar)?;
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "Escape to clear the armed footer", |text| {
        !text.contains(armed_word(harness))
    })?;
    script.focus_on(harness, world.bystander)?;
    arm_by_click(harness, sidebar)?;

    // (2) A refused target that becomes eligible with no further focus change: the pane runs `cat` (refused by name,
    // the arming stands), then reads end-of-file and `exec`s a shell. The reading never changes again, so nothing is
    // cast: the refused transition was consumed.
    script.focus_on(harness, world.late)?;
    wait_refused_cat(harness, sidebar)?;
    harness.send(world.late, "\x04")?;
    harness.send(world.late, "echo late-$((6*7))\r")?;
    harness.wait_for_text(world.late, "the pane to become a shell", |text| {
        text.contains("late-42")
    })?;
    script.focus_on(harness, world.late)?;
    ensure!(
        tabs(world)? == before,
        "a refused touch cast the Card once its target became eligible, with no new focus change"
    );
    wait_armed_or_refused(harness, sidebar)?;

    // The arming stood throughout: a real transition to another pane is a gesture again (the positive follows).
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "Escape to clear the armed footer", |text| {
        !text.contains(armed_word(harness))
    })?;
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "the old refusal to clear", |text| {
        !text.contains("cat")
    })?;
    script.focus_on(harness, world.bystander)?;
    arm_by_click(harness, sidebar)
}

fn cast_and_land(world: &World<'_>) -> Result<()> {
    let destination_before = world.harness.pane(world.destination)?;
    world.script.focus_on(world.harness, world.destination)?;
    world
        .harness
        .wait_for_pane("the Session pane to land in the destination tab", |pane| {
            pane.pane_id == world.agent && pane.tab_id == destination_before.tab_id
        })?;
    world.harness.wait_for_text(
        world.sidebar,
        "the armed footer to clear after landing",
        |text| !text.contains(armed_word(world.harness)),
    )?;
    let displaced = world.harness.pane(world.destination)?;
    ensure!(
        displaced.window_id != destination_before.window_id,
        "the displaced shell was not Banished"
    );
    // The landed cast leaves its news flash ("Call: moved …") in the footer, and a news clause outranks the armed
    // clause — dismiss it before the Spell phase arms again, so that phase's armed word can be observed.
    world.harness.send(world.sidebar, "\x1b")?;
    world.harness.wait_for_text(
        world.sidebar,
        "the landing news to be dismissed before re-arming",
        |text| !text.contains("Call:"),
    )?;
    Ok(())
}

// The Spellbook's key line reads `enter choose`, not `enter cast`; the waits below name the overlay's title and the
// Spell row instead.
fn spell_routing(world: &World<'_>) -> Result<()> {
    let harness = world.harness;
    harness.send(world.sidebar, "S")?;
    harness.wait_for_text(world.sidebar, "Spellbook list", |text| {
        text.contains(agentlemancer_core::lexicon::Term::Spellbook.display(harness.words()))
            && text.contains("bridge-running")
    })?;
    harness.send(world.sidebar, "j\r")?;
    harness.wait_for("the bridge Spell to start", |_| {
        Ok(world.spell_ready.exists().then_some(()))
    })?;
    harness.send(world.sidebar, "\x1b")?;
    harness.wait_for_text(world.sidebar, "Spellbook list after transcript", |text| {
        text.contains(agentlemancer_core::lexicon::Term::Spellbook.display(world.harness.words()))
            && text.contains("bridge-running")
    })?;
    harness.send(world.sidebar, "\x1b")?;
    arm_by_click(harness, world.sidebar)?;
    harness.send(world.sidebar, "q")?;
    harness.wait_for_text(world.sidebar, "q to refuse while the Spell runs", |text| {
        text.contains("bridge-running") && text.contains("running")
    })?;
    ensure!(
        !harness
            .processes_matching(&world.spell_path.to_string_lossy())?
            .is_empty(),
        "q quit or cancelled the running Spell"
    );
    harness.send(world.sidebar, "\x1b")?;
    harness.send(world.sidebar, "\x1b")?;
    harness.wait_for("the second Escape to cancel the Spell", |_| {
        Ok(harness
            .processes_matching(&world.spell_path.to_string_lossy())?
            .is_empty()
            .then_some(()))
    })?;
    harness.send(world.sidebar, "\x1b")?;
    arm_by_click(harness, world.sidebar)
}

#[test]
#[ignore = "J17 needs a real private WezTerm mux"]
fn j17_the_arming_touch_is_a_known_reading_at_arming_and_another_known_pane_now() -> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = Harness::start_with_mux_lua_and_path_shims("", shims.path())? else {
        return Ok(());
    };
    let scripts = tempfile::TempDir::new().context("a temp dir for the scripted readings")?;
    let script = Script {
        clients: scripts.path().join("clients"),
        log: scripts.path().join("wezterm.log"),
    };
    timed_wezterm(shims.path(), &script.log, &script.clients)?;
    let spell_ready = harness.data_dir().join("bridge-spell-ready");
    // The Spell is matched by its world-specific PATH, never by the bare name — a leaked Spell of an earlier world
    // would otherwise match forever.
    let spell_path = harness.write_spell(
        "bridge-running",
        &format!(
            "#!/bin/sh\nprintf ready > '{}'\nwhile :; do :; done\n",
            spell_ready.display()
        ),
    )?;
    harness.write_transcript(SESSION, "bridge destination")?;
    harness.track(&[SESSION])?;
    let agent = harness.start_fixture(Placement::NewTab, SESSION)?;
    let bystander = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let cat = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/cat"])?;
    let destination = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let late = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &["/bin/sh", "-c", "cat; exec sh"],
    )?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    // The client looks at the cockpit's own pane when the first arming is taken.
    script.focus_on(&harness, sidebar)?;

    // Both sidebar inputs arm, and Escape removes exactly that layer.
    arm_by_click(&harness, sidebar)?;
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "Escape to clear the armed footer", |text| {
        !text.contains(armed_word(&harness))
    })?;
    harness.send(sidebar, "\x14")?; // ctrl-t
    wait_armed(&harness, sidebar)?;

    let world = World {
        harness: &harness,
        script: &script,
        sidebar,
        agent,
        bystander,
        cat,
        late,
        destination,
        spell_ready,
        spell_path,
    };
    // A reading naming the pane the arming was taken on is no touch; arm while the reading names the cockpit's pane
    // (as above), so the first negative's newcomer and the cat differ from it.
    negatives(&world)?;
    // Transitions are consumed once, and only a gather requested after the arming counts (D3).
    transitions(&world)?;
    // The positive: armed while the reading named the bystander, a reading naming the destination casts there.
    cast_and_land(&world)?;
    spell_routing(&world)
}

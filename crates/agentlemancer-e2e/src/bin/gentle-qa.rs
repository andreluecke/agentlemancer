//! **`gentle-qa` — the QA playground driver.** A tests-only fixture binary that brings up a sandboxed
//! agentlemancer inside a private headless `WezTerm` and lets an outside driver — a person, or the
//! adversarial QA agent of `.claude/agents/qa-adversary.md` — see what the user sees and do what
//! the user does, one command at a time.
//!
//! **Never shipped and never installed.** It lives in `crates/agentlemancer-e2e`, which is
//! `publish = false`, and it exists for exactly one purpose: driving a throwaway sandbox.
//!
//! ```text
//! cargo build --workspace                                  # the agentlemancer under test
//! cargo run -q -p agentlemancer-e2e --bin gentle-qa -- up --agents 2
//! # -> session: /var/folders/…/agentlemancer-qa-XXXX/qa-session.json
//! cargo run -q -p agentlemancer-e2e --bin gentle-qa -- screen --session <path>
//! cargo run -q -p agentlemancer-e2e --bin gentle-qa -- keys --session <path> j j enter
//! cargo run -q -p agentlemancer-e2e --bin gentle-qa -- down --session <path>
//! ```
//!
//! # What it can and cannot touch
//!
//! Every child it starts gets a cleared environment whose `$HOME`, `$XDG_*`,
//! `$AGENTLEMANCER_DATA_DIR` and `$WEZTERM_UNIX_SOCKET` all resolve inside one temp tree
//! (`agentlemancer_e2e::playground::assert_sandboxed` re-checks that on **every** invocation, before
//! anything is started). `up` refuses to go on unless the socket answers with the single pane only
//! a freshly started private mux server has. `down` deletes only a tree carrying the marker file
//! this tool wrote, and signals only the one pid its session file names. The user's real
//! `WezTerm`, real `~/.claude`, real opencode files and real agentlemancer data dir are unreachable
//! from here by construction, not by care.
//!
//! # Output
//!
//! Plain text, one fact per line, `key: value` — meant to be read by a language model as easily as
//! by a person. Failures name what was expected and what was found, and a timeout prints the last
//! screen it saw rather than only that time ran out.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use agentlemancer_e2e::playground::{
    ClickButton, FOCUS_GAINED_BYTES, FOCUS_LOST_BYTES, KEY_NAMES, LITERAL_PREFIX, Playground,
    StubHarness, UpOptions, decode_keyspec, mouse_report, show_bytes,
};
use anyhow::{Context as _, Result, bail};

/// The whole command line, printed on any usage error.
///
/// The `--harness` choices on the `spawn-agent` line are built from [`StubHarness::ALL`] — the
/// same source `spawn_agent`'s own `--harness` refusal reads from — rather than spelled out a
/// second time by hand, so a stub harness added to the enum can never leave this text listing
/// only the old ones (L-a).
fn usage() -> String {
    let harnesses = StubHarness::ALL
        .map(|harness| harness.token().to_owned())
        .join("|");
    format!(
        "\
gentle-qa — drive a sandboxed agentlemancer in a private headless WezTerm (tests-only fixture)

USAGE:
  gentle-qa up [--agents N] [--dead N] [--portal] [--cols N --rows N] [--timeout-ms N]
           [--theme <name>] [--tier ascii|unicode|nerdfont] [--per-state true|false]
           [--theme-line '<raw toml line>']... [--no-color]
  gentle-qa screen  --session <file> [--pane <id>] [--wait-for <text>] [--escapes] [--timeout-ms N]
  gentle-qa keys    --session <file> <keyspec>...
  gentle-qa click   --session <file> <row> [--col N] [--right] [--ctrl]
  gentle-qa focus   --session <file> --lost|--gained
  gentle-qa activate --session <file> --pane <id>
  gentle-qa spawn-pane --session <file> [--kind shell|editor|busy]
  gentle-qa agent   --session <file> <pane-id> <command>...
  gentle-qa spawn-agent --session <file> [--harness {harnesses}] [--dead]
  gentle-qa spawn-agent --session <file> --harness opencode --session-id <existing-id>
  gentle-qa spawn-agent --session <file> --detached
  gentle-qa doctor  --session <file> [--explain <session-id-prefix>]
  gentle-qa down    --session <file>
  gentle-qa --help

{USAGE_REFERENCE}"
    )
}

/// The per-command reference, `usage()`'s own second half — split into its own `const` (rather
/// than kept inline) purely to keep `usage()` itself under `clippy::too_many_lines`; it carries no
/// interpolation of its own, unlike the `USAGE:` block above it, which needs `StubHarness::ALL`.
const USAGE_REFERENCE: &str = "\
up            starts a private mux server, a real agentlemancer sidebar, and N live stub Sessions.
              --dead N adds Sessions that really ran and really ended, so their Cards are Dead.
              --portal writes `arrivals.mode = \"portal\"` and designates a Portal pane.
              --cols/--rows start every pane of the playground at that size — how the sidebar's
              narrow-width promises get probed. It prints the session file path every other
              command needs.
              --theme/--tier/--per-state write a `[theme]` table into the sandbox `config.toml`
              *before* the sidebar spawns (`ADR-0014`), one key per flag given — an omitted flag
              omits that key, so agentlemancer's own default applies. `--theme` accepted values today:
              cold_crypt, votive, seance — but the string is written VERBATIM, on purpose: a name
              no shipped theme answers to (e.g. `--theme bogus`) drives agentlemancer's `[theme]`
              carve-out — the ONE table that degrades to its own default and starts anyway
              instead of refusing (`ADR-0014`'s Consequences, corrected by QA round 2) — which
              nothing else in this driver can reach. `--tier` is ascii, unicode, or nerdfont;
              `--per-state` is true or false.
              --theme-line '<raw toml line>' appends one line VERBATIM inside `[theme]`, after
              any `--theme`/`--tier`/`--per-state` keys — repeatable, in the order given. This is
              what drives a wrong TYPE for a known key (`--theme-line 'per_state = \"true\"'`, a
              string where the schema wants a boolean) or an unknown key inside the table
              (`--theme-line 'contrast = \"more\"'`), neither of which `--theme`/`--tier`/
              `--per-state` alone can spell, since all three always write a value of the right
              TOML kind. It also chooses the presentation (`ADR-0051`):
              `--theme-line 'mode = \"plain\"'` (or immersive; an invalid value drives the
              `invalid theme mode` notice), and `--theme-line 'harnesses.cc.avatar = \"x\"'`
              drives the harness customization notices.
              --no-color sets `NO_COLOR=1` in the sidebar pane's own child environment only — not
              the shared sandbox environment every other child gets, which stays closed
              (hermeticity: `agentlemancer_e2e::playground::assert_sandboxed` re-verifies that shared
              list on every invocation, and `NO_COLOR` is not one of the doors it names).

screen        the sidebar's visible text (or --pane <id> for any pane), under the pane map.
              --wait-for <text> polls until the text appears rather than sleeping; a miss exits
              non-zero and still prints the last screen. Matching is always against the PLAIN
              text, even with --escapes.
              --escapes passes `--escapes` through to `wezterm cli get-text`, returning the raw
              SGR/ANSI a real terminal would have received (colour and style codes included)
              instead of plain text. Default is plain.

keys          sends a keyspec to the SIDEBAR only, in one write — so `keys c c c` is a burst and
              three separate `keys c` invocations are three spaced presses.
              Each word is: a named key, `ctrl+<letter>`, `lit:<text>` (types the text even when
              it spells a key name), or plain text typed as itself. `:` and `-` are not key
              names, so a Finder query token — `st:waiting`, `-b:buried`, `c:proj` — survives as
              itself with no `lit:` needed. The collision is narrower and easy to miss: a BARE
              keyspec word that is ALSO one of the named keys above (`up`, `down`, `left`,
              `right`, `tab`, `space`, `enter`/`return`, `esc`/`escape`, `backspace`,
              `shift+up`/`shift+down`) decodes to that key, not to itself — `keys clean up`
              sends the letters `clean` and then the UP ARROW, never the word `up` (confirmed
              live: the query line reads `clean`, not `cleanup`, until the second word is spelled
              `lit:up`). This only bites a *free-text* query word that happens to spell a key
              name; no facet key, alias, or value in the registry does.

finder        a compound recipe, not a command of its own. Open it with `keys f`; type a query
              with `keys <word>...` (space-separated argv words become space-separated keyspec
              words in one write — `keys st:waiting` and `keys -b:buried` are each one word,
              `keys wave lit:up` is two); read `n of m` with
              `screen --wait-for 'N of M'` rather than guessing how long a keystroke takes to
              land; flip the sort with `keys ctrl+s` (confirmed live: the indicator flips
              `match`/`age` and is never swallowed by the terminal's own flow control — the
              playground already clears the child environment, and agentlemancer's raw mode disables
              software flow control the way every other raw-mode program does) or click it
              directly once you know its column — `screen` to read where `match`/`age` sits on
              the title row, then `click 0 --col N`. `esc` then `keys f` again is how to clear a
              query rather than backspacing it character by character: opening the Finder always
              resets the query to empty (`ADR-0016`).

focus         delivers one terminal focus-report to the SIDEBAR only, the same way `keys` sends a
              keyspec (one `wezterm cli send-text --no-paste` write, no trailing newline).
              --gained sends CSI I (focus gained); --lost sends CSI O (focus lost) — exactly the
              bytes a real terminal sends and `terminal.rs` parses as `Event::FocusGained` /
              `Event::FocusLost`. Exactly one of the two is required.

activate      focuses one pane — `wezterm cli activate-pane` — which is the gesture
              touch-to-target actually observes (`ADR-0017`). It is NOT the same thing as
              `focus`, and the two are easy to confuse: `focus` delivers a *terminal focus
              report* to the sidebar's own stdin (whether agentlemancer's pane is highlighted), while
              this changes which pane is its TAB's active pane, which is what `wezterm cli list`
              reports as `is_active` and what agentlemancer reads on the next tick.
              Prints the pane map afterwards, so the new `active` column is visible.
              The limit worth knowing before writing an expectation: `is_active` is PER TAB, and
              nothing names a window's active tab. Activating a pane that was ALREADY its tab's
              active pane when the Session was armed is a no-op as far as agentlemancer is concerned
              — deliberately, since it cannot know which tab-active pane a person was looking at.

spawn-pane    one bystander pane, running no agent at all — the material a cast's Card-or-costless
              eligibility rule refuses or permits (`ADR-0017`). --kind is:
              shell (default)  `/bin/sh` and nothing else — the COSTLESS case, which a cast may
                               take;
              editor           `/bin/cat`, one process that is not a shell — REFUSED, and the
                               refusal must name `cat`;
              busy             `/bin/sh -c 'sleep 600; :'`, a shell with a job under it — REFUSED,
                               and the refusal must name `sleep`: what a cast would HIDE is what
                               gets named. The shell around it is not named, and neither is a
                               prompt helper like gitstatusd — neither is what a Banish would
                               hide. Which of several JOBS is in the foreground is still not
                               known and still not guessed, so two jobs are both named.
              Prints the new pane id and the pane map. These panes are the playground's to close:
              `down` takes them with everything else, and nothing else may kill them.

targeting     a compound recipe, not a command of its own. `keys f` to open the Finder, `keys
              ctrl+t` to arm the selected Session (the banner reads `armed <title>`), then EITHER
              `activate --pane <id>` to touch a pane, OR `keys enter` to open the pane picker
              inside the same overlay and `keys j`/`keys enter` to pick one. `keys esc` peels ONE
              layer per press: picker -> armed -> plain Finder -> closed. A cast at an ineligible
              pane must leave the Session ARMED and say why, naming the program — check with
              `screen --wait-for 'cat'` after `spawn-pane --kind editor`.

click         a synthesized SGR mouse click on the SIDEBAR only, at 0-based <row> (and --col,
              default 0) — the same coordinates agentlemancer's own hit-testing uses.
              --right / --ctrl are the come-here gestures of agentlemancer's key map.

agent         one scripted line to a stub Harness's pane, from the stub's own vocabulary:
              claude:   prompt <text> | busy <text> | tool <name> | ask | permission |
                        burst <n> <name> | screen <path> | wipe | end
              opencode: end                (it emits no events at all, on purpose)
              Refused for any pane that is not a stub the playground started.

spawn-agent   one more stub Session. --dead runs it and ends it, leaving a Dead Card.
              --harness opencode --session-id <id> starts a SECOND opencode process naming an
              EXISTING Session (its argv carries `--session <id>`, exactly like the first one) —
              the Contested shape (badge + Jump/Call/Slay all refused, naming both panes). <id>
              must already be a Session this sandbox's own Catalog knows about — `gentle-qa doctor`
              is what validates it, and a typo is an error here, never a silent no-op.
              --detached starts a claude-style stub with NO pane and no tty at all, as a plain
              background process (never through `wezterm cli spawn`) — the Detached shape
              (badge + Jump/Call refused, L1-only liveness through a `sessions/<pid>.json`
              status file this command writes itself). It idles harmlessly until `down`, which
              is the only thing that may ever stop it — never a raw `kill`.

doctor        `agentlemancer doctor` against the sandbox's own data dir.

down          closes every pane, stops the private mux server, removes the temp tree.

This binary is a test fixture. It is never installed, and it can only ever reach the private
sandbox it created — see the module docs for the guards.";

fn main() -> ExitCode {
    match run() {
        Ok(report) => {
            print!("{report}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("gentle-qa: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Parses argv and carries out the one command it names.
fn run() -> Result<String> {
    let usage = usage();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(subcommand) = args.first() else {
        bail!("no command given.\n\n{usage}");
    };
    let rest = &args[1..];
    match subcommand.as_str() {
        "--help" | "-h" | "help" => Ok(format!("{usage}\n")),
        "up" => up(rest),
        "screen" => screen(rest),
        "keys" => keys(rest),
        "click" => click(rest),
        "focus" => focus(rest),
        "activate" => activate(rest),
        "spawn-pane" => spawn_pane(rest),
        "agent" => agent(rest),
        "spawn-agent" => spawn_agent(rest),
        "doctor" => doctor(rest),
        "down" => down(rest),
        other => bail!("no such command {other:?}.\n\n{usage}"),
    }
}

// -- the commands --------------------------------------------------------------------------

/// `up` — build a whole sandbox and leave it running.
fn up(args: &[String]) -> Result<String> {
    let usage = usage();
    let mut options = UpOptions::default();
    let mut cols: Option<u16> = None;
    let mut rows: Option<u16> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--agents" => options.agents = value_of(args, &mut index, "--agents")?,
            "--dead" => options.dead = value_of(args, &mut index, "--dead")?,
            "--cols" => cols = Some(value_of(args, &mut index, "--cols")?),
            "--rows" => rows = Some(value_of(args, &mut index, "--rows")?),
            "--timeout-ms" => {
                let millis: u64 = value_of(args, &mut index, "--timeout-ms")?;
                options.timeout = Duration::from_millis(millis);
            }
            "--portal" => options.portal = true,
            "--theme" => options.theme_name = Some(string_of(args, &mut index, "--theme")?),
            "--tier" => options.theme_tier = Some(string_of(args, &mut index, "--tier")?),
            "--per-state" => {
                options.theme_per_state = Some(value_of(args, &mut index, "--per-state")?);
            }
            "--theme-line" => {
                options
                    .theme_lines
                    .push(string_of(args, &mut index, "--theme-line")?);
            }
            "--no-color" => options.no_color = true,
            other => bail!("`up` does not take {other:?}.\n\n{usage}"),
        }
        index += 1;
    }
    // Both or neither: a pane has one size, and half of one would be a guess about the other half.
    options.size = match (cols, rows) {
        (None, None) => None,
        (Some(cols), Some(rows)) => Some((cols, rows)),
        _ => bail!("`--cols` and `--rows` go together: a pane has both, or the mux's own default"),
    };

    let playground = Playground::up(&options)?;
    let state = playground.state();
    let mut report = String::new();
    let _ = writeln!(report, "session: {}", playground.session_file().display());
    let _ = writeln!(report, "root: {}", state.root.display());
    // Both candidates' own paths and modified times when `up` chose between them, never just the
    // winner — the mtime-newer rule (`playground::find_agentlemancer_bin`) is worth nothing if the
    // choice it made is not the thing printed here.
    let agentlemancer_line = playground
        .bin_choice_report()
        .map_or_else(|| state.agentlemancer.display().to_string(), str::to_owned);
    let _ = writeln!(report, "agentlemancer: {agentlemancer_line}");
    let _ = writeln!(report, "mux-pid: {}", state.mux_pid);
    let _ = writeln!(report, "arrivals-mode: {}", state.arrivals_mode);
    let _ = writeln!(report, "work-dir: {}", playground.work_dir().display());
    let _ = writeln!(report, "sidebar-pane: {}", playground.sidebar()?);
    report.push('\n');
    report.push_str(&playground.pane_map()?);
    report.push('\n');
    let _ = writeln!(
        report,
        "next: gentle-qa screen --session {}",
        playground.session_file().display()
    );
    Ok(report)
}

/// `screen` — the pane map, then one pane's visible text.
fn screen(args: &[String]) -> Result<String> {
    let usage = usage();
    let mut session = None;
    let mut pane = None;
    let mut wait_for: Option<String> = None;
    let mut escapes = false;
    let mut timeout = agentlemancer_e2e::playground::DEFAULT_TIMEOUT;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--session" => session = Some(path_of(args, &mut index, "--session")?),
            "--pane" => pane = Some(value_of(args, &mut index, "--pane")?),
            "--wait-for" => wait_for = Some(string_of(args, &mut index, "--wait-for")?),
            "--escapes" => escapes = true,
            "--timeout-ms" => {
                let millis: u64 = value_of(args, &mut index, "--timeout-ms")?;
                timeout = Duration::from_millis(millis);
            }
            other => bail!("`screen` does not take {other:?}.\n\n{usage}"),
        }
        index += 1;
    }
    let playground = attach(session, timeout)?;
    let pane = match pane {
        Some(pane) => pane,
        None => playground.sidebar()?,
    };

    let mut report = playground.pane_map()?;
    report.push('\n');
    // `--wait-for` always matches against PLAIN text, `--escapes` or not: SGR/ANSI bytes inside a
    // substring match would make "does this text appear" depend on exactly which styles happen to
    // wrap it, which is not a promise this driver can make.
    if let Some(needle) = &wait_for {
        match playground.wait_for_text(pane, &format!("{needle:?}"), |text| {
            text.contains(needle.as_str())
        }) {
            Ok(_) => {
                let _ = writeln!(report, "wait-for: matched {needle:?}");
            }
            Err(error) => {
                // The screen is the point: print it, then fail honestly.
                print!("{report}");
                return Err(error).context(format!(
                    "waiting for {needle:?} on pane {pane} — the promise and the screen \
                     disagree, or the wait was too short"
                ));
            }
        }
    }
    let text = if escapes {
        playground.screen_escaped(pane)?
    } else {
        playground.screen(pane)?
    };
    let _ = writeln!(report, "== screen: pane {pane} ==");
    report.push_str(&text);
    if !text.ends_with('\n') {
        report.push('\n');
    }
    report.push_str("== end screen ==\n");
    Ok(report)
}

/// `keys` — a keyspec to the sidebar, in one write.
fn keys(args: &[String]) -> Result<String> {
    let mut session = None;
    let mut spec: Vec<String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--session" => session = Some(path_of(args, &mut index, "--session")?),
            "--keys-help" => return Ok(keys_help()),
            other => spec.push(other.to_owned()),
        }
        index += 1;
    }
    let bytes = decode_keyspec(&spec)?;
    let playground = attach(session, agentlemancer_e2e::playground::DEFAULT_TIMEOUT)?;
    playground.send_to_sidebar(&bytes)?;
    Ok(format!(
        "sent to sidebar (pane {}): {}\nnote: agentlemancer polls about once a second — read the \
         result with `screen --wait-for <text>`, never with a sleep\n",
        playground.sidebar()?,
        show_bytes(&bytes)
    ))
}

/// The keyspec vocabulary, printed from its single source.
fn keys_help() -> String {
    let mut help = String::from("keyspec words:\n");
    for (name, bytes) in KEY_NAMES {
        let _ = writeln!(help, "  {name:<12} {}", show_bytes(bytes));
    }
    help.push_str("  ctrl+<letter> the control code\n");
    let _ = writeln!(
        help,
        "  {LITERAL_PREFIX}<text>    types <text> even when it spells a key name"
    );
    help.push_str("  anything else is typed as itself, character by character\n");
    help
}

/// `click` — a synthesized SGR mouse click on the sidebar.
fn click(args: &[String]) -> Result<String> {
    let usage = usage();
    let mut session = None;
    let mut row: Option<u16> = None;
    let mut col: u16 = 0;
    let mut button = ClickButton::Left;
    let mut ctrl = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--session" => session = Some(path_of(args, &mut index, "--session")?),
            "--col" => col = value_of(args, &mut index, "--col")?,
            "--right" => button = ClickButton::Right,
            "--ctrl" => ctrl = true,
            other if row.is_none() => {
                row = Some(other.parse().with_context(|| {
                    format!("`click` takes a 0-based row first, found {other:?}")
                })?);
            }
            other => bail!("`click` does not take a second position ({other:?}).\n\n{usage}"),
        }
        index += 1;
    }
    let Some(row) = row else {
        bail!("`click` needs a 0-based row.\n\n{usage}");
    };
    let bytes = mouse_report(row, col, button, ctrl);
    let playground = attach(session, agentlemancer_e2e::playground::DEFAULT_TIMEOUT)?;
    playground.send_to_sidebar(&bytes)?;
    Ok(format!(
        "clicked sidebar (pane {}) at row {row} col {col} button {button:?} ctrl={ctrl}\nbytes: {}\n",
        playground.sidebar()?,
        show_bytes(&bytes)
    ))
}

/// `focus` — one terminal focus-report to the sidebar, sent the same way `keys` sends a keyspec.
fn focus(args: &[String]) -> Result<String> {
    let usage = usage();
    let mut session = None;
    let mut gained = false;
    let mut lost = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--session" => session = Some(path_of(args, &mut index, "--session")?),
            "--gained" => gained = true,
            "--lost" => lost = true,
            other => bail!("`focus` does not take {other:?}.\n\n{usage}"),
        }
        index += 1;
    }
    let (bytes, name) = match (gained, lost) {
        (true, false) => (FOCUS_GAINED_BYTES, "gained"),
        (false, true) => (FOCUS_LOST_BYTES, "lost"),
        (false, false) => bail!("`focus` needs exactly one of --lost / --gained.\n\n{usage}"),
        (true, true) => {
            bail!("`focus` takes exactly one of --lost / --gained, not both.\n\n{usage}")
        }
    };
    let playground = attach(session, agentlemancer_e2e::playground::DEFAULT_TIMEOUT)?;
    playground.send_to_sidebar(bytes)?;
    Ok(format!(
        "sent focus {name} to sidebar (pane {}): {}\n",
        playground.sidebar()?,
        show_bytes(bytes)
    ))
}

/// `activate` — focus one pane, the gesture touch-to-target observes (`ADR-0017`).
///
/// Deliberately a different command from [`focus`], which delivers a *terminal focus report* to
/// the sidebar's own stdin. These are two different questions about two different things, and a
/// driver that spelled them the same way would make a QA finding about one look like a finding
/// about the other.
fn activate(args: &[String]) -> Result<String> {
    let usage = usage();
    let mut session = None;
    let mut pane: Option<u64> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--session" => session = Some(path_of(args, &mut index, "--session")?),
            "--pane" => pane = Some(value_of(args, &mut index, "--pane")?),
            other => bail!("`activate` does not take {other:?}.\n\n{usage}"),
        }
        index += 1;
    }
    let Some(pane) = pane else {
        bail!("`activate` needs --pane <id>.\n\n{usage}");
    };
    let playground = attach(session, agentlemancer_e2e::playground::DEFAULT_TIMEOUT)?;
    playground.cli(&["activate-pane", "--pane-id", &pane.to_string()])?;
    let mut report = format!("activated pane {pane}\n\n");
    report.push_str(&playground.pane_map()?);
    Ok(report)
}

/// `spawn-pane` — one bystander pane, for a cast's eligibility rule to refuse or permit.
fn spawn_pane(args: &[String]) -> Result<String> {
    let usage = usage();
    let mut session = None;
    let mut kind = "shell".to_owned();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--session" => session = Some(path_of(args, &mut index, "--session")?),
            "--kind" => kind = string_of(args, &mut index, "--kind")?,
            other => bail!("`spawn-pane` does not take {other:?}.\n\n{usage}"),
        }
        index += 1;
    }
    // Refused before a playground is attached to, exactly as `spawn-agent` refuses a contradiction:
    // a driver typing a nonsense kind deserves an immediate answer, not a wait on a mux socket.
    let command: &[&str] = match kind.as_str() {
        "shell" => &["/bin/sh"],
        "editor" => &["/bin/cat"],
        // The trailing `:` is load-bearing: without it most shells exec the last command and the
        // pane ends up with ONE process, which is the `editor` case wearing a different name.
        "busy" => &["/bin/sh", "-c", "sleep 600; :"],
        other => {
            bail!("no such pane kind {other:?}; expected `shell`, `editor` or `busy`.\n\n{usage}")
        }
    };
    let playground = attach(session, agentlemancer_e2e::playground::DEFAULT_TIMEOUT)?;
    let cwd = playground.work_dir();
    let pane = playground.spawn_pane(agentlemancer_e2e::Placement::NewTab, &cwd, command)?;
    let mut report = format!("spawned a {kind} pane: {pane}\n\n");
    report.push_str(&playground.pane_map()?);
    Ok(report)
}

/// `agent` — one scripted line to a stub Harness's pane.
fn agent(args: &[String]) -> Result<String> {
    let usage = usage();
    let mut session = None;
    let mut pane: Option<u64> = None;
    let mut command: Vec<String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--session" => session = Some(path_of(args, &mut index, "--session")?),
            other if pane.is_none() => {
                pane =
                    Some(other.parse().with_context(|| {
                        format!("`agent` takes a pane id first, found {other:?}")
                    })?);
            }
            other => command.push(other.to_owned()),
        }
        index += 1;
    }
    let Some(pane) = pane else {
        bail!("`agent` needs a pane id.\n\n{usage}");
    };
    if command.is_empty() {
        bail!("`agent` needs a command for the stub.\n\n{usage}");
    }
    let playground = attach(session, agentlemancer_e2e::playground::DEFAULT_TIMEOUT)?;
    let said = playground.agent_command(pane, &command.join(" "))?;
    Ok(format!("{said}\n"))
}

/// `spawn-agent` — one more stub Session, or one of the two shapes bolted onto an existing one:
/// `--session-id` (Contested) and `--detached` (Detached).
fn spawn_agent(args: &[String]) -> Result<String> {
    let usage = usage();
    let mut session = None;
    let mut harness = StubHarness::Claude;
    let mut harness_given = false;
    let mut dead = false;
    let mut session_id: Option<String> = None;
    let mut detached = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--session" => session = Some(path_of(args, &mut index, "--session")?),
            "--harness" => {
                let token = string_of(args, &mut index, "--harness")?;
                harness = StubHarness::parse(&token).ok_or_else(|| {
                    let expected = StubHarness::ALL
                        .map(|harness| format!("`{}`", harness.token()))
                        .join(" or ");
                    anyhow::anyhow!("no such stub harness {token:?}; expected {expected}")
                })?;
                harness_given = true;
            }
            "--dead" => dead = true,
            "--session-id" => session_id = Some(string_of(args, &mut index, "--session-id")?),
            "--detached" => detached = true,
            other => bail!("`spawn-agent` does not take {other:?}.\n\n{usage}"),
        }
        index += 1;
    }

    // Every combination that is a contradiction on its face is refused here, before a playground
    // is even attached to: a QA driver typing a nonsense combination deserves an immediate
    // answer, not a wait on a mux socket first.
    if session_id.is_some() {
        if dead || detached {
            bail!(
                "`--session-id` combines with neither `--dead` nor `--detached`: it makes an \
                 *existing* Session contested by starting a second process that names it, never \
                 a Session of its own to start or end.\n\n{usage}"
            );
        }
        if harness != StubHarness::Opencode {
            bail!(
                "`--session-id` is opencode-only: argv attribution deliberately excludes Claude \
                 Code (`ADR-0002`'s 2026-08-09 addendum, point 4) — `claude --resume <id>` forks \
                 a new Session id, so the id on a claude command line names the *predecessor*, \
                 never the running process, and trusting it would pin a live process's liveness \
                 to a Session that already ended. Pass `--harness opencode`.\n\n{usage}"
            );
        }
    }
    if detached {
        if dead {
            bail!(
                "`--detached` combines with neither `--dead`: a detached process is alive by \
                 construction, and `--dead` starts and ends a Session of its own — they don't \
                 combine.\n\n{usage}"
            );
        }
        if harness_given && harness != StubHarness::Claude {
            bail!(
                "`--detached` only spawns claude-style stubs — the real-world detached case \
                 (`ADR-0006`); opencode's own detached shape would go through the argv channel \
                 instead (`spawn-agent --session-id`), which is a different shape from this one. \
                 Pass no `--harness`, or `--harness claude`.\n\n{usage}"
            );
        }
    }

    let mut playground = attach(session, agentlemancer_e2e::playground::DEFAULT_TIMEOUT)?;

    if let Some(existing) = session_id {
        let said = playground.spawn_agent_contested(&existing)?;
        let mut report = format!("{said}\n\n");
        report.push_str(&playground.pane_map()?);
        return Ok(report);
    }

    if detached {
        let said = playground.spawn_agent_detached()?;
        let mut report = format!("{said}\n\n");
        report.push_str(&playground.pane_map()?);
        return Ok(report);
    }

    let said = playground.spawn_agent(harness, dead)?;
    let mut report = format!("{said}\n\n");
    report.push_str(&playground.pane_map()?);
    Ok(report)
}

/// `doctor` — the real `agentlemancer doctor`, against the sandbox.
fn doctor(args: &[String]) -> Result<String> {
    let usage = usage();
    let mut session = None;
    let mut explain = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--session" => session = Some(path_of(args, &mut index, "--session")?),
            "--explain" => explain = Some(string_of(args, &mut index, "--explain")?),
            other => bail!("`doctor` does not take {other:?}.\n\n{usage}"),
        }
        index += 1;
    }
    let playground = attach(session, agentlemancer_e2e::playground::DEFAULT_TIMEOUT)?;
    playground.doctor(explain.as_deref())
}

/// `down` — stop everything this session file names, and remove its tree.
fn down(args: &[String]) -> Result<String> {
    let usage = usage();
    let mut session = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--session" => session = Some(path_of(args, &mut index, "--session")?),
            other => bail!("`down` does not take {other:?}.\n\n{usage}"),
        }
        index += 1;
    }
    let Some(session) = session else {
        bail!("`down` needs `--session <file>`; `gentle-qa up` prints the path.\n\n{usage}");
    };
    // Opened without the liveness probe on purpose: a playground whose mux has already died is
    // exactly the one whose temp tree still needs removing, and refusing to open it would strand
    // that tree with no command able to reach it.
    let playground =
        Playground::attach_for_teardown(&session, agentlemancer_e2e::playground::DEFAULT_TIMEOUT)?;
    playground.down()
}

// -- argument plumbing ---------------------------------------------------------------------

/// Opens the playground a `--session` names.
fn attach(session: Option<PathBuf>, timeout: Duration) -> Result<Playground> {
    let usage = usage();
    let Some(session) = session else {
        bail!("this command needs `--session <file>`; `gentle-qa up` prints the path.\n\n{usage}");
    };
    Playground::attach(&session, timeout)
}

/// The value after a flag, parsed.
fn value_of<T: std::str::FromStr>(args: &[String], index: &mut usize, flag: &str) -> Result<T>
where
    T::Err: std::fmt::Display,
{
    let raw = string_of(args, index, flag)?;
    raw.parse()
        .map_err(|error| anyhow::anyhow!("`{flag}` was given {raw:?}, which is not valid: {error}"))
}

/// The raw value after a flag.
fn string_of(args: &[String], index: &mut usize, flag: &str) -> Result<String> {
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("`{flag}` needs a value, and there is nothing after it"))
}

/// The path after a flag.
fn path_of(args: &[String], index: &mut usize, flag: &str) -> Result<PathBuf> {
    Ok(PathBuf::from(string_of(args, index, flag)?))
}

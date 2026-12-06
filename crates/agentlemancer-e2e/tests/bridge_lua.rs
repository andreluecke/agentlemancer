//! The bridge module's handlers, executed (`ADR-0038`): the generated module runs under the
//! real `wezterm`'s own Lua — `wezterm --config-file <case.lua> ls-fonts --text a` — and no GUI.
//!
//! The private mux the journeys use is headless and never runs a GUI callback, so the module is
//! evaluated here instead, by the same interpreter a user's `WezTerm` loads it with. Each case's
//! config replaces `wezterm.mux` with fake panes and windows that record `activate()`, `focus()`
//! and any write, loads the module, calls `apply_to_config`, and fires the handler through
//! `wezterm.emit` (synchronous: measured 2026-10-18 on the operator's nightly). `niri` is a
//! recording stand-in on a private `PATH` that holds only it and the few tools it needs, and
//! `NIRI_SOCKET` always names a path inside the case's temp dir — never the operator's compositor.
//! `wezterm.background_child_process` is replaced by a recorder (one that may raise) except in
//! the cases that prove the real spawn reaches the stand-in, whose action may exit nonzero.
//! Emitted titles are fed to doctor's own parser (`agentlemancer_system::niri::parse_window_marks`).
//!
//! `#[ignore]`d like the journeys: it needs `wezterm` (`agentlemancer_e2e::wezterm_binary`).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use agentlemancer_e2e::wezterm_binary;
use agentlemancer_system::bridge::{
    FOCUS_USER_VAR, FocusToken, MODULE_TEMPLATE, quote_lua_path, render_module,
};
use agentlemancer_system::niri::{WindowMarks, parse_window_marks};
use anyhow::{Context as _, Result, bail, ensure};
use tempfile::TempDir;

/// The pane every case asks for, and the window the fake mux puts it in.
const TARGET_PANE: u64 = 42;
const TARGET_WINDOW: u64 = 3;

/// The bytes of the token every case's module is rendered with, and that token as the module spells it.
const INSTALLED_BYTES: [u8; 16] = [
    0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef,
];
const INSTALLED_TOKEN: &str = "0123456789abcdef0123456789abcdef";

/// A well-formed token that is not the installed one.
const WRONG_TOKEN: &str = "fedcba9876543210fedcba9876543210";

/// The placeholder an unrendered template carries where the token goes.
const PLACEHOLDER_TOKEN: &str = "__AGENTLEMANCER_FOCUS_TOKEN__";

/// How long a case's `wezterm` may run before the test kills it and fails: far above a normal
/// evaluation (about a second), far below the stalled stand-in's own 30 s.
const GUARD: Duration = Duration::from_secs(12);

/// What a stalled lookup may cost the whole evaluation, startup included: `timeout -k 0.2 0.5`
/// bounds the lookup to about 0.7 s; without `-k` a TERM-ignoring child would hold it to the
/// guard.
const STALL_BOUND: Duration = Duration::from_secs(5);

/// The tools the stand-in needs, linked into the case's private `PATH` — and nothing else, so no
/// real `niri` is ever reachable.
const TOOLS: &[&str] = &["sh", "cat", "sed", "sleep", "dirname", "timeout"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Niri {
    /// No `niri` on the private `PATH` at all.
    Absent,
    /// Answers the lookup with `windows.json`, `PID` replaced by the GUI's own pid.
    Answers(&'static str),
    /// Exits 1 on the lookup.
    Fails,
    /// Prints something that is not JSON.
    Garbage,
    /// Ignores TERM, says it is ready, then sleeps 30 s.
    Stalls,
}

/// Whether a fake call — the pane's `activate()`, the GUI window's `focus()` — succeeds or raises
/// an error after recording itself.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Call {
    Succeeds,
    Refused,
}

/// What `wezterm.background_child_process` is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Background {
    /// A recorder.
    Recorded,
    /// A recorder that then raises a Lua error.
    Throws,
    /// The real spawn; the stand-in's action exits 0.
    Real,
    /// The real spawn; the stand-in's action says so in its log, then exits 1.
    RealFailing,
}

/// What a fake pane answers to `get_domain_name()` (`ADR-0025`'s 2026-11-13 amendment): the module acts only when
/// **both** the pane that made the request (the handler's `pane` argument, the cockpit's own) and the pane it names
/// are hosted by the GUI itself, the `local` domain. The source decides what the numeric id means (a client-domain
/// source names a *server's* id), so it is judged before the target is looked up.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Domain {
    /// The GUI's own domain: `local`.
    Local,
    /// A client domain's name (`unix`): the pane's ids are the server's, not the GUI's own.
    Client,
    /// The method raises a Lua error.
    Throws,
    /// The pane has no such method at all.
    Missing,
}

/// What the case's focused window does after the request: nothing, a status update with a tiled tab, or one whose
/// two panes lie on top of each other (the geometry heal's trigger).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    None,
    Tiled,
    Overlapping,
    /// Overlapping panes in a window that is fullscreen.
    OverlappingFullscreen,
    /// Overlapping panes in a window that is not focused.
    OverlappingUnfocused,
    /// Overlapping rectangles one of which is a zoomed pane's.
    OverlappingZoomed,
    /// Overlapping panes, the status update delivered twice inside the five-second gate.
    OverlappingTwice,
}

/// What precedes the pane id in the request's value (`ADR-0025`'s 2026-12-03 amendment), and which module is loaded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Token {
    /// The installed module's token and `:`: what the cockpit writes.
    Installed,
    /// Another well-formed token and `:`.
    Wrong,
    /// No token at all: the bare pane id, what bridge v2–v5 accepted from any printed bytes.
    Missing,
    /// The installed token in upper case.
    Uppercase,
    /// The installed token with no `:` before the pane id.
    NoSeparator,
    /// The installed token with one more hex digit.
    Longer,
    /// The unrendered template is loaded, and the request carries its placeholder: a module whose own token is not
    /// 32 hex digits answers nothing.
    Unrendered,
}

#[derive(Clone, Copy)]
struct Case {
    niri: Niri,
    socket: bool,
    marked: bool,
    name: &'static str,
    value: &'static str,
    activation: Call,
    focus: Call,
    background: Background,
    niri_titles: bool,
    status: Status,
    /// The target pane's domain (the pane the numeric id names in the GUI's own mux).
    domain: Domain,
    /// The source pane's domain (the pane whose terminal sent the request).
    source: Domain,
    /// The token the request carries, and which module is loaded.
    token: Token,
}

const BASE: Case = Case {
    niri: Niri::Answers(ONE_MATCH),
    socket: true,
    marked: true,
    name: FOCUS_USER_VAR,
    value: "42",
    activation: Call::Succeeds,
    focus: Call::Succeeds,
    background: Background::Recorded,
    niri_titles: false,
    status: Status::None,
    domain: Domain::Local,
    source: Domain::Local,
    token: Token::Installed,
};

/// One `WezTerm` window of this GUI carries the target's marker; another GUI's window carries the
/// same marker; a third window of this GUI carries `·w13`, whose suffix contains `3`.
const ONE_MATCH: &str = r#"[
  {"id": 5, "title": "zsh ·w1", "pid": PID, "app_id": "org.wezfurlong.wezterm"},
  {"id": 7, "title": "[2/2] zsh ·w3", "pid": PID, "app_id": "org.wezfurlong.wezterm"},
  {"id": 8, "title": "zsh ·w3", "pid": 1, "app_id": "org.wezfurlong.wezterm"},
  {"id": 9, "title": "zsh ·w13", "pid": PID, "app_id": "org.wezfurlong.wezterm"}
]"#;

/// Two windows of this GUI end with the target's marker.
const TWO_MATCHES: &str = r#"[
  {"id": 7, "title": "zsh ·w3", "pid": PID, "app_id": "org.wezfurlong.wezterm"},
  {"id": 11, "title": "vim ·w3", "pid": PID, "app_id": "org.wezfurlong.wezterm"}
]"#;

/// No window ends with the target's marker: only another GUI's and a longer id.
const NO_MATCH: &str = r#"[
  {"id": 8, "title": "zsh ·w3", "pid": 1, "app_id": "org.wezfurlong.wezterm"},
  {"id": 9, "title": "zsh ·w13", "pid": PID, "app_id": "org.wezfurlong.wezterm"}
]"#;

const STAND_IN: &str = r#"#!/bin/sh
dir=$(dirname "$0")/..
printf '%s\n' "$*" >> "$dir/niri.log"
if [ "$1 $2" != "msg --json" ]; then
  if [ -e "$dir/action.fails" ]; then
    echo 'action exits 1' >> "$dir/niri.log"
    exit 1
  fi
  exit 0
fi
case "$(cat "$dir/niri.mode")" in
  answers) sed "s/PID/$(cat "$dir/gui.pid")/g" "$dir/niri.windows" ;;
  fails) exit 1 ;;
  garbage) echo 'not json' ;;
  stalls)
    trap '' TERM
    echo $$ > "$dir/stall.pid"
    exec sleep 30
    ;;
esac
"#;

struct Ran {
    events: Vec<String>,
    niri: Vec<String>,
    elapsed: Duration,
    dir: TempDir,
}

impl Ran {
    fn has(&self, line: &str) -> bool {
        self.events.iter().any(|event| event == line)
    }

    fn position(&self, line: &str) -> Option<usize> {
        self.events.iter().position(|event| event == line)
    }

    fn feed_written(&self) -> bool {
        self.dir.path().join("feed.jsonl").exists()
    }

    fn cwd_entries(&self) -> Result<usize> {
        Ok(std::fs::read_dir(self.dir.path().join("cwd"))
            .context("reading the case's working directory")?
            .count())
    }
}

fn which(tool: &str) -> Result<PathBuf> {
    ["/usr/bin", "/bin"]
        .iter()
        .map(|dir| Path::new(dir).join(tool))
        .find(|path| path.is_file())
        .with_context(|| format!("`{tool}` in /usr/bin or /bin, which the stand-in needs"))
}

fn lua_string(text: &str) -> Result<String> {
    quote_lua_path(Path::new(text)).context("a UTF-8 literal")
}

#[expect(
    clippy::too_many_lines,
    reason = "one generated Lua program: the fake mux, the handlers, the emissions"
)]
fn config(case: &Case, dir: &Path) -> Result<String> {
    let dir_literal = lua_string(&dir.to_string_lossy())?;
    let module_literal = lua_string(&dir.join("module.lua").to_string_lossy())?;
    let mut lua = format!(
        "local wezterm = require 'wezterm'\n\
         local DIR = {dir_literal}\n\
         local out = io.open(DIR .. '/events.log', 'w')\n\
         local function log(s) out:write(s, '\\n'); out:flush() end\n\
         local pid_file = io.open(DIR .. '/gui.pid', 'w')\n\
         pid_file:write(string.format('%d', wezterm.procinfo.pid()))\n\
         pid_file:close()\n\
         local handlers = {{}}\n\
         local real_on = wezterm.on\n\
         wezterm.on = function(name, f) log('on ' .. name); handlers[name] = f; return real_on(name, f) end\n"
    );
    match case.background {
        Background::Recorded => lua.push_str(
            "wezterm.background_child_process = function(argv) \
             log('background ' .. table.concat(argv, ' ')) end\n",
        ),
        Background::Throws => lua.push_str(
            "wezterm.background_child_process = function(argv) \
             log('background ' .. table.concat(argv, ' ')) error('spawn refused') end\n",
        ),
        Background::Real | Background::RealFailing => {}
    }
    let refused = |call: Call, what: &str| {
        if call == Call::Refused {
            format!("error('{what} refused')")
        } else {
            String::new()
        }
    };
    let refuse = refused(case.activation, "activate");
    let refuse_focus = refused(case.focus, "focus");
    let domain_literal = |domain: Domain| match domain {
        Domain::Local => "'local'",
        Domain::Client => "'client'",
        Domain::Throws => "'throws'",
        Domain::Missing => "'missing'",
    };
    let target_domain = domain_literal(case.domain);
    let source_domain = domain_literal(case.source);
    write!(
        lua,
        "local function fake_pane(id, win, domain)\n\
           local p = {{}}\n\
           function p:activate() log('activate ' .. id) {refuse} end\n\
           function p:window()\n\
             local w = {{}}\n\
             function w:window_id() return win end\n\
             function w:gui_window()\n\
               local g = {{}}\n\
               function g:focus() log('focus ' .. win) {refuse_focus} end\n\
               return g\n\
             end\n\
             return w\n\
           end\n\
           function p:send_text() log('WRITE send_text') end\n\
           function p:inject_output() log('WRITE inject_output') end\n\
           if domain == 'local' then function p:get_domain_name() return 'local' end\n\
           elseif domain == 'client' then function p:get_domain_name() return 'unix' end\n\
           elseif domain == 'throws' then function p:get_domain_name() error('no domain') end end\n\
           return p\n\
         end\n\
         wezterm.mux = {{ get_pane = function(id) if id == {TARGET_PANE} then return fake_pane({TARGET_PANE}, {TARGET_WINDOW}, {target_domain}) end return nil end }}\n\
         local bridge = dofile({module_literal})\n"
    )?;
    if case.niri_titles {
        lua.push_str("bridge.apply_to_config({}, { niri_titles = true })\n");
    } else {
        lua.push_str("bridge.apply_to_config({})\n");
    }
    if case.marked {
        writeln!(
            lua,
            "log('title ' .. tostring(bridge.window_title({{ window_id = {TARGET_WINDOW}, tab_index = 0, active_pane = {{ title = 'zsh', is_zoomed = false }} }}, nil, {{ {{}} }}, {{}}, {{}})))"
        )?;
    }
    lua.push_str(
        "local title = handlers['format-window-title']\n\
         if title then\n\
           log('handler ' .. tostring(title({ window_id = 7, tab_index = 1, active_pane = { title = 'vim', is_zoomed = true } }, nil, { {}, {} }, {}, {})))\n\
         end\n",
    );
    let name = lua_string(case.name)?;
    let value = lua_string(&match case.token {
        Token::Installed => format!("{INSTALLED_TOKEN}:{}", case.value),
        Token::Wrong => format!("{WRONG_TOKEN}:{}", case.value),
        Token::Missing => case.value.to_owned(),
        Token::Uppercase => format!("{}:{}", INSTALLED_TOKEN.to_ascii_uppercase(), case.value),
        Token::NoSeparator => format!("{INSTALLED_TOKEN}{}", case.value),
        Token::Longer => format!("{INSTALLED_TOKEN}0:{}", case.value),
        Token::Unrendered => format!("{PLACEHOLDER_TOKEN}:{}", case.value),
    })?;
    writeln!(
        lua,
        "log('emit')\n\
         wezterm.emit('user-var-changed', {{}}, fake_pane(100, 1, {source_domain}), {name}, {value})\n\
         log('emitted')"
    )?;
    if case.status != Status::None {
        let overlapping = !matches!(case.status, Status::None | Status::Tiled);
        let zoomed = case.status == Status::OverlappingZoomed;
        let panes = if overlapping {
            format!(
                "{{ {{ left = 0, top = 0, width = 10, height = 10, is_zoomed = false }}, {{ left = 5, top = 5, width = 10, height = 10, is_zoomed = {zoomed} }} }}"
            )
        } else {
            "{ { left = 0, top = 0, width = 10, height = 10, is_zoomed = false }, { left = 10, top = 0, width = 10, height = 10, is_zoomed = false } }".to_owned()
        };
        let focused = case.status != Status::OverlappingUnfocused;
        let fullscreen = case.status == Status::OverlappingFullscreen;
        let emits = if case.status == Status::OverlappingTwice {
            2
        } else {
            1
        };
        writeln!(
            lua,
            "wezterm.time.call_after = function(seconds, f) log(string.format('call_after %.1f', seconds)) end\n\
             local tab = {{}}\n\
             function tab:tab_id() return 3 end\n\
             function tab:panes_with_info() return {panes} end\n\
             local window = {{}}\n\
             function window:is_focused() return {focused} end\n\
             function window:active_pane() local p = {{}} function p:pane_id() return 42 end return p end\n\
             function window:active_tab() return tab end\n\
             function window:window_id() return 1 end\n\
             function window:get_dimensions() return {{ is_full_screen = {fullscreen}, pixel_width = 800, pixel_height = 600 }} end\n\
             function window:set_inner_size(w, h) log(string.format('resize %d %d', w, h)) end\n\
             for _ = 1, {emits} do wezterm.emit('update-status', window, fake_pane(100, 1, 'local')) end\n\
             log('status emitted')"
        )?;
    }
    writeln!(
        lua,
        "out:close()\n\
         return {{}}"
    )?;
    Ok(lua)
}

/// Runs one case; `Ok(None)` when no `wezterm` is reachable (skipped loudly).
fn run(case: Case) -> Result<Option<Ran>> {
    let Some(wezterm) = wezterm_binary()? else {
        return Ok(None);
    };
    let dir = TempDir::new().context("a temp dir for the case")?;
    let root = dir.path();
    for sub in ["bin", "home", "runtime", "cwd"] {
        std::fs::create_dir(root.join(sub)).with_context(|| format!("creating {sub}"))?;
    }
    for tool in TOOLS {
        std::os::unix::fs::symlink(which(tool)?, root.join("bin").join(tool))
            .with_context(|| format!("linking {tool}"))?;
    }
    if case.niri != Niri::Absent {
        let stand_in = root.join("bin").join("niri");
        agentlemancer_testkit::write_executable(&stand_in, STAND_IN)
            .context("writing the stand-in niri")?;
    }
    let (mode, windows) = match case.niri {
        Niri::Absent | Niri::Fails => ("fails", ""),
        Niri::Answers(windows) => ("answers", windows),
        Niri::Garbage => ("garbage", ""),
        Niri::Stalls => ("stalls", ""),
    };
    std::fs::write(root.join("niri.mode"), mode).context("writing the stand-in's mode")?;
    std::fs::write(root.join("niri.windows"), windows).context("writing the window list")?;
    if case.background == Background::RealFailing {
        std::fs::write(root.join("action.fails"), "").context("failing the stand-in's action")?;
    }
    // Bridge v4 rendered its focus-feed path into the module (a placeholder); v6 has none, so this is a no-op there.
    // Rendering it here is what makes "no feed is written" a claim the module could fail.
    let feed_literal = lua_string(&root.join("feed.jsonl").to_string_lossy())?;
    let template = if case.token == Token::Unrendered {
        MODULE_TEMPLATE.to_owned()
    } else {
        let token = FocusToken::from_bytes(INSTALLED_BYTES);
        ensure!(
            token.as_str() == INSTALLED_TOKEN,
            "the installed token is spelled as the cases expect"
        );
        render_module(&token)
    };
    let module = template.replace("__AGENTLEMANCER_FEED__", &feed_literal);
    std::fs::write(root.join("module.lua"), module).context("writing the module")?;
    let config_path = root.join("case.lua");
    std::fs::write(&config_path, config(&case, root)?).context("writing the case config")?;

    let mut command = Command::new(&wezterm);
    command
        .env_clear()
        .current_dir(root.join("cwd"))
        .env("HOME", root.join("home"))
        .env("XDG_CONFIG_HOME", root.join("home"))
        .env("XDG_DATA_HOME", root.join("home"))
        .env("XDG_RUNTIME_DIR", root.join("runtime"))
        .env("PATH", root.join("bin"))
        .args(["--config-file"])
        .arg(&config_path)
        .args(["ls-fonts", "--text", "a"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if case.socket {
        command.env("NIRI_SOCKET", root.join("runtime").join("niri.sock"));
    }
    let started = Instant::now();
    let mut child = command.spawn().context("starting wezterm")?;
    let status = loop {
        if let Some(status) = child.try_wait().context("polling wezterm")? {
            break status;
        }
        if started.elapsed() > GUARD {
            let _ = child.kill();
            let _ = child.wait();
            kill_stall(root);
            bail!("wezterm ran past the {GUARD:?} guard: the lookup was not bounded");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let elapsed = started.elapsed();
    kill_stall(root);
    ensure!(status.success(), "wezterm ls-fonts exited {status}");
    let read_lines = |name: &str| -> Vec<String> {
        std::fs::read_to_string(root.join(name))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    };
    let events = read_lines("events.log");
    let niri = read_lines("niri.log");
    Ok(Some(Ran {
        events,
        niri,
        elapsed,
        dir,
    }))
}

/// Kills and reaps the stalled stand-in if it is still alive — on every path, pass or fail. The
/// `kill` child runs by absolute path in an empty environment: nothing of the caller's reaches it.
fn kill_stall(root: &Path) {
    let Ok(pid) = std::fs::read_to_string(root.join("stall.pid")) else {
        return;
    };
    let pid = pid.trim().to_owned();
    if let Ok(kill) = which("kill") {
        let _ = Command::new(kill)
            .env_clear()
            .args(["-9", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    // Wait on the state, not a sleep: the stand-in is gone once /proc no longer lists it.
    let deadline = Instant::now() + Duration::from_secs(2);
    while Path::new("/proc").join(&pid).exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn lookup() -> String {
    "msg --json windows".to_owned()
}

/// Waits, up to [`GUARD`], until the stand-in's log holds `line`: a real background child runs
/// after the handler returned, and its exit is never observed by `WezTerm`.
fn await_niri_line(ran: &Ran, line: &str) -> Result<()> {
    let deadline = Instant::now() + GUARD;
    loop {
        let logged = std::fs::read_to_string(ran.dir.path().join("niri.log")).unwrap_or_default();
        if logged.lines().any(|logged| logged == line) {
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "the stand-in never logged {line:?}: {logged:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// What doctor's parser counts for one `WezTerm` window titled `title`, as niri would list it.
fn doctor_counts(title: &str) -> Result<WindowMarks> {
    let answer = serde_json::json!([{
        "id": 1,
        "title": title,
        "app_id": "org.wezfurlong.wezterm",
    }]);
    parse_window_marks(&serde_json::to_vec(&answer)?)
        .map_err(|error| anyhow::anyhow!("doctor's parser refused {title:?}: {error}"))
}

/// One `WezTerm` window, marked or not.
const fn one_window(marked: usize) -> WindowMarks {
    WindowMarks {
        wezterm_windows: 1,
        marked,
    }
}

fn assert_activated_then_focused(ran: &Ran) -> Result<()> {
    let activated = ran
        .position(&format!("activate {TARGET_PANE}"))
        .context(format!("the target pane was activated: {:?}", ran.events))?;
    let focused = ran
        .position(&format!("focus {TARGET_WINDOW}"))
        .context(format!("v2's focus() was still called: {:?}", ran.events))?;
    ensure!(
        activated < focused,
        "activate precedes focus: {:?}",
        ran.events
    );
    ensure!(
        !ran.events.iter().any(|event| event.starts_with("WRITE")),
        "nothing writes into a pane: {:?}",
        ran.events
    );
    ensure!(
        !ran.feed_written(),
        "the request handler writes no feed record"
    );
    ensure!(
        ran.cwd_entries()? == 0,
        "the handler writes nothing into the working directory"
    );
    Ok(())
}

fn assert_no_action(ran: &Ran) -> Result<()> {
    ensure!(
        !ran.events
            .iter()
            .any(|event| event.starts_with("background")),
        "no niri action was started: {:?}",
        ran.events
    );
    Ok(())
}

#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn one_marked_window_of_this_gui_is_raised_through_niri_and_focus_still_runs() -> Result<()> {
    let Some(ran) = run(BASE)? else {
        return Ok(());
    };
    ensure!(
        ran.niri == [lookup()],
        "one lookup, nothing else: {:?}",
        ran.niri
    );
    let activated = ran
        .position(&format!("activate {TARGET_PANE}"))
        .context(format!("the target pane was activated: {:?}", ran.events))?;
    let action = ran
        .position("background niri msg action focus-window --id 7")
        .context(format!("the action names window 7: {:?}", ran.events))?;
    let focused = ran
        .position(&format!("focus {TARGET_WINDOW}"))
        .context("focus() after the action")?;
    ensure!(
        activated < action && action < focused,
        "activate, then the niri action, then focus(): {:?}",
        ran.events
    );
    assert_activated_then_focused(&ran)
}

#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn the_real_background_spawn_reaches_niri_with_the_matched_id() -> Result<()> {
    let Some(ran) = run(Case {
        background: Background::Real,
        ..BASE
    })?
    else {
        return Ok(());
    };
    await_niri_line(&ran, "msg action focus-window --id 7")?;
    assert_activated_then_focused(&ran)
}

/// `ADR-0038`: a failing action never costs the raise `focus()` gives — neither a
/// `background_child_process` that raises nor a real action child that exits nonzero, whose exit
/// the handler never waits for.
#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn a_throwing_spawn_still_focuses_and_the_emit_returns() -> Result<()> {
    let Some(ran) = run(Case {
        background: Background::Throws,
        ..BASE
    })?
    else {
        return Ok(());
    };
    let action = ran
        .position("background niri msg action focus-window --id 7")
        .context(format!("the spawn was attempted: {:?}", ran.events))?;
    let focused = ran
        .position(&format!("focus {TARGET_WINDOW}"))
        .context(format!("focus() after the failed spawn: {:?}", ran.events))?;
    ensure!(
        action < focused,
        "the failed spawn, then focus(): {:?}",
        ran.events
    );
    ensure!(ran.has("emitted"), "the emit returned: {:?}", ran.events);
    assert_activated_then_focused(&ran)
}

#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn a_real_action_exiting_nonzero_still_focuses() -> Result<()> {
    let Some(ran) = run(Case {
        background: Background::RealFailing,
        ..BASE
    })?
    else {
        return Ok(());
    };
    await_niri_line(&ran, "msg action focus-window --id 7")?;
    await_niri_line(&ran, "action exits 1")?;
    ensure!(ran.has("emitted"), "the emit returned: {:?}", ran.events);
    assert_activated_then_focused(&ran)
}

/// `ADR-0038`: a `focus()` that raises stays inside the handler — the emit returns.
#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn a_throwing_focus_is_contained_and_the_emit_returns() -> Result<()> {
    let Some(ran) = run(Case {
        focus: Call::Refused,
        ..BASE
    })?
    else {
        return Ok(());
    };
    ensure!(
        ran.has("background niri msg action focus-window --id 7"),
        "the raise ran before the failing focus(): {:?}",
        ran.events
    );
    ensure!(ran.has("emitted"), "the emit returned: {:?}", ran.events);
    assert_activated_then_focused(&ran)
}

#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn without_niri_socket_nothing_runs_and_focus_is_v2s() -> Result<()> {
    let Some(ran) = run(Case {
        socket: false,
        ..BASE
    })?
    else {
        return Ok(());
    };
    ensure!(
        ran.niri.is_empty(),
        "no niri without NIRI_SOCKET: {:?}",
        ran.niri
    );
    assert_no_action(&ran)?;
    assert_activated_then_focused(&ran)
}

#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn without_a_marked_title_nothing_runs() -> Result<()> {
    let Some(ran) = run(Case {
        marked: false,
        ..BASE
    })?
    else {
        return Ok(());
    };
    ensure!(
        ran.niri.is_empty(),
        "no niri without a marked title: {:?}",
        ran.niri
    );
    assert_no_action(&ran)?;
    assert_activated_then_focused(&ran)
}

#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn a_missing_failing_or_garbled_niri_starts_no_action_and_focus_still_runs() -> Result<()> {
    for niri in [Niri::Absent, Niri::Fails, Niri::Garbage] {
        let Some(ran) = run(Case { niri, ..BASE })? else {
            return Ok(());
        };
        assert_no_action(&ran)?;
        assert_activated_then_focused(&ran)?;
    }
    Ok(())
}

#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn a_stalled_lookup_is_bounded_starts_no_action_and_focus_still_runs() -> Result<()> {
    let Some(ran) = run(Case {
        niri: Niri::Stalls,
        ..BASE
    })?
    else {
        return Ok(());
    };
    ensure!(
        ran.dir.path().join("stall.pid").exists(),
        "the stand-in ignored TERM and said so before sleeping"
    );
    ensure!(
        ran.elapsed < STALL_BOUND,
        "a TERM-ignoring lookup held WezTerm for {:?}",
        ran.elapsed
    );
    assert_no_action(&ran)?;
    assert_activated_then_focused(&ran)
}

#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn zero_or_two_matches_start_no_action() -> Result<()> {
    for windows in [NO_MATCH, TWO_MATCHES] {
        let Some(ran) = run(Case {
            niri: Niri::Answers(windows),
            ..BASE
        })?
        else {
            return Ok(());
        };
        ensure!(ran.niri == [lookup()], "the lookup ran: {:?}", ran.niri);
        assert_no_action(&ran)?;
        assert_activated_then_focused(&ran)?;
    }
    Ok(())
}

#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn a_refused_activation_still_raises() -> Result<()> {
    let Some(ran) = run(Case {
        activation: Call::Refused,
        ..BASE
    })?
    else {
        return Ok(());
    };
    ensure!(
        ran.has("background niri msg action focus-window --id 7"),
        "the raise does not depend on activate(): {:?}",
        ran.events
    );
    assert_activated_then_focused(&ran)
}

#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn a_foreign_variable_or_a_malformed_value_does_nothing() -> Result<()> {
    for (name, value) in [
        ("someone_else", "42"),
        (FOCUS_USER_VAR, "4 2"),
        (FOCUS_USER_VAR, "1234567890123456"),
        (FOCUS_USER_VAR, "99"),
        // Each of these is a number `tonumber` reads as the target pane, 42; only the decimal-digits
        // gate and the length bound keep them from reaching it (s0-niri-r2 F-1).
        (FOCUS_USER_VAR, "+42"),
        (FOCUS_USER_VAR, " 42"),
        (FOCUS_USER_VAR, "42 "),
        (FOCUS_USER_VAR, "42.0"),
        (FOCUS_USER_VAR, "4.2e1"),
        (FOCUS_USER_VAR, "0x2a"),
        (FOCUS_USER_VAR, "0000000000000042"),
    ] {
        let Some(ran) = run(Case {
            name,
            value,
            ..BASE
        })?
        else {
            return Ok(());
        };
        ensure!(ran.has("emitted"), "the emit returned: {:?}", ran.events);
        ensure!(
            !ran.events.iter().any(|event| {
                event.starts_with("activate")
                    || event.starts_with("focus")
                    || event.starts_with("WRITE")
            }),
            "{name}={value} reached or wrote a pane: {:?}",
            ran.events
        );
        ensure!(
            ran.niri.is_empty(),
            "{name}={value} ran niri: {:?}",
            ran.niri
        );
        assert_no_action(&ran)?;
    }
    Ok(())
}

/// `ADR-0025`'s 2026-12-03 amendment: a request without this install's token does **nothing at all** — no activation,
/// no niri lookup or action, no window focus, no write — even when everything else about it would raise the window:
/// both panes local, the target known, niri answering. A wrong token, none (the bare pane id any printed bytes could
/// carry, all bridge v2–v5 asked for), the token in upper case, without its `:`, one digit longer, and a module whose
/// own token was never rendered. Red against bridge v5, which acts on the bare id.
#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn a_request_without_this_install_s_token_does_nothing() -> Result<()> {
    for token in [
        Token::Wrong,
        Token::Missing,
        Token::Uppercase,
        Token::NoSeparator,
        Token::Longer,
        Token::Unrendered,
    ] {
        let Some(ran) = run(Case { token, ..BASE })? else {
            return Ok(());
        };
        ensure!(
            ran.has("emitted"),
            "the emit returned ({token:?}): {:?}",
            ran.events
        );
        ensure!(
            !ran.events.iter().any(|event| event.starts_with("activate")
                || event.starts_with("focus")
                || event.starts_with("background")
                || event.starts_with("WRITE")),
            "a request without this install's token is left alone ({token:?}): {:?}",
            ran.events
        );
        ensure!(
            ran.niri.is_empty(),
            "no niri lookup is made ({token:?}): {:?}",
            ran.niri
        );
    }
    // The control: the same case with the installed token raises the window.
    let Some(ran) = run(BASE)? else {
        return Ok(());
    };
    assert_activated_then_focused(&ran)
}

/// The emitted titles feed doctor's parser (`ADR-0038` C1, C4): the marker the module appends is
/// the one `parse_window_marks` counts, checked on the module's actual output rather than its
/// source.
#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn window_title_marks_the_default_or_the_given_title() -> Result<()> {
    let Some(ran) = run(BASE)? else {
        return Ok(());
    };
    ensure!(
        ran.has(&format!("title zsh ·w{TARGET_WINDOW}")),
        "one tab, not zoomed: the active pane's title and the marker: {:?}",
        ran.events
    );
    ensure!(
        !ran.has("on format-window-title"),
        "without niri_titles no title handler is registered: {:?}",
        ran.events
    );
    let title = ran
        .events
        .iter()
        .find_map(|event| event.strip_prefix("title "))
        .context(format!("the emitted title: {:?}", ran.events))?;
    ensure!(
        doctor_counts(title)? == one_window(1),
        "doctor counts the emitted {title:?} as marked"
    );
    Ok(())
}

#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn niri_titles_registers_exactly_one_title_handler_marking_wezterms_default() -> Result<()> {
    let Some(ran) = run(Case {
        niri_titles: true,
        marked: false,
        ..BASE
    })?
    else {
        return Ok(());
    };
    let registrations = ran
        .events
        .iter()
        .filter(|event| *event == "on format-window-title")
        .count();
    ensure!(registrations == 1, "one title handler: {:?}", ran.events);
    ensure!(
        ran.has("handler [Z] [2/2] vim ·w7"),
        "zoomed, second of two tabs: WezTerm's default title and the marker: {:?}",
        ran.events
    );
    let title = ran
        .events
        .iter()
        .find_map(|event| event.strip_prefix("handler "))
        .context(format!("the handler's title: {:?}", ran.events))?;
    ensure!(
        doctor_counts(title)? == one_window(1),
        "doctor counts the handler's {title:?} as marked"
    );
    ensure!(
        ran.has("background niri msg action focus-window --id 7"),
        "a title the handler marked enables the raise: {:?}",
        ran.events
    );
    Ok(())
}

#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn an_explicit_title_is_kept_and_marked() -> Result<()> {
    let Some(wezterm) = wezterm_binary()? else {
        return Ok(());
    };
    let dir = TempDir::new()?;
    let module = MODULE_TEMPLATE;
    std::fs::write(dir.path().join("module.lua"), module)?;
    let out = dir.path().join("out.log");
    let lua = format!(
        "local bridge = dofile({})\n\
         local out = io.open({}, 'w')\n\
         out:write(tostring(bridge.window_title({{ window_id = 4, tab_index = 0, active_pane = {{ title = 'x' }} }}, nil, {{ {{}} }}, {{}}, {{}}, 'host — WezTerm [2]')), '\\n')\n\
         out:write(tostring(bridge.window_title({{}}, nil, {{}}, {{}}, {{}}, 'kept')), '\\n')\n\
         out:close()\n\
         return {{}}",
        lua_string(&dir.path().join("module.lua").to_string_lossy())?,
        lua_string(&out.to_string_lossy())?,
    );
    std::fs::write(dir.path().join("case.lua"), lua)?;
    let status = Command::new(wezterm)
        .env_clear()
        .env("HOME", dir.path())
        .env("XDG_RUNTIME_DIR", dir.path())
        .arg("--config-file")
        .arg(dir.path().join("case.lua"))
        .args(["ls-fonts", "--text", "a"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    ensure!(status.success(), "wezterm exited {status}");
    let lines: Vec<String> = std::fs::read_to_string(out)?
        .lines()
        .map(str::to_owned)
        .collect();
    ensure!(
        lines == ["host — WezTerm [2] ·w4", "kept"],
        "the given title is kept and marked; a tab with no window id leaves it unmarked: {lines:?}"
    );
    ensure!(
        doctor_counts(&lines[0])? == one_window(1),
        "doctor counts the kept-and-marked {:?} as marked",
        lines[0]
    );
    ensure!(
        doctor_counts(&lines[1])? == one_window(0),
        "doctor counts the unmarked {:?} as unmarked",
        lines[1]
    );
    Ok(())
}

/// The domain gate: the request is acted on **only** when the pane that made it and
/// the pane it names are both hosted by the GUI itself (`local`). A client-domain source's numeric id is the mux
/// *server's*, which may collide with an unrelated local pane's id; a client-domain, erroring or method-less pane
/// on either side does **nothing at all** — no activation, no niri lookup or action, no window focus, no write. Every
/// pairing of the four domain behaviours is run; only (local, local) acts. Red against bridge v4, which acts by pane
/// id alone, and against any gate that judges the target alone: the mixed (client source, local target) pairing is the
/// measured collision.
#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn a_request_is_acted_on_only_when_its_source_and_its_target_are_both_hosted_by_the_gui()
-> Result<()> {
    const ALL: [(Domain, &str); 4] = [
        (Domain::Local, "local"),
        (Domain::Client, "client"),
        (Domain::Throws, "erroring"),
        (Domain::Missing, "method-less"),
    ];
    for (source, source_name) in ALL {
        for (domain, target_name) in ALL {
            if source == Domain::Local && domain == Domain::Local {
                continue;
            }
            let Some(ran) = run(Case {
                domain,
                source,
                ..BASE
            })?
            else {
                return Ok(());
            };
            ensure!(
                ran.has("emitted"),
                "the emit itself returned ({source_name} source, {target_name} target): {:?}",
                ran.events
            );
            ensure!(
                !ran.events.iter().any(|event| event.starts_with("activate")
                    || event.starts_with("focus")
                    || event.starts_with("background")
                    || event.starts_with("WRITE")),
                "a request whose source or target the GUI does not host is left alone ({source_name} source, {target_name} target): {:?}",
                ran.events
            );
            ensure!(
                ran.niri.is_empty(),
                "no niri lookup is made ({source_name} source, {target_name} target): {:?}",
                ran.niri
            );
            ensure!(!ran.feed_written(), "and no feed is written either");
        }
    }
    Ok(())
}

/// The control of the above: a pane of the `local` domain is activated, raised through niri and focused, in that
/// order, exactly as before.
#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn a_pane_of_the_local_domain_is_raised_as_before() -> Result<()> {
    let Some(ran) = run(Case {
        domain: Domain::Local,
        ..BASE
    })?
    else {
        return Ok(());
    };
    assert_activated_then_focused(&ran)?;
    ensure!(
        ran.niri == [lookup()],
        "the one niri lookup of a hosted pane: {:?}",
        ran.niri
    );
    Ok(())
}

/// The module keeps **no focus feed** (since v5) — a focused window's status update, with the module's
/// feed path rendered where bridge v4 had one, creates no file and writes no pane text; with tiled panes it does
/// nothing else at all. Red against bridge v4, which appends a record for the window's active pane.
#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn a_focused_window_s_status_update_writes_no_feed_and_only_heals() -> Result<()> {
    let Some(ran) = run(Case {
        name: "something_else",
        status: Status::Tiled,
        ..BASE
    })?
    else {
        return Ok(());
    };
    ensure!(
        ran.has("status emitted"),
        "the status update itself returned: {:?}",
        ran.events
    );
    ensure!(
        !ran.feed_written(),
        "no focus feed is written for a focused window's active pane"
    );
    ensure!(
        !ran.events
            .iter()
            .any(|event| event.starts_with("WRITE") || event.starts_with("resize")),
        "tiled panes are left alone and no pane text is written: {:?}",
        ran.events
    );
    ensure!(
        ran.cwd_entries()? == 0,
        "the module creates nothing in its working directory"
    );
    Ok(())
}

/// The geometry heal is the module's one remaining reach into the window (ADR-0025's D16), unchanged by bridge v5: two
/// overlapping panes of the focused, non-fullscreen window nudge it one step wider (the restore is a 0.1 s timer, recorded and not run). Passes today and after: the control of the test above.
#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn a_focused_window_with_overlapping_panes_is_nudged_wider_once() -> Result<()> {
    let Some(ran) = run(Case {
        name: "something_else",
        status: Status::Overlapping,
        ..BASE
    })?
    else {
        return Ok(());
    };
    ensure!(
        ran.events
            .iter()
            .filter(|event| event.starts_with("resize"))
            .count()
            == 1
            && ran.has("resize 820 600")
            && ran.has("call_after 0.1"),
        "one nudge to 20 pixels wider and the restore scheduled 0.1 s later: {:?}",
        ran.events
    );
    Ok(())
}

/// The heal's gates, executed (they were once read off the template's text): a fullscreen window, an unfocused one and
/// a zoomed pane's rectangle never resize anything, and a second status update inside the five-second gate nudges
/// nothing more.
#[test]
#[ignore = "needs wezterm; run with --ignored"]
fn the_heal_never_resizes_a_fullscreen_unfocused_or_zoomed_window_and_only_once_per_gate()
-> Result<()> {
    for (status, expected) in [
        (Status::OverlappingFullscreen, 0),
        (Status::OverlappingUnfocused, 0),
        (Status::OverlappingZoomed, 0),
        (Status::OverlappingTwice, 1),
    ] {
        let Some(ran) = run(Case {
            name: "something_else",
            status,
            ..BASE
        })?
        else {
            return Ok(());
        };
        ensure!(
            ran.has("status emitted"),
            "the status update itself returned: {:?}",
            ran.events
        );
        let resizes = ran
            .events
            .iter()
            .filter(|event| event.starts_with("resize"))
            .count();
        ensure!(
            resizes == expected,
            "expected {expected} resize(s), saw {resizes}: {:?}",
            ran.events
        );
    }
    Ok(())
}

//! A recording, optionally scripted `wezterm` for the focus journeys (Arc 22 slice 4's desk, findings D-2 and D-3; J77, J78).
//!
//! The shim sits first on the cockpit's `PATH`. Every `wezterm` call it receives is appended to a log as
//! `<nanoseconds since the epoch>` TAB the argv's words joined by TABs; a `list-clients` call is answered from the
//! `clients` file when that file exists (so a journey scripts what the cockpit reads as the focused pane) and otherwise,
//! like every other call, by the real `wezterm`. Included with `#[path]`; not every journey uses every helper.

#![expect(
    dead_code,
    reason = "included with `#[path]` by several tests, and none of them uses every helper"
)]

use std::path::Path;

use agentlemancer_e2e::Harness;
use anyhow::{Context as _, Result};

/// One logged call: when, and its argv words (without the timestamp).
#[derive(Debug, Clone)]
pub struct Call {
    pub at_ns: u128,
    pub words: Vec<String>,
}

impl Call {
    /// Whether the call's subcommand is exactly `name` (`list`, never `list-clients`).
    #[must_use]
    pub fn is(&self, name: &str) -> bool {
        self.words.iter().any(|word| word == name)
    }

    /// The value after `--pane-id`, when the call has one.
    #[must_use]
    pub fn pane(&self) -> Option<u64> {
        let at = self.words.iter().position(|word| word == "--pane-id")?;
        self.words.get(at + 1)?.parse().ok()
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Writes the shim `wezterm` into `shims`: it logs to `log` and answers `list-clients` from `clients` while that
/// file exists — and, while `<clients>.other` also exists, alternately from `clients` (the odd calls) and
/// `<clients>.other` (the even ones, counted in `<clients>.count`), so no two consecutive readings agree.
///
/// A **held** reading emulates a slow GUI (a gather begun *before* the user's click and answered after it): while
/// `<clients>.hold` exists, the next `list-clients` call captures what `clients` holds *now*, removes `.hold`, creates
/// `<clients>.held` and answers only once `<clients>.release` exists (then removes both). The test waits on `.held`
/// and creates `.release` — state, never a sleep. While `<clients>.hold-list` exists every `wezterm cli list` call
/// blocks (a hung mux): the adapter's own 2 s deadline ends it, so a journey sees what the cockpit does about a read
/// that never answers.
///
/// # Errors
///
/// Any filesystem failure, or no known `WezTerm`.
pub fn timed_wezterm(shims: &Path, log: &Path, clients: &Path) -> Result<()> {
    let real = Harness::wezterm_dir()
        .context("the wezterm directory is known once a harness started")?
        .join("wezterm");
    std::fs::create_dir_all(shims).with_context(|| format!("creating {}", shims.display()))?;
    let path = shims.join("wezterm");
    agentlemancer_testkit::write_executable(
        &path,
        &format!(
            "#!/bin/sh\nns=$(date +%s%N)\n(IFS='\t'; printf '%s\\t%s\\n' \"$ns\" \"$*\") >> {log}\n\
             case \" $* \" in *' list '*) while [ -e {clients}.hold-list ]; do sleep 0.05; done;; esac\n\
             case \" $* \" in *' list-clients '*) if [ -e {clients}.hold ]; then\n\
               ans=$(cat {clients}); rm -f {clients}.hold; : > {clients}.held\n\
               while [ ! -e {clients}.release ]; do sleep 0.05; done\n\
               rm -f {clients}.release {clients}.held; printf '%s\\n' \"$ans\"; exit 0; fi\n\
             if [ -e {clients} ]; then\n\
               if [ -e {clients}.other ]; then n=$(cat {clients}.count 2>/dev/null || echo 0); n=$((n+1)); echo $n > {clients}.count; if [ $((n % 2)) -eq 0 ]; then cat {clients}.other; exit 0; fi; fi\n\
               cat {clients}; exit 0; fi;; esac\n\
             exec {real} \"$@\"\n",
            log = quoted(&log.to_string_lossy()),
            clients = quoted(&clients.to_string_lossy()),
            real = quoted(&real.to_string_lossy()),
        ),
    )
    .with_context(|| format!("writing {}", path.display()))
}

/// The calls `log` holds, in order; none when it does not exist yet.
///
/// # Errors
///
/// An unreadable log or a line that is not `<ns>` TAB words.
pub fn calls(log: &Path) -> Result<Vec<Call>> {
    let text = match std::fs::read_to_string(log) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).with_context(|| format!("reading {}", log.display())),
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut words = line.split('\t');
            let at_ns = words
                .next()
                .and_then(|stamp| stamp.parse().ok())
                .with_context(|| format!("a timestamp opens every logged call: {line:?}"))?;
            Ok(Call {
                at_ns,
                words: words.map(str::to_owned).collect(),
            })
        })
        .collect()
}

/// What `list-clients` answers while `clients` holds it: one GUI client looking at `pane`.
#[must_use]
pub fn client_on(pane: u64) -> String {
    format!(
        "[{{\"username\":\"u\",\"hostname\":\"h\",\"pid\":1,\"id\":1,\"workspace\":\"default\",\"focused_pane_id\":{pane}}}]\n"
    )
}

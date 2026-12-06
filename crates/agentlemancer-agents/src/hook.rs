//! The hook contract: the exact command line an installed Integration invokes.
//!
//! **ONE-WAY DOOR** (PRINCIPLES.md "Reversibility", ADR-0002). What this module produces is
//! written into *users' own config* — `~/.claude/settings.json`, an opencode plugin file —
//! and keeps firing across every future agentlemancer upgrade, including upgrades that no longer
//! know this version existed. It is therefore add-only and reviewed like a public trait:
//!
//! - The subcommand word (`hook`) and the harness tokens (`claude`, `opencode`) are frozen.
//!   A new Harness adds a token; an existing one is never renamed, recased, or reused.
//! - Flags are add-only. `--events-root` may be joined by others; it may never change
//!   meaning, and the binary's `hook` subcommand must keep accepting a command line that
//!   carries *fewer* flags than it currently writes, because that is what an older
//!   installation looks like.
//! - Recognition (`is_agentlemancer_command`) keys on the token pair plus one proof the line is
//!   ours — the `--events-root` flag every written line carries, or a binary named like one of
//!   ours — deliberately independent of the binary's directory
//!   and of any flag's value, so an Integration installed by an older, differently-located
//!   agentlemancer is *recognized and replaced* rather than duplicated, and another tool's
//!   `<tool> hook claude` is never claimed (2026-10-25).
//!
//! # Why the events root travels in the command line
//!
//! The reporter must not have to re-derive agentlemancer's data dir from the environment of a
//! process agentlemancer does not control: an agent session may run with a different `$HOME` or
//! different `XDG_*` variables than the agentlemancer that installed the hook, and writing events
//! into the wrong directory is a silent, plausible, undetectable failure. The root that the
//! installing agentlemancer was configured with is therefore pinned into the command line, where
//! the user can see it in the install plan. The trade-off, named: a user who later moves
//! their data dir must re-run `agentlemancer integration install` — the old command line keeps
//! writing to the old place until they do. A hook that carries no `--events-root` (a future
//! shape, or a hand-edited one) is the binary's problem, and its documented answer is its own
//! default data dir, never a guess at this one.
//!
//! # What the reporter is handed
//!
//! *Documented assumption, researched 2026-08.* Claude Code invokes a hook command through
//! the user's shell and writes a JSON payload — session id, cwd, and the event name — to the
//! command's stdin, so one command line serves all five hook events and the reporter never
//! needs the event name as an argument. `WEZTERM_PANE` reaches the reporter through the
//! inherited environment. opencode's plugin runs inside opencode's own JavaScript runtime and
//! spawns the reporter directly (no shell), passing an equivalent payload on stdin. Both
//! payload shapes are the binary's to parse (wave 6); this module only fixes the command
//! line.
//!
//! opencode's payload is agentlemancer's own to define, since agentlemancer generates the plugin that
//! sends it, and it is deliberately narrow: `{ type, session, directory, pane }` and nothing
//! else. In particular the event's `properties` object never travels, because it can carry
//! conversation text and the reporter appends to files that are append-only and long-lived
//! (`crate::opencode`, "What the plugin reports, and what it deliberately never sees").

use std::path::Path;

use agentlemancer_core::domain::HarnessKind;
use agentlemancer_core::text::shell_single_quote;

/// The agentlemancer subcommand every installed Integration invokes. ONE-WAY DOOR — frozen.
pub const SUBCOMMAND: &str = "hook";

/// The flag naming the event-log root the reporter appends to. ONE-WAY DOOR — add-only:
/// its meaning is frozen, and the binary must keep tolerating a command line that omits it.
pub const EVENTS_ROOT_FLAG: &str = "--events-root";

/// The CLI word for one Harness, as it appears in `agentlemancer hook <token>` and in
/// `agentlemancer integration install <token>` (`docs/acceptance/integration.feature`).
///
/// ONE-WAY DOOR — frozen and add-only. Deliberately *not*
/// `HarnessKind::wire_name`: the wire name (`claude-code`) is the spelling that goes
/// *inside* an event file, while this is the word a user types and a hook command line
/// carries. They are owned in exactly one place each, and the binary's `hook` subcommand
/// maps one to the other through `harness_from_token` below, so the two cannot drift into
/// three spellings.
#[must_use]
pub const fn harness_token(harness: HarnessKind) -> &'static str {
    match harness {
        HarnessKind::ClaudeCode => "claude",
        HarnessKind::Opencode => "opencode",
        HarnessKind::Omp => "omp",
    }
}

/// The Harness a hook command line's token names, or `None` for anything else.
///
/// Exact match only — no trimming, no case folding — so a drifted or hand-edited token is a
/// visible `None` the caller reports, never a coercion into the wrong harness (which would
/// file one harness's events under another's Sessions).
///
/// Derived from [`harness_token`] over [`HarnessKind::ALL`] — no independent `match` with its
/// own `_ => None` arm, so this cannot drift out of step with the forward direction.
#[must_use]
pub fn harness_from_token(token: &str) -> Option<HarnessKind> {
    HarnessKind::ALL
        .into_iter()
        .find(|harness| harness_token(*harness) == token)
}

/// The argv the reporter is invoked with, harness first — the no-shell form.
///
/// Used by the opencode plugin, which spawns the reporter directly, and by
/// `command_line` for the shell form. `None` when a path is not valid UTF-8: such a path
/// cannot be written into a JSON string at all, and the caller must refuse the install
/// naming that path rather than write a lossy command line that would spawn *something else*
/// (prime directive).
#[must_use]
pub fn argv(
    agentlemancer_bin: &Path,
    harness: HarnessKind,
    events_root: &Path,
) -> Option<Vec<String>> {
    let bin = agentlemancer_bin.to_str()?;
    let root = events_root.to_str()?;
    Some(vec![
        bin.to_owned(),
        SUBCOMMAND.to_owned(),
        harness_token(harness).to_owned(),
        EVENTS_ROOT_FLAG.to_owned(),
        root.to_owned(),
    ])
}

/// The reporter invocation as a single shell command string — the form
/// `~/.claude/settings.json` holds.
///
/// Every argument is single-quoted (`agentlemancer_core::text::shell_single_quote`), always, so
/// a binary path or data dir containing spaces, quotes, `$`, or a newline is passed through
/// verbatim instead of being re-split or expanded by the shell Claude Code runs it in. `None`
/// for a non-UTF-8 path, for the reason given on `argv`, and for a path holding a NUL byte,
/// which the shell would cut short.
#[must_use]
pub fn command_line(
    agentlemancer_bin: &Path,
    harness: HarnessKind,
    events_root: &Path,
) -> Option<String> {
    let parts = argv(agentlemancer_bin, harness, events_root)?;
    let quoted = parts
        .iter()
        .map(|part| shell_single_quote(part).ok())
        .collect::<Option<Vec<String>>>()?;
    Some(quoted.join(" "))
}

/// The package's two binary names — `crates/agentlemancer/Cargo.toml`'s `[[bin]]` targets, one
/// CLI — and so the names a reporter command line may begin with: an installed hook names
/// whichever binary installed it. The one list of them; the binary's path helpers read it too.
pub const BIN_BASENAMES: [&str; 2] = ["agentlemancer", "gentle"];

/// Whether `command` is an agentlemancer reporter invocation for `harness`.
///
/// The recognition rule the merge depends on, in one place. It keys on the argv token pair
/// (`hook claude`) — not the binary's path, which moves when agentlemancer is reinstalled
/// elsewhere, and not the add-only flags' values — plus one proof the line is ours and not
/// another program's that happens to spell its hook `<tool> hook claude`: either the
/// `--events-root` flag, which every command line this module has ever written carries, or a
/// first word whose file name is one of this tool's binary names. An older
/// installation is thus recognized as agentlemancer's own and *replaced*, which is what makes
/// install idempotent across upgrades instead of appending a second hook every time.
///
/// It is also insensitive to *quoting*, because quoting style is a presentation choice that
/// may change between agentlemancer versions while the tokens do not: quote and backslash
/// characters are dropped before the match, so `'agentlemancer' 'hook' 'claude'`,
/// `"agentlemancer" hook claude`, and `agentlemancer hook claude` are all recognized as the same
/// installation. Dropping them cannot turn a foreign command into ours, because the tokens
/// still have to be there in order.
///
/// The proof was added 2026-10-25 after `rtk hook claude` — another tool's hook, installed
/// beside ours — was found to match the token pair alone (prime directive: an install would have
/// replaced it and an uninstall removed it). The alternative markers considered earlier were
/// worse: a trailing `# agentlemancer` comment assumes a shell interprets the command, and an
/// extra JSON field inside the hook entry means writing a key into a schema another harness
/// validates. What is still accepted, named: a user's own wrapper that passes `--events-root`
/// or is itself named like one of our binaries is treated as ours.
#[must_use]
pub fn is_agentlemancer_command(command: &str, harness: HarnessKind) -> bool {
    let unquoted: String = command
        .chars()
        .filter(|character| !matches!(character, '\'' | '"' | '\\'))
        .collect();
    let pair = format!(" {SUBCOMMAND} {}", harness_token(harness));
    let Some((binary, rest)) = unquoted.split_once(&pair) else {
        return false;
    };
    // The binary is everything before the pair — a path may hold spaces once its quotes are gone.
    let names_our_binary = Path::new(binary.trim())
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| BIN_BASENAMES.contains(&name));
    names_our_binary || rest.split_whitespace().any(|word| word == EVENTS_ROOT_FLAG)
}

#[cfg(test)]
mod tests {
    use super::{
        EVENTS_ROOT_FLAG, SUBCOMMAND, argv, command_line, harness_from_token, harness_token,
        is_agentlemancer_command,
    };
    use agentlemancer_core::domain::HarnessKind;
    use std::path::{Path, PathBuf};

    fn some<T>(value: Option<T>, what: &str) -> T {
        match value {
            Some(value) => value,
            None => panic!("{what} must be Some"),
        }
    }

    #[test]
    fn tokens_round_trip_and_are_frozen_strings() {
        for harness in HarnessKind::ALL {
            assert_eq!(harness_from_token(harness_token(harness)), Some(harness));
        }
        // ONE-WAY DOOR: these literals are in users' config files. Changing them here is a
        // breaking change to every installation in the field, and this test is where that
        // is noticed.
        assert_eq!(harness_token(HarnessKind::ClaudeCode), "claude");
        assert_eq!(harness_token(HarnessKind::Opencode), "opencode");
        assert_eq!(SUBCOMMAND, "hook");
        assert_eq!(EVENTS_ROOT_FLAG, "--events-root");
    }

    #[test]
    fn an_unrecognized_token_is_none_not_a_guess() {
        for token in ["", "claude-code", "Claude", " claude", "opencode ", "next"] {
            assert_eq!(
                harness_from_token(token),
                None,
                "{token:?} must not parse to a program"
            );
        }
    }

    #[test]
    fn the_argv_is_the_bin_then_the_subcommand_token_and_events_root() {
        let parts = some(
            argv(
                Path::new("/opt/agentlemancer"),
                HarnessKind::Opencode,
                Path::new("/home/u/.local/share/agentlemancer/events"),
            ),
            "argv of UTF-8 paths",
        );

        assert_eq!(
            parts,
            vec![
                "/opt/agentlemancer".to_owned(),
                "hook".to_owned(),
                "opencode".to_owned(),
                "--events-root".to_owned(),
                "/home/u/.local/share/agentlemancer/events".to_owned(),
            ]
        );
    }

    #[test]
    fn the_command_line_quotes_every_argument() {
        let line = some(
            command_line(
                Path::new("/Users/a b/bin/agentlemancer"),
                HarnessKind::ClaudeCode,
                Path::new("/Users/a b/data/events"),
            ),
            "command line of UTF-8 paths",
        );

        assert_eq!(
            line,
            "'/Users/a b/bin/agentlemancer' 'hook' 'claude' '--events-root' '/Users/a b/data/events'"
        );
    }

    #[test]
    fn a_path_holding_a_quote_cannot_break_out_of_its_quoting() {
        let line = some(
            command_line(
                Path::new("/tmp/it's here/agentlemancer"),
                HarnessKind::ClaudeCode,
                Path::new("/tmp/e"),
            ),
            "command line of a path containing a single quote",
        );

        assert_eq!(
            line,
            r"'/tmp/it'\''s here/agentlemancer' 'hook' 'claude' '--events-root' '/tmp/e'"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_path_yields_none_rather_than_a_lossy_command_line() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt as _;

        let hostile = PathBuf::from(OsString::from_vec(vec![b'/', 0xff, b'x']));

        assert_eq!(
            argv(&hostile, HarnessKind::ClaudeCode, Path::new("/e")),
            None
        );
        assert_eq!(
            command_line(
                Path::new("/bin/agentlemancer"),
                HarnessKind::ClaudeCode,
                &hostile
            ),
            None,
            "a lossy events root would silently send events somewhere else"
        );
    }

    #[test]
    fn recognition_ignores_the_binary_path_and_the_flags() {
        let ours = some(
            command_line(
                Path::new("/opt/agentlemancer"),
                HarnessKind::ClaudeCode,
                Path::new("/e"),
            ),
            "our own command line",
        );
        let older = "'/usr/local/bin/agentlemancer' 'hook' 'claude'";
        let unquoted = "/usr/bin/agentlemancer hook claude --events-root /e";
        let double_quoted = "\"/opt/a b/agentlemancer\" hook claude";
        let short_no_flag = "'/x/target/release/gentle' 'hook' 'claude'";
        let wrapper_with_flag = "/home/u/bin/mywrapper hook claude --events-root /e";

        assert!(is_agentlemancer_command(&ours, HarnessKind::ClaudeCode));
        assert!(is_agentlemancer_command(older, HarnessKind::ClaudeCode));
        assert!(is_agentlemancer_command(unquoted, HarnessKind::ClaudeCode));
        assert!(is_agentlemancer_command(
            double_quoted,
            HarnessKind::ClaudeCode
        ));
        assert!(is_agentlemancer_command(
            short_no_flag,
            HarnessKind::ClaudeCode
        ));
        assert!(is_agentlemancer_command(
            wrapper_with_flag,
            HarnessKind::ClaudeCode
        ));
    }

    #[test]
    fn recognition_does_not_claim_another_programs_hook_or_a_foreign_command() {
        let claude = some(
            command_line(
                Path::new("/opt/agentlemancer"),
                HarnessKind::ClaudeCode,
                Path::new("/e"),
            ),
            "our claude command line",
        );

        assert!(
            !is_agentlemancer_command(&claude, HarnessKind::Opencode),
            "an opencode uninstall must not remove the claude hook"
        );
        for foreign in [
            "prettier --write",
            "notify-send 'claude stopped'",
            "hook claude",
            "rtk hook claude",
            "/usr/local/bin/rtk hook claude",
            "'gentleman' 'hook' 'claude'",
        ] {
            assert!(
                !is_agentlemancer_command(foreign, HarnessKind::ClaudeCode),
                "{foreign:?} is not an agentlemancer invocation"
            );
        }
    }
}

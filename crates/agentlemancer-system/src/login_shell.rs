//! The login shell every **agent-harness spawn** runs through, and the one place its command
//! line is composed (`ADR-0010`).
//!
//! # Why a shell at all
//!
//! `wezterm cli spawn -- opencode --session ses_…` resolves `opencode` against the **mux
//! server's** inherited `PATH`, not the user's. A `WezTerm` launched from the Dock carries the
//! bare launchd default (`/usr/bin:/bin:/usr/sbin:/sbin`), and the two Harnesses this
//! project knows install outside all four of those directories — verified on the machine the
//! incident happened on, 2026-08-10: `opencode` in `~/.opencode/bin`, `claude` in
//! `~/.local/bin`. The spawn died on arrival with `wezterm`'s own "No viable candidates found in
//! PATH", while the same command typed into the *same* user's own pane worked, because their
//! `default_prog` is `['/bin/zsh', '-l']` and that shell rebuilds `PATH` before anything runs.
//!
//! Whether a Resurrect worked therefore depended on how `WezTerm` had been launched. This module
//! removes that coin flip by spawning what the user's own panes already spawn: their login shell,
//! which is then replaced by the agent.
//!
//! # The shape, and every part of it
//!
//! ```text
//! /bin/zsh -l -i -c "exec 'opencode' '--session' 'ses_0150f8a11'"
//! ```
//!
//! - **[`LOGIN_SHELL`] is fixed and absolute.** Not `$SHELL`: agentlemancer's own environment is as
//!   launchd-bare as the mux server's when `WezTerm` was started from the Dock, so `$SHELL` is
//!   neither reliably set nor a statement about the *user's* shell when it is; and the mux
//!   server's environment — the one the spawn actually inherits — cannot be read from here at
//!   all. A fixed absolute path is the deterministic choice, and `/bin/zsh` is macOS's own
//!   system shell (the default login shell since Catalina) and the shell the incident machine's
//!   `default_prog` names. The honest cost is written down rather than hidden: a machine with no
//!   `/bin/zsh` cannot spawn at all, which `agentlemancer doctor` reports in one line
//!   ([`is_available`]) and which every spawn failure names.
//! - **`-l -i` — a login *and* interactive shell**, because that is exactly what the user's own
//!   panes get (`default_prog = ['/bin/zsh', '-l']` attached to a tty *is* interactive), and
//!   because `-l` alone would not have fixed the incident. Measured on the incident machine:
//!   with `-l -c` only, `claude` resolves (its `PATH` entry is in `~/.zshenv`) and `opencode`
//!   does **not** (its entry is in `~/.zshrc`, which a non-interactive shell never reads) — the
//!   very harness that failed. `-i` sources `~/.zshrc`, and the resolution then matches the
//!   user's own pane exactly.
//! - **`exec`**, so the shell is *replaced* by the agent rather than sitting between it and the
//!   pty. That is not tidiness: `agentlemancer_agents::recognition::recognize_agent_process`
//!   attributes a process by its `argv[0]`, and `agentlemancer_agents::opencode::session_in_argv`
//!   reads the Session id out of the same command line. Without `exec`, the process on that tty is
//!   `/bin/zsh -l -i -c exec opencode --session …`, which attributes to no Harness while
//!   still *naming* a Session — the shape that would hand a Card a shell's liveness. With
//!   `exec`, `ps` shows the agent's own argv, byte for byte what it showed before this module
//!   existed.
//! - **Every word single-quoted**, each `'` inside a word written `'\''`, and a word holding a
//!   NUL is **refused** ([`Unquotable`]) — nothing was spawned. One escaping for every spawn
//!   (ADR-0010's 2026-11-12 amendment): a Harness launch, Summon, Resurrect, a configured
//!   `[programs]` path, a Spell's `run` command, executable path and `pane` command, a Summon
//!   prompt. The absolute-path rule for `[programs]` stays a startup check
//!   (`agentlemancer::config`).
//!
//! # Hazards, recorded rather than solved
//!
//! - **An `~/.zshrc` that ends in `exec tmux` (or `exec fish`, or any other takeover) takes over
//!   this spawn too**, and the agent's own command never runs. Nothing here can detect that: the
//!   rc file is the user's, agentlemancer must not read it, and the same rc takes over every pane
//!   they open by hand. It is visible — the pane shows what happened — and the Card degrades
//!   honestly through `Unknown · starting` to `Dead` when nothing ever reports.
//! - **Interactive startup writes to the pane** (prompt frameworks, instant-prompt escape
//!   sequences, motd-style output) before the agent replaces the shell. This is the pane agentlemancer
//!   just created for that agent, and the output is identical to what the user sees when they
//!   open a pane themselves, so it is accepted rather than suppressed — suppressing it would mean
//!   *not* running what their own panes run, which is the whole guarantee.
//! - **Interactive startup takes time** (plugin managers, completion initialisation). The spawn
//!   receipt window is 45 seconds, which is orders of magnitude more than a shell startup, so a
//!   slow rc costs a Card a moment of `Unknown · starting` and nothing else.
//!
//! # Scope
//!
//! This wrapper applies to **agent-harness spawns only** — Summon and Resurrect, every placement,
//! both the Portal-rotation and the fallback paths. agentlemancer's own `wezterm cli` invocations are
//! not wrapped and must never be: they resolve a binary agentlemancer itself found
//! (`WeztermCli::on_path`) and run with no shell anywhere near them.

use agentlemancer_core::ports::{Argv, PaneThen};
use agentlemancer_core::text::{HoldsNul, briefly, shell_single_quote};

/// The absolute path of the login shell every agent-harness spawn runs through.
///
/// Fixed, never `$SHELL`, and never resolved on `PATH` — see the module docs for the whole
/// argument, and [`is_available`] for what to report when it is not there.
pub const LOGIN_SHELL: &str = "/bin/zsh";

/// The flags [`compose`] passes [`LOGIN_SHELL`], in order, before the command string.
///
/// `-l` (login) and `-i` (interactive) together are what a `WezTerm` pane's own shell is, and
/// `-c` must stay last: everything after it is the command, not another flag.
pub const LOGIN_SHELL_FLAGS: [&str; 3] = ["-l", "-i", "-c"];

// A Spell runs in a fresh background process group with piped output, not in a pane's foreground
// tty. Interactive zsh performs job-control setup there and stops on SIGTTOU before the boundary.
const SPELL_LOGIN_SHELL_FLAGS: [&str; 2] = ["-l", "-c"];

/// The word every composed command starts with, so the shell is replaced by the agent and `ps`
/// shows the agent's own argv (module docs, "The shape").
pub const EXEC_KEYWORD: &str = "exec";

/// A command line for [`LOGIN_SHELL`] built by [`compose`] or [`compose_with_boundary`].
///
/// The argv is private and those are the only constructors, so no code path in this crate can
/// spell a wrapped spawn that skips the wrapper, quotes a word by hand, or forgets
/// [`EXEC_KEYWORD`] — the same structural discipline `wezterm::CliArgv` applies to
/// `--no-auto-start` (`ADR-0009`). Agent-harness composition produces
/// `[LOGIN_SHELL, "-l", "-i", "-c", script]`; Spell composition produces
/// `[LOGIN_SHELL, "-l", "-c", script]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginShellCommand {
    /// The whole argv, shell first, in the constructor-specific shape documented on the type.
    argv: Vec<String>,
}

impl LoginShellCommand {
    /// The whole command line, shell first — the form a spawn call needs.
    ///
    /// [`compose`] returns five words (shell, three flags, command); [`compose_with_boundary`]
    /// returns four (shell, two flags, command).
    #[must_use]
    pub fn to_vec(&self) -> Vec<String> {
        self.argv.clone()
    }

    /// Test-only: the command string the shell is asked to run — `exec 'harness' 'arg'…`, every
    /// word single-quoted — which is the last word of the argv.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn script(&self) -> &str {
        self.argv.last().map_or("", String::as_str)
    }
}

/// A word of an agent's own command line that cannot be spelled inside a single-quoted shell
/// word, so **nothing was spawned**.
///
/// Carries the pair every error in this project carries — what was expected and what was found —
/// so the caller can surface it verbatim without re-deriving prose (Errors Are Written for
/// Agents). Terminal: the same argv composed again fails the same way.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("expected {expected}, found {found}")]
pub struct Unquotable {
    /// What a composable command line looks like, in prose an agent can act on.
    pub expected: String,
    /// The word that could not be composed, and what is wrong with it.
    pub found: String,
}

/// Composes `argv` — a Harness's own command line — into the login-shell invocation that
/// runs it (module docs).
///
/// The one constructor for [`LoginShellCommand`], and the only place a shell command string is
/// built in this workspace.
///
/// # Errors
///
/// [`Unquotable`] when any word of `argv` holds a NUL byte, naming that word. Refused *before*
/// anything is spawned. A single quote is escaped (`'\''`), so a Session id or a configured
/// harness path that arrived from disk with a quote in it can never become an injection into a
/// shell running as the user.
pub fn compose(argv: &Argv) -> Result<LoginShellCommand, Unquotable> {
    let mut script = String::from(EXEC_KEYWORD);
    for word in argv.to_vec() {
        script.push(' ');
        script.push_str(&quote(&word)?);
    }

    let mut whole = Vec::with_capacity(LOGIN_SHELL_FLAGS.len() + 2);
    whole.push(LOGIN_SHELL.to_owned());
    whole.extend(LOGIN_SHELL_FLAGS.iter().map(|flag| (*flag).to_owned()));
    whole.push(script);

    Ok(LoginShellCommand { argv: whole })
}

/// Composes a Spell invocation with one caller-supplied startup boundary emitted independently
/// on stdout and stderr immediately before `exec`.
///
/// This is the only licensed extension of [`compose`]: quoting, the fixed shell, and refusal
/// rather than escaping remain shared. Unlike pane-hosted Harness spawns, a Spell uses a
/// non-interactive login shell because its fresh background process group has no foreground tty
/// in which interactive zsh can perform job-control setup. `boundary` must already be internal
/// ASCII text.
///
/// # Errors
///
/// [`Unquotable`] under the same conditions as [`compose`].
pub fn compose_with_boundary(argv: &Argv, boundary: &str) -> Result<LoginShellCommand, Unquotable> {
    let mut exec = String::from(EXEC_KEYWORD);
    for word in argv.to_vec() {
        exec.push(' ');
        exec.push_str(&quote(&word)?);
    }
    let marker = quote(boundary)?;
    let script = format!("printf '%s\\n' {marker}; printf '%s\\n' {marker} >&2; {exec}");
    let mut argv = Vec::with_capacity(SPELL_LOGIN_SHELL_FLAGS.len() + 2);
    argv.push(LOGIN_SHELL.to_owned());
    argv.extend(
        SPELL_LOGIN_SHELL_FLAGS
            .iter()
            .map(|flag| (*flag).to_owned()),
    );
    argv.push(script);
    Ok(LoginShellCommand { argv })
}

/// One word single-quoted for [`LOGIN_SHELL`] (`agentlemancer_core::text::shell_single_quote`),
/// or [`Unquotable`] naming the word when it holds a NUL, which cannot survive `exec`'s own
/// argument encoding.
fn quote(word: &str) -> Result<String, Unquotable> {
    shell_single_quote(word).map_err(|HoldsNul| Unquotable {
        expected: format!(
            "every word of the command line to be free of NUL bytes for {LOGIN_SHELL}"
        ),
        found: format!("the word {} holds a NUL byte", briefly(word)),
    })
}

/// Composes a `pane` Step's Hosted command into the login-shell invocation its pane runs
/// (`ADR-0057` slice 2).
///
/// The fixed login startup (`-l -i`, as every pane the user opens) runs first.
/// [`PaneThen::KeepShell`]: the command is evaluated by a fresh non-login `zsh -c` inside zsh's
/// `{ … } always { … }` — an `exit`, an `exec`, an error or a Ctrl-C in it ends only that child —
/// and the `always` block then replaces the pane's shell with an interactive login shell, the
/// Kept shell, in the same process. A Ctrl-C during the first login startup, before the `-c`
/// text runs, ends the pane's shell (`ADR-0057`'s slice 2b amendment).
/// [`PaneThen::Close`]: the pane's process is replaced
/// by the `zsh -c`, so it ends with the command; whether `WezTerm` then closes the pane is the
/// operator's `exit_behavior`, never changed here. No nonce, no boundary, no output capture:
/// nothing reads a pane's output.
///
/// # Errors
///
/// [`Unquotable`] when `command` holds a NUL byte.
pub fn compose_pane(command: &str, then: PaneThen) -> Result<LoginShellCommand, Unquotable> {
    let shell = quote(LOGIN_SHELL)?;
    let c_flag = quote("-c")?;
    let body = quote(command)?;
    let script = match then {
        PaneThen::KeepShell => {
            let login = quote("-l")?;
            let interactive = quote("-i")?;
            format!(
                "{{ {shell} {c_flag} {body} }} always {{ {EXEC_KEYWORD} {shell} {login} {interactive} }}"
            )
        }
        PaneThen::Close => format!("{EXEC_KEYWORD} {shell} {c_flag} {body}"),
    };
    let mut argv = Vec::with_capacity(LOGIN_SHELL_FLAGS.len() + 2);
    argv.push(LOGIN_SHELL.to_owned());
    argv.extend(LOGIN_SHELL_FLAGS.iter().map(|flag| (*flag).to_owned()));
    argv.push(script);
    Ok(LoginShellCommand { argv })
}

/// Whether [`LOGIN_SHELL`] is on this machine and executable by this process.
///
/// A **report**, never a gate: nothing here falls back to another shell when this answers
/// `false`, because a fallback is the coin flip this module exists to remove. `agentlemancer doctor`
/// prints it, so "why did every Resurrect fail?" is answerable from the same read-only command as
/// everything else, and a spawn's own failure names the shell too.
#[must_use]
pub fn is_available() -> bool {
    crate::is_executable_file(std::path::Path::new(LOGIN_SHELL))
}

#[cfg(test)]
mod tests {
    use super::{
        EXEC_KEYWORD, LOGIN_SHELL, LOGIN_SHELL_FLAGS, LoginShellCommand, compose, is_available,
    };
    use agentlemancer_core::ports::{Argv, PaneThen};

    fn composed(harness: &str, args: &[&str]) -> LoginShellCommand {
        let agent = Argv::new(
            harness.to_owned(),
            args.iter().map(|arg| (*arg).to_owned()).collect(),
        );
        match compose(&agent) {
            Ok(command) => command,
            Err(error) => panic!("{harness} {args:?} must compose, got {error}"),
        }
    }

    #[test]
    fn a_resume_becomes_a_login_shell_that_execs_the_agent() {
        let command = composed("opencode", &["--session", "ses_0150f8a11"]);

        assert_eq!(
            command.to_vec(),
            vec![
                "/bin/zsh".to_owned(),
                "-l".to_owned(),
                "-i".to_owned(),
                "-c".to_owned(),
                "exec 'opencode' '--session' 'ses_0150f8a11'".to_owned(),
            ],
            "the incident's own command line, wrapped"
        );
    }

    #[test]
    fn the_shell_is_a_fixed_absolute_path_with_login_and_interactive_flags() {
        // The three decisions this module exists for, pinned as facts rather than as prose:
        // an absolute shell (never `$SHELL`, never `PATH`), a login shell, and an interactive
        // one — `-i` is what reads `~/.zshrc`, where the incident machine's `opencode` lives.
        assert!(
            LOGIN_SHELL.starts_with('/'),
            "a relative shell would resolve against the same PATH this module distrusts"
        );
        assert_eq!(LOGIN_SHELL_FLAGS, ["-l", "-i", "-c"]);
        assert_eq!(
            LOGIN_SHELL_FLAGS.last(),
            Some(&"-c"),
            "-c must stay last: everything after it is the command"
        );
    }

    #[test]
    fn the_command_starts_with_exec_so_ps_shows_the_agents_own_argv() {
        // The attribution pin's pure half:
        // `agentlemancer_agents::recognition::recognize_agent_process` reads `argv[0]`, so the
        // shell must be *replaced*, not left in front of the agent. The live half is
        // `crates/agentlemancer-e2e/tests/journeys.rs`'s J8.
        let command = composed("claude", &["--resume", "01997d3f"]);

        assert!(
            command.script().starts_with(&format!("{EXEC_KEYWORD} ")),
            "{}",
            command.script()
        );
        assert_eq!(command.script(), "exec 'claude' '--resume' '01997d3f'");
    }

    #[test]
    fn a_summon_composes_with_no_arguments_at_all() {
        let command = composed("claude", &[]);

        assert_eq!(command.script(), "exec 'claude'");
        assert_eq!(command.to_vec().len(), 5, "shell, three flags, one command");
    }

    #[test]
    fn an_absolute_program_spelling_is_quoted_absolutely() {
        // What `[programs] opencode = "/abs/path"` composes to: still through the wrapper, so
        // the rc file still runs, but no PATH lookup is involved at all.
        let command = composed("/Users/u/.opencode/bin/opencode", &["--session", "ses_a"]);

        assert_eq!(
            command.script(),
            "exec '/Users/u/.opencode/bin/opencode' '--session' 'ses_a'"
        );
    }

    #[test]
    fn spaces_and_shell_metacharacters_stay_inside_their_quotes() {
        let command = composed(
            "/Applications/Harnesses/claude",
            &["--resume", "a b; rm -rf /", "$(whoami)", "`id`", "a|b&c"],
        );

        assert_eq!(
            command.script(),
            "exec '/Applications/Harnesses/claude' '--resume' 'a b; rm -rf /' '$(whoami)' \
             '`id`' 'a|b&c'",
            "single quotes make every one of these literal; none of them may be escaped away"
        );
    }

    #[test]
    fn a_single_quote_is_escaped_so_it_stays_one_literal_word() {
        let command = composed("claude", &["--resume", "a'; touch /tmp/pwned; #"]);

        assert_eq!(
            command.script(),
            "exec 'claude' '--resume' 'a'\\''; touch /tmp/pwned; #'"
        );
    }

    #[test]
    fn a_program_spelling_holding_a_single_quote_composes() {
        let command = composed("/Users/o'brien/bin/claude", &[]);

        assert_eq!(command.script(), "exec '/Users/o'\\''brien/bin/claude'");
    }

    #[test]
    fn a_kept_pane_runs_its_command_isolated_then_execs_an_interactive_login_shell() {
        let command = super::compose_pane("make 'x'", PaneThen::KeepShell)
            .unwrap_or_else(|error| panic!("{error}"));

        assert_eq!(
            command.to_vec(),
            vec![
                "/bin/zsh".to_owned(),
                "-l".to_owned(),
                "-i".to_owned(),
                "-c".to_owned(),
                "{ '/bin/zsh' '-c' 'make '\\''x'\\''' } always { exec '/bin/zsh' '-l' '-i' }"
                    .to_owned(),
            ]
        );
    }

    #[test]
    fn a_closing_pane_replaces_its_shell_with_the_command() {
        let command = super::compose_pane("exit 3", PaneThen::Close)
            .unwrap_or_else(|error| panic!("{error}"));

        assert_eq!(command.script(), "exec '/bin/zsh' '-c' 'exit 3'");
    }

    #[test]
    fn a_pane_command_holding_a_nul_is_refused() {
        let error = match super::compose_pane("a\0b", PaneThen::KeepShell) {
            Err(error) => error,
            Ok(command) => panic!("a NUL must not compose, got {:?}", command.to_vec()),
        };
        assert!(error.found.contains("NUL"), "{error}");
    }

    #[test]
    fn a_word_holding_a_nul_byte_is_refused() {
        let argv = Argv::new("claude".to_owned(), vec!["--resume\0evil".to_owned()]);

        let error = match compose(&argv) {
            Err(error) => error,
            Ok(command) => panic!("a NUL must not compose, got {:?}", command.to_vec()),
        };
        assert!(error.found.contains("NUL"), "{error}");
    }

    #[test]
    fn availability_is_a_statement_about_the_one_fixed_shell() {
        // Whatever this machine answers, the answer must be about `/bin/zsh` itself: there is no
        // second candidate in this module for it to have drifted onto, and no fallback for it to
        // have silently taken.
        use std::os::unix::fs::PermissionsExt as _;

        let expected = std::fs::metadata(LOGIN_SHELL)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0);

        assert_eq!(is_available(), expected);
    }
}

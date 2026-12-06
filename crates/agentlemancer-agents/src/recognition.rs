//! Which Harness one observed process is: a pure reading of the `ucomm` and `args` columns
//! `agentlemancer_system::ps` reports, beside the adapters that write those command lines.
//!
//! The `ps` shell-out stays in `agentlemancer_system::ps`; it reports every process verbatim,
//! agent or not — the port reports, it never decides (`core::ports`). What a command line *means*
//! is knowledge about each Harness's own argv, so it lives here, next to `omp::OPTIONS_END` and
//! the other argv readers, and reads that one declaration rather than a second copy of it.
//! *Weighing* a verdict into a Card state is `reconcile`'s alone. A process nobody recognizes is
//! simply not evidence of a Harness — an honest absence, never a guess.
//!
//! `ucomm` is truncated by both kernels — macOS to 16 bytes, Linux to 15 — which is visible in
//! `agentlemancer-system`'s committed `ps` fixtures (`gitstatusd-darwi`). That truncation is the
//! reason the exact recognition rule below is a set of short, exact names rather than a substring
//! or path match.
//!
//! **Recognition rule (add-only), `ucomm`-only.** A process is a Harness iff its
//! `ucomm` is exactly one of the names `agent_comm` lists — `claude` for Claude Code,
//! `opencode` for opencode. Exact, case-sensitive, no path matching, no substring matching:
//! `claude-wrapper` and `notclaude` are not Claude Code, and neither is a shell whose argv
//! happens to mention it. The set is **add-only**: a new Harness appends a name, an
//! existing name is never changed, because a renamed one silently turns every running Session
//! of that harness into a Card that cannot be recognized. A new name must fit in 15 bytes or
//! the truncation above will make it unmatchable on Linux.
//!
//! **`ucomm` is not trustworthy for Claude Code, evidenced live.** `ps -axo pid,tty,ucomm,args`
//! against a real, running `claude` CLI on this machine (pid 12034, tty `ttys000`) reported
//! `ucomm` as `2.1.223` — not `claude` at all, but a **version string**. The reason is visible
//! on disk: `~/.local/share/claude/versions/` holds Mach-O binaries *named by their version*
//! (`2.1.223`, `2.1.224`, …), and the launcher at `~/.local/bin/claude` re-execs straight into
//! one of them, so the kernel's accounting name becomes that versioned binary's own filename.
//! `args` for that same process was simply `claude` — the bare name the user typed — because
//! re-exec keeps `argv[0]` as the caller wrote it. This is exactly the gap
//! `recognize_agent_process` closes: it is `ucomm`-independent where `ucomm` is the least
//! trustworthy. A live opencode process observed at the same time showed `ucomm` **and** `args`
//! both as the bare name `opencode` (today's opencode ships one native binary; see
//! `recognize_agent_process`'s doc for the npm-registry check behind that claim), so the
//! `ucomm` rule already covers it — the widening below is for opencode's sake defense-in-depth,
//! not a fix for an observed gap.
//!
//! **This recognizer's output is a liveness input, not a diagnostics-only convenience.**
//! `agentlemancer::gather` calls [`recognize_agent_process`] once, at the single funnel every
//! observation passes through, and stamps its verdict onto `ProcessObservation::harness`. From
//! there `reconcile`'s Rule L2 reads it directly: an occupied pane counts as this Session's own
//! harness sitting in it only when some process on that tty carries this function's verdict for
//! `id.harness`. A `None` this function returns for every process on a tty can therefore
//! contribute directly to a `Dead` verdict — `core::reconcile`'s Rule L2 documents that trade in
//! full, including its accepted failure direction. Widening or narrowing the rules below is
//! consequently *not* a cosmetic change confined to `agentlemancer doctor`: it changes which real,
//! running Harness processes agentlemancer can see, and, through Rule L2, which live Sessions a
//! Card can be told apart from `Dead`. Maintainers must treat this module with the same care as a
//! change to a public trait — verify a change against a real process listing before loosening or
//! tightening a match, and read `core::reconcile`'s Rule L2 before assuming the blast radius stops
//! here.
//!
//! **Known, deliberate incompleteness.** `recognize_agent_process` below still cannot see a
//! Harness whose interpreter-fronted wrapper renames neither `ucomm` nor `argv[0]`/
//! `argv[1]` to something recognizable (an obfuscated bundler output, say) — that Session's
//! process stays invisible to this recognizer, and `reconcile` will honestly derive `Unknown`
//! for it rather than `Dead`, exactly as it does for a tty `ps` cannot read at all.
//! Widening further is deferred until a real Session goes unrecognized this way; today's rules
//! trade that residual gap for zero risk of matching a process that only *mentions* a
//! Harness somewhere in its command line.
//!
//! **A second, narrower incompleteness: `spaced_path_candidates`'s join is heuristic, not a
//! shell-quoting parser.** `ps`'s `args` column is tokenized on bare whitespace, with no
//! knowledge of quoting, so a spaced absolute path (`~/Library/Application Support/claude/…`,
//! expanded by the shell before `exec`) arrives pre-split and is rejoined by guessing that a
//! continuation token never itself starts with `/`. Two bounds follow directly from that guess:
//! it stops the moment *any* later token happens to start with `/` — a spaced install path
//! followed by an absolute-path argument (`"…/My Agent" /Users/x/file`) is rejoined only up to
//! the space, and the argument beyond it is never reached — and it gives up after
//! `MAX_JOINED_ARGV_TOKENS` tokens, so a path spaced across more components than that is not
//! rejoined at all. Both failures degrade to the same honest place as every other unrecognized
//! layout: `None`, and `reconcile` deriving `Unknown` rather than guessing a state. Widening the
//! cap or teaching the join actual quote-awareness is deferred until a real install exhibits
//! either shape; today's heuristic is sized to the one shape observed (a single spaced directory
//! component in a macOS install path) plus headroom, not to a hypothetical worst case.

use std::path::Path;

use agentlemancer_core::domain::HarnessKind;
use agentlemancer_core::ports::ProcessObservation;

use crate::omp::OPTIONS_END as OMP_OPTIONS_END;

/// The `ucomm` a Harness's process reports.
///
/// ONE-WAY DOOR in the same sense as `HarnessKind::wire_name`: this is matched against
/// what other people's processes are called, so it is add-only — see the recognition rule in
/// the module documentation. Exhaustive with no `_` arm, so adding a Harness does not
/// compile until its process name is decided here.
#[must_use]
pub const fn agent_comm(harness: HarnessKind) -> &'static str {
    match harness {
        HarnessKind::ClaudeCode => "claude",
        HarnessKind::Opencode => "opencode",
        HarnessKind::Omp => "omp",
    }
}

/// The Harness a process's `ucomm` names, if any.
///
/// Exact match only (see the module's recognition rule): `None` for everything else,
/// including a wrapper script or a shell whose command line merely mentions an agent. `None`
/// is an honest "this is not evidence of a Harness", never "this tty has no agent" —
/// that conclusion needs the whole tty's listing, and it is `reconcile`'s to draw.
#[must_use]
pub fn recognize_harness(comm: &str) -> Option<HarnessKind> {
    HarnessKind::ALL
        .into_iter()
        .find(|harness| comm == agent_comm(*harness))
}

/// A runtime whose own `argv[0]` reports its *own* name, never the script it was told to run —
/// interpreters that front an npm-packaged CLI. Add-only, same discipline as `agent_comm`:
/// covers the packaging shape the `opencode-ai` npm registry entry's `bin` field could plausibly
/// have taken (a `node`/`bun` shebang script), not one observed live on this machine — see
/// `recognize_agent_process`'s doc for what was actually observed.
const KNOWN_RUNTIMES: [&str; 2] = ["node", "bun"];

/// The path-component name that governs a versioned-binary layout for `harness`, if one has
/// been observed. `None` means agentlemancer has not seen such a layout for that harness, so the
/// versioned-binary rule in `recognize_agent_process` never fires for it — the conservative
/// default is to match nothing rather than guess at an unobserved layout.
///
/// Only Claude Code has an entry, from the live evidence in `recognize_agent_process`'s doc:
/// `~/.local/share/claude/versions/<version>` is a directory of Mach-O binaries named by their
/// version, and the process that execs directly into one of them has `argv[0]` equal to that
/// binary's own path — no component of it spells `claude`. Exhaustive with no `_` arm, so a
/// new Harness forces a decision here, same as `agent_comm`.
const fn versioned_binary_dir(harness: HarnessKind) -> Option<&'static str> {
    match harness {
        HarnessKind::ClaudeCode => Some("claude"),
        HarnessKind::Opencode | HarnessKind::Omp => None,
    }
}

/// The final path component of one whitespace-delimited `args` token — `argv[0]` or `argv[1]`
/// — for the basename comparisons `recognize_agent_process` makes. Falls back to the token
/// itself when it has no final component to extract (empty, or `/`-only), which only ever
/// makes the subsequent exact-name comparison fail rather than panic.
fn final_component(token: &str) -> &str {
    Path::new(token)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(token)
}

/// Every component of one whitespace-delimited `args` token, split on `/`, for the
/// versioned-binary rule's adjacency check. Empty components (a leading `/`, a doubled `/`)
/// are dropped, matching `std::path::Path::components`'s own normalization.
fn path_components(token: &str) -> Vec<&str> {
    Path::new(token)
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect()
}

/// Whether `argv0`'s path has `harness`'s known versioned-binary layout: a component equal to
/// `versioned_binary_dir(harness)` immediately followed by `versions`, with at least one more
/// component after that pair (the version-named binary itself — the thing `argv0` names).
/// `false` when `harness` has no known layout, or when `argv0` does not have this exact shape;
/// never a substring search over `argv0`'s raw text.
fn matches_versioned_binary(argv0: &str, harness: HarnessKind) -> bool {
    let Some(dir) = versioned_binary_dir(harness) else {
        return false;
    };
    path_components(argv0)
        .windows(3)
        .any(|window| window[0] == dir && window[1] == "versions")
}

/// How many whitespace-delimited tokens [`spaced_path_candidates`] will join into one candidate
/// path. `ps`'s `args` column is tokenized naively, on whitespace, with no knowledge of shell
/// quoting — so a real, single argv element that itself contains a space (a macOS install under
/// `~/Library/Application Support/…`) arrives as several tokens, and without rejoining them,
/// every path rule below is defeated by the space alone. The cap bounds how far the join can run
/// before giving up: generous enough for any install path observed or plausible, small enough
/// that an unrelated, long command line cannot be joined arbitrarily far in search of a match.
const MAX_JOINED_ARGV_TOKENS: usize = 8;

/// Every candidate value one whitespace-split argv position (`argv[0]`, or `argv[1]` behind a
/// known runtime) might actually be, when the real path it names may have been split across
/// several tokens by `args`'s naive whitespace tokenization.
///
/// `tokens` is the remaining token slice starting at the position being recognized. When its
/// first token does not start with `/` it is not an absolute path at all — a bare name
/// (`claude`) or a relative one — so it is returned alone, unchanged from today's behavior.
/// When it does start with `/`, candidates are built by progressively joining more tokens with a
/// single space, stopping the moment the *next* token to add itself starts with `/`: that shape
/// is a new, separate absolute-path argument (`/usr/bin/vim /Users/x/file`, where the second
/// token is `vim`'s own argument, never a continuation of `vim`'s own path), not a continuation
/// of this one. Every rule that consumes a candidate is checked against each of them, shortest
/// first, so an ordinary unspaced path still matches at its very first (one-token) candidate.
/// Capped at [`MAX_JOINED_ARGV_TOKENS`] joined tokens.
fn spaced_path_candidates(tokens: &[&str]) -> Vec<String> {
    let Some(&first) = tokens.first() else {
        return Vec::new();
    };
    if !first.starts_with('/') {
        return vec![first.to_owned()];
    }
    let mut end = 1;
    let mut candidates = vec![first.to_owned()];
    while end < tokens.len() && end < MAX_JOINED_ARGV_TOKENS && !tokens[end].starts_with('/') {
        end += 1;
        candidates.push(tokens[..end].join(" "));
    }
    candidates
}

/// The Harness `args` — a process's argv, space-joined, exactly as `ProcessObservation`
/// carries it — names, if any. The argv-aware half of `recognize_agent_process`; see that
/// function's doc for the evidence and the full, `ucomm`-including rule.
///
/// Conservative by construction: every check below is an *exact* comparison against one
/// candidate path's final path component, never a substring search over the whole line — a
/// `vim /Users/x/claude/notes.md` or a tool whose argument merely mentions `opencode` matches
/// nothing, because neither token *is* `claude` or `opencode` once reduced to its final path
/// component. See [`spaced_path_candidates`] for the one widening this function makes beyond a
/// single token: a spaced absolute path is tried as itself, rejoined, before being given up on.
fn recognize_from_args(args: &str) -> Option<HarnessKind> {
    let tokens: Vec<&str> = args.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }

    let programs = HarnessKind::ALL;
    let argv0_candidates = spaced_path_candidates(&tokens);

    // Rule 1: some candidate for argv[0]'s own final path component is the harness's binary
    // name.
    let excluded = is_excluded_process(args);
    for candidate in &argv0_candidates {
        let name = final_component(candidate);
        if let Some(harness) = programs
            .iter()
            .find(|harness| name == agent_comm(**harness))
        {
            // omp's broker and helpers share the binary name; the negative markers in
            // `is_excluded_process` are the only thing that tells an interactive Session
            // apart from them.
            if *harness == HarnessKind::Omp && excluded {
                continue;
            }
            return Some(*harness);
        }
    }

    // Rule 2: argv[0] itself — never spaced-joined, a runtime's own name is always one bare
    // token — is a known runtime, and some candidate for argv[1]'s final path component is the
    // harness's binary name — an interpreter-fronted install, argv[1]'s own path possibly spaced
    // the same way argv[0]'s can be.
    if KNOWN_RUNTIMES.contains(&tokens[0]) && tokens.len() > 1 {
        // The argv after the runtime token: the omp script is argv[1], and the "first
        // argument" a TUI subcommand is read from is argv[2] — the one after the omp
        // script, exactly as for a direct `omp` it is the one after argv0. Applying
        // omp's exclusion over this sub-argv (Rule 1's logic) keeps the TUI
        // subcommand at the right position. `args` is whitespace-tokenized, so the
        // suffix that begins right after the first runtime token is the same string the
        // predicate would see for a direct invocation.
        let after_runtime = &args.trim_start()[tokens[0].len()..];
        for candidate in spaced_path_candidates(&tokens[1..]) {
            let name = final_component(&candidate);
            if let Some(harness) = programs
                .iter()
                .find(|harness| name == agent_comm(**harness))
            {
                if *harness == HarnessKind::Omp && is_excluded_process(after_runtime) {
                    continue;
                }
                return Some(*harness);
            }
        }
    }

    // Rule 3: some candidate for argv[0]'s path has the harness's known versioned-binary layout.
    for candidate in &argv0_candidates {
        if let Some(harness) = programs
            .into_iter()
            .find(|harness| matches_versioned_binary(candidate, *harness))
        {
            return Some(harness);
        }
    }

    None
}

/// Whether the process's argv carries a marker that says it is **not** an interactive omp
/// Session process.
///
/// omp's broker and helper processes share the `omp` binary name (and, on Linux, a `ucomm`
/// that the kernel truncates to `omp daemon brok`), so the `ucomm` fallback in
/// [`recognize_agent_process`] cannot be trusted to tell them apart. This predicate is the
/// guard: a process whose argv contains any of the negative markers below is excluded from
/// omp recognition even when its `ucomm` says `omp`.
///
/// The markers are add-only:
/// - `__omp_worker_*` — omp's in-process helper daemons (the broker, the mnemopi embed).
/// - `-p` / `--print` — non-interactive print mode.
/// - `--mode` / `--mode=<value>` — RPC or other non-TUI mode (the M8 case: `--mode rpc` has
///   `comm=omp`; omp documents both spellings, Arc 13 QA-OMP-EQUALS-MODE).
/// - `--no-session` — a session-less invocation.
/// - A TUI subcommand as the first argument (`git`, `ps`, …) — an omp subcommand, not a
///   Session.
///
/// Claude Code and opencode argv never contain these markers, so this predicate never changes
/// their recognition.
///
/// **Options only.** A Summon prompt follows the `--` that ends omp's options
/// ([`crate::omp::OPTIONS_END`], `ADR-0057`), so the markers and the subcommand rule read the
/// words up to that boundary and no further — `omp -- explain --print in the manual` is an
/// interactive Session, not a print run. The boundary is searched only after omp's own
/// executable, so a `--` before it (a runtime's, a spaced path's) ends nothing.
#[must_use]
pub fn is_excluded_process(args: &str) -> bool {
    // The args may have been mis-split by `ps`'s row parser when the ucomm contains its own
    // space (e.g. the broker's `omp daemon brok`), so the negative markers may land in the middle
    // of the string rather than at tokens[0]. The gate on tokens[0] being "omp" is therefore not
    // reliable; instead the markers are looked for in every token up to the end of options.
    //
    // The markers are only meaningful when the args name an omp process: a `claude -p`
    // row must never be excluded by this predicate. The gate is "some token's final
    // path component is `omp`" — true for a bare `omp`, a PATH-resolved absolute path,
    // and a mis-split row whose args carry the full binary path.
    let all_tokens: Vec<&str> = args.split_whitespace().collect();
    let Some(executable) = all_tokens
        .iter()
        .position(|token| final_component(token) == "omp")
    else {
        return false;
    };
    let mut tokens = all_tokens[..=executable].to_vec();
    tokens.extend_from_slice(OMP_OPTIONS_END.options(&all_tokens[executable + 1..]));
    if tokens.len() < 2 {
        return false;
    }
    // The negative markers: helper names and flags.
    for token in &tokens {
        if token.starts_with("__omp_worker_")
            || *token == "-p"
            || *token == "--print"
            || *token == "--mode"
            || token.starts_with("--mode=")
            || *token == "--no-session"
        {
            return true;
        }
    }
    // TUI subcommand: `omp git`, `omp ps`, … The subcommand is the first argument after the
    // omp executable — wherever that executable's path splits into tokens (a spaced
    // `/…/Application Support/omp` is two tokens, the second ending in `omp`). In a mis-split
    // row the binary's tail landed in `command`, so the subcommand may be tokens[0] or [1];
    // those positions are checked too.
    let after_executable = tokens.get(executable + 1);
    tokens[0..2usize.min(tokens.len())]
        .iter()
        .chain(after_executable)
        .any(|token| OMP_SUBCOMMANDS.contains(token))
}

/// Every command omp dispatches its first argument to instead of a Session: the COMMANDS
/// section of `omp --help` on omp 18.6.0 (measured 2026-10-06, Arc 13
/// QA-OMP-SUBCOMMAND-COVERAGE), plus `serve`, `daemon` and `profile` from an earlier measured
/// sample, plus every name and alias omp 19.4.7 registers (`cli-commands.ts`, re-measured
/// 2026-12-06 with `omp --help`). `launch` is a registered command too, but it starts a Session,
/// so it is never listed. Add-only: a command omp drops stays harmless here, and one it adds is a
/// Session false positive until it is listed, so re-measure on every omp upgrade.
const OMP_SUBCOMMANDS: &[&str] = &[
    "__complete",
    "acp",
    "agents",
    "anonymize",
    "auth",
    "auth-broker",
    "auth-gateway",
    "bash",
    "bench",
    "browser-relay",
    "cleanse",
    "clip",
    "collab",
    "commit",
    "completions",
    "compress",
    "config",
    "daemon",
    "debug",
    "dry-balance",
    "find",
    "gallery",
    "gc",
    "git",
    "grep",
    "grievances",
    "if-bench",
    "images",
    "img",
    "install",
    "join",
    "login",
    "models",
    "mv",
    "play",
    "plugin",
    "plugins",
    "predict",
    "profile",
    "ps",
    "q",
    "read",
    "render",
    "say",
    "search",
    "secrets",
    "serve",
    "session",
    "setup",
    "sh",
    "share",
    "shell",
    "size-bench",
    "skill",
    "skills",
    "ssh",
    "stats",
    "stream",
    "tiny-models",
    "token",
    "toks",
    "ttsr",
    "update",
    "usage",
    "web-search",
    "wm-bench",
    "worktree",
    "wt",
    "zsh",
];

/// The Harness one observed process is, if any — the recognizer production code and
/// diagnostics should call, superseding a bare `recognize_harness(&process.command)`
/// wherever a process's *full* command line is available.
///
/// # The evidence this is built from
///
/// Live, on this machine: `ps -axo pid,tty,ucomm,args` against a running Claude Code CLI (pid
/// 12034, tty `ttys000`, launched by typing bare `claude`) reported `ucomm` as `2.1.223` — a
/// **version string**, not `claude` — because `~/.local/share/claude/versions/` holds Mach-O
/// binaries *literally named by their version* (`ls` shows `2.1.223`, `2.1.224`), and the
/// launcher at `~/.local/bin/claude` re-execs straight into one of them, so the kernel's
/// accounting name becomes that binary's own filename. The same process's `args` was simply
/// `claude`: re-exec keeps `argv[0]` as the caller typed it.
/// Sibling processes in that Claude Code process family, observed in the same pass, showed
/// `argv[0]` as the versioned binary's own full path
/// (`/Users/example-user/.local/share/claude/versions/2.1.224 --session-id …`) — Rule 3 below
/// exists for exactly that shape, and only for Claude Code: no such layout has been observed
/// for opencode.
///
/// A live opencode process on the same machine showed `ucomm` **and** `args` both as the bare
/// name `opencode`: today's `opencode-ai` npm package (checked against the public registry)
/// ships one platform-native executable per OS/architecture, not a `node`/`bun` wrapper, and
/// the locally installed `~/.opencode/bin/opencode` is that same kind of native binary. Rule 2
/// (an interpreter fronting the harness) is therefore defense-in-depth for an install shape
/// this machine does not exhibit, not a fix for an observed gap — cheap insurance against a
/// packaging choice (`node cli.js`) that is common enough elsewhere to be worth covering
/// conservatively.
///
/// # The rule
///
/// `recognize_from_args` tried first — an OR of three exact checks, in order, over `args`. Each
/// check against "`argv[0]`" or "`argv[1]`" below is tried against every candidate
/// `spaced_path_candidates` builds for that position, not only the single whitespace-delimited
/// token: a `ps`-reported path containing its own space (a macOS `~/Library/Application
/// Support/…` install) is torn across several tokens by naive whitespace splitting, and without
/// rejoining them every one of these path rules would silently stop matching such an install.
///
/// 1. Some candidate for `argv[0]`'s final path component equals the harness's own binary name
///    ([`agent_comm`]): covers a bare invocation (`claude`), a `PATH`-resolved absolute path
///    (`/Users/u/.local/bin/claude`), an app-bundle path
///    (`…/ClaudeCode.app/Contents/MacOS/claude`), and a spaced install directory fronting any of
///    those (`/Users/u/Library/Application Support/claude/versions/2.1.9`).
/// 2. `argv[0]`'s final component is a known runtime (`node`, `bun`) and some candidate for
///    `argv[1]`'s final path component equals the harness's binary name — `argv[1]`'s own path
///    may be spaced the same way `argv[0]`'s can be.
/// 3. Some candidate for `argv[0]`'s path has the harness's known versioned-binary layout — see
///    `versioned_binary_dir`.
///
/// Falls back to the exact `ucomm` rule ([`recognize_harness`]) only when `args` matched
/// none of the above — cheap, safe insurance for a process this OS could not reveal a command
/// line for (an empty `args`), or any other shape not yet covered. Never a substring match
/// anywhere in either field.
#[must_use]
pub fn recognize_agent_process(process: &ProcessObservation) -> Option<HarnessKind> {
    let args = recognize_from_args(&process.args);
    if args.is_some() {
        return args;
    }
    match recognize_harness(&process.command) {
        // The exclusion markers are omp's own (its broker, helpers, and modes share the
        // binary name). Only an omp-comm row may be demoted by them: a `claude` or
        // `opencode` row whose arguments merely mention `omp` or carry one of those
        // markers is a different program and stays attributed to its own comm.
        Some(HarnessKind::Omp) if is_excluded_process(&process.args) => None,
        Some(harness) => Some(harness),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        agent_comm, is_excluded_process, recognize_agent_process, recognize_from_args,
        recognize_harness,
    };
    use agentlemancer_core::domain::HarnessKind;
    use agentlemancer_core::ports::{Pid, ProcessObservation, TtyName};

    fn tty() -> TtyName {
        TtyName::new("/dev/ttys004".to_owned())
    }

    #[test]
    fn the_recognition_rule_is_exact() {
        assert_eq!(recognize_harness("claude"), Some(HarnessKind::ClaudeCode));
        assert_eq!(recognize_harness("opencode"), Some(HarnessKind::Opencode));
        for comm in [
            "",
            "Claude",
            "claude-wrapper",
            "notclaude",
            " claude",
            "claude ",
            "/usr/local/bin/claude",
            "node",
            "zsh",
        ] {
            assert_eq!(
                recognize_harness(comm),
                None,
                "{comm:?} must not be recognized as a Harness"
            );
        }
    }

    #[test]
    fn every_agent_program_has_a_process_name_short_enough_to_survive_truncation() {
        // Linux truncates `comm` to 15 bytes; a longer name would be unmatchable there, so
        // this is the compile-time-adjacent guard on the add-only rule.
        for harness in HarnessKind::ALL {
            let comm = agent_comm(harness);
            assert!(!comm.is_empty(), "`comm` must not be empty");
            assert!(comm.len() <= 15, "{comm} is too long to be recognized");
            assert_eq!(recognize_harness(comm), Some(harness));
        }
    }

    fn observation(command: &str, args: &str) -> ProcessObservation {
        ProcessObservation {
            pid: Pid::new(1),
            tty: Some(tty()),
            command: command.to_owned(),
            args: args.to_owned(),
            // The recognizer's *input*, never its output: it reads `command` and `args` and
            // ignores these classification fields, which the shell fills from what it returns.
            harness: None,
            forwards_sessions: false,
            names_session: None,
        }
    }

    #[test]
    fn a_bare_invocation_is_recognized_from_args_even_when_ucomm_is_a_version_string() {
        // The evidence this whole widening is built from: a live Claude Code process (pid
        // 12034, tty ttys000) whose ucomm was `2.1.223` — the version-named binary it re-execs
        // into (`~/.local/share/claude/versions/2.1.223`) — while its args was simply `claude`,
        // the bare name the user typed. ucomm alone never recognizes this process; args does.
        assert_eq!(recognize_harness("2.1.223"), None);
        assert_eq!(recognize_from_args("claude"), Some(HarnessKind::ClaudeCode));
        assert_eq!(
            recognize_agent_process(&observation("2.1.223", "claude")),
            Some(HarnessKind::ClaudeCode)
        );
    }

    #[test]
    fn a_path_resolved_or_app_bundle_argv0_is_recognized_by_its_final_component() {
        for args in [
            "/Users/u/.local/bin/claude daemon run --origin transient",
            "/Users/u/.local/share/claude/ClaudeCode.app/Contents/MacOS/claude --bg-pty-host x",
            "opencode",
            "/Users/u/.opencode/bin/opencode",
        ] {
            assert!(
                recognize_from_args(args).is_some(),
                "{args:?} names a recognizable program by its final path component"
            );
        }
        assert_eq!(
            recognize_from_args("/Users/u/.local/bin/claude daemon run"),
            Some(HarnessKind::ClaudeCode)
        );
        assert_eq!(
            recognize_from_args("/Users/u/.opencode/bin/opencode"),
            Some(HarnessKind::Opencode)
        );
    }

    #[test]
    fn the_versioned_binary_layout_is_recognized_only_for_claude_code() {
        // Observed live: sibling processes of the Claude Code family whose argv[0] is the
        // versioned binary's own full path, not a symlink or wrapper named `claude`.
        assert_eq!(
            recognize_from_args(
                "/Users/example-user/.local/share/claude/versions/2.1.224 --session-id abc"
            ),
            Some(HarnessKind::ClaudeCode)
        );
        assert_eq!(
            recognize_from_args("/home/u/.local/share/claude/versions/9.9.9"),
            Some(HarnessKind::ClaudeCode),
            "the rule is a path-component match, not tied to this machine's exact username"
        );
        // No such layout is on record for opencode: a look-alike path never matches it.
        assert_eq!(
            recognize_from_args("/home/u/.opencode/versions/1.0.0"),
            None,
            "opencode has no versioned-binary layout observed; the rule must not guess one"
        );
    }

    /// The detached Claude Code row of `agentlemancer-system`'s whole-machine macOS fixture
    /// (`fixtures/ps/macos_all.txt`, pid 56480), as `ps`'s tty-less parser hands it over (that
    /// parser's own tests pin these two columns): the recognizer attributes it with no rule of
    /// its own for processes on no tty.
    #[test]
    fn a_detached_row_is_recognized_by_the_same_rules_as_a_pane_row() {
        let detached = ProcessObservation {
            tty: None,
            ..observation(
                "2.1.224",
                "/Users/u/.local/share/claude/versions/2.1.224 --session-id \
                 be5f7a9e-91ed-4916-acda-a92dcebbb9b8 --resume \
                 /Users/u/.claude/projects/x/c45ceecc.jsonl",
            )
        };
        assert_eq!(
            recognize_agent_process(&detached),
            Some(HarnessKind::ClaudeCode)
        );
    }

    // ---- R-G23 differential: the exclusion is scoped to omp, nothing else moves ----------

    /// A Claude Code row whose arguments mention `omp` (a path, a flag, a file name) parses
    /// to `Some(ClaudeCode)` from `recognize_agent_process`: the omp exclusion gate never
    /// fires for a non-omp binary.
    #[test]
    fn a_non_omp_row_mentioning_omp_in_its_args_is_not_excluded() {
        let claude = observation("claude", "claude /home/u/omp-project --resume abc");
        assert_eq!(
            recognize_agent_process(&claude),
            Some(HarnessKind::ClaudeCode),
            "a claude row mentioning omp must stay recognized"
        );
        let opencode = observation("opencode", "opencode /home/u/omp-project");
        assert_eq!(
            recognize_agent_process(&opencode),
            Some(HarnessKind::Opencode),
            "an opencode row mentioning omp must stay recognized"
        );
        let claude_flags = observation(
            "claude",
            "claude --print omp --no-session --mode rpc git daemon",
        );
        assert_eq!(
            recognize_agent_process(&claude_flags),
            Some(HarnessKind::ClaudeCode),
            "a claude row carrying omp's own negative markers as arguments must stay recognized"
        );
    }

    #[test]
    fn an_interpreter_fronted_install_is_recognized_by_argv1() {
        for args in [
            "node /usr/local/lib/node_modules/opencode-ai/bin/opencode --port 4096",
            "bun /home/u/.bun/install/global/node_modules/opencode-ai/bin/opencode",
        ] {
            assert_eq!(
                recognize_from_args(args),
                Some(HarnessKind::Opencode),
                "{args:?}"
            );
        }
        // The rule is generic across programs, not opencode-special-cased.
        assert!(
            recognize_from_args(
                "node /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js"
            )
            .is_none(),
            "cli.js is not the program's own binary name — argv[1]'s final component must be exact"
        );
        assert_eq!(
            recognize_from_args("node /usr/local/bin/claude"),
            Some(HarnessKind::ClaudeCode),
            "but a runtime fronting a script that IS exactly named `claude` does match"
        );
    }

    #[test]
    fn nothing_is_ever_matched_by_a_substring_search() {
        for args in [
            // A path *containing* a harness's name, opened by an unrelated tool.
            "/usr/bin/vim /Users/x/claude/notes.md",
            "/usr/bin/vim /Users/x/opencode-notes/todo.md",
            // A directory named after a harness, run by an unrelated tool.
            "/usr/bin/ls --workdir /Users/u/projects/opencode-clone",
            // A near-miss binary name — no exact match anywhere.
            "claude-wrapper --foo",
            "notclaude",
            "/usr/local/bin/notopencode",
            // A runtime fronting something that is not the harness's own name.
            "node /usr/local/bin/notopencode",
            "bun ./scripts/opencode-helper.sh",
            // A `versions` component with no governing `claude`/`opencode` directory.
            "/opt/otherapp/versions/9.9.9",
            // `claude` present, but not immediately followed by `versions`.
            "/Users/u/.local/share/claude/plugins/some-plugin/bin/runner",
            // `claude` present as a dotted config-dir component, which is not this rule's
            // observed spelling (`.claude` != `claude`) — no guessed alternate spelling.
            "/Users/u/.claude/versions/9.9.9",
            // Empty argv.
            "",
        ] {
            assert_eq!(
                recognize_from_args(args),
                None,
                "{args:?} must not be recognized — no token is an exact match"
            );
        }
    }

    #[test]
    fn spaced_absolute_install_paths_are_rejoined_and_recognized() {
        // macOS commonly installs into `~/Library/Application Support/...`, whose own space
        // tears the real argv[0] across two ps-reported tokens (`ps`'s `args` column is split
        // on bare whitespace, with no knowledge of quoting). Without rejoining, every path rule
        // above is silently defeated by a space in the install directory's own name.
        assert_eq!(
            recognize_from_args(
                "/Users/x/Library/Application Support/claude/versions/2.1.9 --resume abc"
            ),
            Some(HarnessKind::ClaudeCode),
            "the versioned-binary rule must still fire once the spaced prefix is rejoined"
        );
        assert_eq!(
            recognize_from_args("/Users/x/My Tools/opencode"),
            Some(HarnessKind::Opencode),
            "a spaced directory fronting a bare opencode binary must still be recognized"
        );
        assert_eq!(
            recognize_from_args("node /Users/x/My Tools/opencode serve"),
            Some(HarnessKind::Opencode),
            "the same rejoining applies to argv[1] behind a known runtime"
        );
    }

    #[test]
    fn a_token_starting_with_a_slash_ends_the_join_because_it_is_a_new_argument() {
        // The negative twin of the test above. A token that itself starts with `/` is a
        // *separate* absolute-path argument, never a continuation of argv[0]'s own path — vim
        // opening a file that happens to live under a directory named after a Harness
        // must not be joined into vim's own (unrecognized) path.
        for args in [
            "/usr/bin/vim /Users/x/claude/versions/2.1.1",
            "vim notes.md",
            "claude-wrapper --x",
        ] {
            assert_eq!(
                recognize_from_args(args),
                None,
                "{args:?} must not be recognized"
            );
        }
    }

    #[test]
    fn recognize_agent_process_falls_back_to_ucomm_when_args_matches_nothing() {
        // args empty (this OS revealed no command line) but ucomm is still an exact match:
        // cheap, safe insurance, not a new risk — the ucomm rule was already exact.
        assert_eq!(
            recognize_agent_process(&observation("claude", "")),
            Some(HarnessKind::ClaudeCode)
        );
        // Neither field recognizes anything: an honest absence.
        assert_eq!(recognize_agent_process(&observation("zsh", "-zsh")), None);
    }

    // ---- R-G23: omp recognition (criterion 2) ----------------------------------------------

    /// An interactive omp process is recognized.
    #[test]
    fn interactive_omp_is_recognized() {
        let process = ProcessObservation {
            pid: Pid::new(1),
            tty: Some(TtyName::new("ttys004".to_owned())),
            command: "omp".to_owned(),
            args: "omp --resume abc".to_owned(),
            harness: None,
            forwards_sessions: false,
            names_session: None,
        };
        assert_eq!(recognize_agent_process(&process), Some(HarnessKind::Omp));
    }

    /// `omp git` is not recognized (TUI subcommand).
    #[test]
    fn omp_subcommand_is_not_recognized() {
        let process = ProcessObservation {
            pid: Pid::new(1),
            tty: Some(TtyName::new("ttys004".to_owned())),
            command: "omp".to_owned(),
            args: "omp git".to_owned(),
            harness: None,
            forwards_sessions: false,
            names_session: None,
        };
        assert_eq!(recognize_agent_process(&process), None);
    }

    /// `omp -p` is not recognized (print mode).
    #[test]
    fn omp_print_mode_is_not_recognized() {
        let process = ProcessObservation {
            pid: Pid::new(1),
            tty: Some(TtyName::new("ttys004".to_owned())),
            command: "omp".to_owned(),
            args: "omp -p".to_owned(),
            harness: None,
            forwards_sessions: false,
            names_session: None,
        };
        assert_eq!(recognize_agent_process(&process), None);
    }

    /// `omp --no-session` is not recognized.
    #[test]
    fn omp_no_session_is_not_recognized() {
        let process = ProcessObservation {
            pid: Pid::new(1),
            tty: Some(TtyName::new("ttys004".to_owned())),
            command: "omp".to_owned(),
            args: "omp --no-session".to_owned(),
            harness: None,
            forwards_sessions: false,
            names_session: None,
        };
        assert_eq!(recognize_agent_process(&process), None);
    }

    /// `omp __omp_worker_mnemopi_embed` is not recognized (helper).
    #[test]
    fn omp_helper_is_not_recognized() {
        let process = ProcessObservation {
            pid: Pid::new(1),
            tty: Some(TtyName::new("ttys004".to_owned())),
            command: "omp".to_owned(),
            args: "omp __omp_worker_mnemopi_embed".to_owned(),
            harness: None,
            forwards_sessions: false,
            names_session: None,
        };
        assert_eq!(recognize_agent_process(&process), None);
    }

    /// `omp --mode rpc` is not recognized (the M8 case: comm=omp).
    #[test]
    fn omp_mode_rpc_is_not_recognized() {
        let process = ProcessObservation {
            pid: Pid::new(1),
            tty: Some(TtyName::new("ttys004".to_owned())),
            command: "omp".to_owned(),
            args: "omp --mode rpc".to_owned(),
            harness: None,
            forwards_sessions: false,
            names_session: None,
        };
        assert_eq!(
            recognize_agent_process(&process),
            None,
            "the comm fallback must not resurrect an excluded omp process"
        );
    }

    /// `omp --mode=rpc` — omp's documented `--mode=<value>` spelling — is excluded exactly as
    /// `--mode rpc` is (Arc 13 QA-OMP-EQUALS-MODE: the real `omp --mode=rpc` is a
    /// non-interactive RPC process, never a Session's).
    #[test]
    fn omp_mode_equals_rpc_is_not_recognized() {
        let process = ProcessObservation {
            pid: Pid::new(1),
            tty: Some(TtyName::new("ttys004".to_owned())),
            command: "omp".to_owned(),
            args: "omp --mode=rpc".to_owned(),
            harness: None,
            forwards_sessions: false,
            names_session: None,
        };
        assert_eq!(recognize_agent_process(&process), None);
    }

    /// An omp process for `args`, as `ps` hands it over (unattributed).
    fn omp_row(args: &str) -> ProcessObservation {
        ProcessObservation {
            pid: Pid::new(1),
            tty: Some(TtyName::new("ttys004".to_owned())),
            command: "omp".to_owned(),
            args: args.to_owned(),
            harness: None,
            forwards_sessions: false,
            names_session: None,
        }
    }

    /// Every command omp 18.6.0 lists under COMMANDS (`omp --help`, measured 2026-10-06), and
    /// every name and alias omp 19.4.7 registers (re-measured 2026-12-06), is a subcommand, never
    /// a Session: omp dispatches a first argument that names a command to that command (Arc 13
    /// QA-OMP-SUBCOMMAND-COVERAGE; intent Q5). `omp launch …` is the one registered command that
    /// starts a Session.
    #[test]
    fn every_documented_omp_subcommand_is_not_recognized() {
        for command in [
            "__complete",
            "anonymize",
            "auth",
            "bash",
            "debug",
            "img",
            "mv",
            "plugins",
            "q",
            "secrets",
            "session",
            "sh",
            "size-bench",
            "skills",
            "web-search",
            "wm-bench",
            "wt",
            "zsh",
            "acp",
            "agents",
            "auth-broker",
            "auth-gateway",
            "bench",
            "browser-relay",
            "cleanse",
            "clip",
            "collab",
            "commit",
            "completions",
            "compress",
            "config",
            "dry-balance",
            "find",
            "gallery",
            "gc",
            "git",
            "grep",
            "grievances",
            "if-bench",
            "images",
            "install",
            "join",
            "login",
            "models",
            "play",
            "plugin",
            "predict",
            "ps",
            "read",
            "render",
            "say",
            "search",
            "setup",
            "share",
            "shell",
            "skill",
            "ssh",
            "stats",
            "stream",
            "tiny-models",
            "token",
            "toks",
            "ttsr",
            "update",
            "usage",
            "worktree",
        ] {
            let args = format!("omp {command}");
            assert_eq!(
                recognize_agent_process(&omp_row(&args)),
                None,
                "{args:?} is an omp subcommand, not a Session"
            );
        }
        for interactive in [
            "omp",
            "omp fix the failing test",
            "omp --resume 1111",
            "omp launch fix the failing test",
            "omp --restore /s/2026-12-06T10-00-00-000Z_019bf48a-0593-72b1-867d-b3cf18bdbd00.jsonl",
        ] {
            assert_eq!(
                recognize_agent_process(&omp_row(interactive)),
                Some(HarnessKind::Omp),
                "{interactive:?} is an interactive omp"
            );
        }
    }

    /// The subcommand is the first argument AFTER the omp executable, wherever the executable's
    /// path splits into tokens (Arc 13 QA-OMP-SPACED-PATH-EXCLUSION).
    #[test]
    fn a_subcommand_after_a_spaced_omp_path_is_not_recognized() {
        assert_eq!(
            recognize_agent_process(&omp_row("/tmp/Application Support/omp git")),
            None
        );
        assert_eq!(
            recognize_agent_process(&omp_row("/tmp/Application Support/omp")),
            Some(HarnessKind::Omp),
            "the interactive omp at a spaced path is still recognised"
        );
    }

    /// The broker row as both of `ps`'s parsers split it — the width-inferring one and the one
    /// reading the exact-`ucomm` side listing; their own tests pin these two columns — is not an
    /// interactive omp Session.
    #[test]
    fn the_broker_row_is_not_recognized() {
        let broker = observation(
            "omp daemon brok",
            "/home/u/.local/bin/omp __omp_worker_daemon_broker",
        );
        assert_eq!(
            recognize_agent_process(&broker),
            None,
            "a broker process is not an interactive omp Session"
        );
    }

    // ---- R-G23: is_excluded_process / OR-fallback -------------------------------------------

    /// `is_excluded_process` is true for each negative marker.
    #[test]
    fn excluded_markers_are_detected() {
        assert!(is_excluded_process("omp -p"));
        assert!(is_excluded_process("omp --print"));
        assert!(is_excluded_process("omp --mode rpc"));
        assert!(is_excluded_process("omp --no-session"));
        assert!(is_excluded_process("omp __omp_worker_daemon_broker"));
        assert!(is_excluded_process("omp git"));
        assert!(is_excluded_process("omp ps"));
        assert!(is_excluded_process("omp serve"));
    }

    /// `is_excluded_process` is false for an interactive omp invocation.
    #[test]
    fn interactive_invocations_are_not_excluded() {
        assert!(!is_excluded_process("omp"));
        assert!(!is_excluded_process("omp --resume abc"));
        assert!(!is_excluded_process("omp -r abc"));
    }

    /// `is_excluded_process` is false for a non-omp process even with omp-like args.
    #[test]
    fn non_omp_processes_are_never_excluded() {
        assert!(!is_excluded_process("claude -p"));
        assert!(!is_excluded_process("opencode --mode rpc"));
    }

    /// A mis-split broker row (spaced ucomm) is excluded via the `__omp_worker_` marker.
    #[test]
    fn mis_split_broker_args_are_excluded() {
        assert!(is_excluded_process(
            "daemon brok /home/u/.local/bin/omp __omp_worker_daemon_broker"
        ));
    }

    /// A mis-split row with a TUI subcommand token is excluded when omp appears in args.
    #[test]
    fn mis_split_tui_subcommand_is_excluded() {
        assert!(is_excluded_process("ps /home/u/.local/bin/omp"));
    }
}

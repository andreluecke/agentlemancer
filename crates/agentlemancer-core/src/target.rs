//! **Card-or-costless**: whether a pane may be taken as a cast's destination (`ADR-0017`).
//!
//! Spell-targeting reverses the arrival: instead of naming a Session and letting the arrival mode
//! decide where it lands, the user names the Session *and then points at a pane*. The arrival
//! takes that pane's own spot and the pane's occupant is **Banished** — alive, still working, out
//! of sight (CONTEXT.md "Banish").
//!
//! Banishing is only harmless when there is a way back. A Card *is* a way back: a Session with a
//! Card in the sidebar wears the `shadowrealm` badge the moment its pane is parked, and the
//! come-here gesture brings it out again. A bare idle shell needs no way back, because there is
//! nothing in it to lose. **Everything else has neither**, and taking it would hide something the
//! user has no handle on — an editor with unsaved work, a `psql` session mid-transaction, an agent
//! whose Session was never Raised. So this module answers one question:
//!
//! > May this pane be taken, and if not, what is in it?
//!
//! # Why it lives here
//!
//! **Pure Core, Imperative Shell** (`docs/PRINCIPLES.md`). The answer is a total function of facts
//! the shell already gathers every tick — [`crate::ports::PaneObservation`] and the process table,
//! joined into [`TargetFacts`] at the one site that already joins them. Nothing here reads a
//! process table, a clock, or a terminal, and nothing here may ever acquire one. The **Spells**
//! initiative inherits this rule verbatim, which is the second reason it is a
//! module of its own rather than a private helper of the Finder's.
//!
//! # Why it is not in `plan`
//!
//! Every [`Intent`](crate::plan::Intent) is a decision `plan` makes about a **Card**; this is a
//! fact about a **pane**, which usually has no Session at all. That is the same boundary
//! `ADR-0005` drew for `KeyOutcome::DesignatePortal` and the same one `agentlemancer::execute`'s own
//! `disqualification` sits on: a pure function about a pane, called by the caller that has the
//! pane, never routed through `plan`.
//!
//! # The failure direction, stated once
//!
//! Every absence refuses. An unreadable process table, a pane nobody attributed anything to, a
//! shell this module has never heard of, a prompt helper it has never heard of — all of them are
//! [`Ineligible`], never [`Eligibility::Costless`]. The cost of a wrong refusal is a user picking
//! another pane; the cost of a wrong grant is a pane full of somebody's work parked in a workspace
//! they did not know exists.
//!
//! That direction is the module's only permitted one, and it is why [`PROMPT_HELPERS`] exists as a
//! *forgiveness* list rather than a grant: the one time this rule was measured against a real
//! machine (2026-08-15) it turned out to refuse **every** pane there, and the fix had to widen what
//! counts as idle without widening what counts as empty.

use crate::domain::{CardId, HarnessKind, PaneId};

/// Everything known about who lives in a pane a cast is aimed at, joined for one tick.
///
/// Built by the shell from this tick's [`PaneObservation`](crate::ports::PaneObservation)s, this
/// tick's process table, and this tick's `Derived` — the same three the Portal picker's own
/// occupant rows come from. Owned data at the seam: a `TargetFacts` outlives neither the tick it
/// was gathered in nor the decision it was gathered for, and both callers build it fresh.
///
/// **Every field is an honest absence when it is `None` or empty.** None of them decays into a
/// claim: no commands means "the process table said nothing about this pane", not "the pane is
/// empty".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetFacts {
    /// The pane this describes.
    pub pane: PaneId,
    /// The pane's own working directory, as the mux reported it — the folder a gone-folder
    /// Claude Code Session adopts when it is cast here (`ADR-0017`, "Gone-folder Resurrect").
    ///
    /// Read by `plan`, never by [`eligibility`]: where a Session opens is a different question
    /// from whether the pane may be taken.
    pub cwd: Option<std::path::PathBuf>,
    /// Every **distinct** process name the process table reported on this pane's tty, in its own
    /// order — the kernel's own accounting name (`zsh`, `nvim`, `psql`), truncated as the kernel
    /// truncates it.
    ///
    /// Distinct rather than every row, because a shell that forked itself is one program to a
    /// person. Empty means the process table named nothing for this pane — no tty, an unreadable
    /// table, or a pane the shell never joined — and that is a refusal, not an empty pane.
    pub commands: Vec<String>,
    /// The Harness the shell attributed to this pane, when exactly one process on its tty was
    /// attributed to one — the same "exactly one distinct value, or nothing" discipline
    /// `PaneOccupant::harness` already keeps.
    pub harness: Option<HarnessKind>,
    /// The **Raised** Card whose verified pane this is, this tick.
    ///
    /// `None` covers three different facts on purpose, all of which refuse together: no Card owns
    /// this pane, the Card that does is **Buried**, or the pane was never verified. Raised is the
    /// load-bearing clause — a buried Session's Card is not on screen, so it is not a way back.
    pub raised_card: Option<CardId>,
}

/// The answer: may this pane be taken, and on what grounds.
///
/// Three arms, and the two that grant are named for *why* they grant rather than for what they
/// permit — a refusal that has to be re-derived from a `bool` is a rule with no author.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Eligibility {
    /// A tracked, **Raised** Session lives here. Its Card is the way back: the moment its pane is
    /// Banished the Card wears the `shadowrealm` badge, and the come-here gesture brings it out.
    CardIsTheWayBack {
        /// The Session whose Card will carry the badge.
        card: CardId,
    },
    /// A bare idle shell, and nothing else. There is nothing here to lose, so taking it costs
    /// nothing — the *costless* half of Card-or-costless.
    Costless {
        /// The shell's own name, as the process table reported it.
        shell: String,
    },
    /// Something else lives here, and taking it would hide it with no way back.
    Refused(Ineligible),
}

/// Why a pane may not be taken — each arm carrying exactly what a refusal must name.
///
/// The refusal names the program, because "that pane is not eligible" tells a user nothing they
/// can act on and "that pane is running `psql`" tells them everything (`docs/PRINCIPLES.md`,
/// Errors Are Written for Agents).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ineligible {
    /// One program that is not a shell — an editor, a database client, a build.
    Program {
        /// Its name, as the process table reported it.
        command: String,
    },
    /// A shell with something running in it — or, with no shell on the tty at all, several
    /// programs sharing one.
    ///
    /// **Which one is in the foreground is not known and is not guessed.** agentlemancer reads the set
    /// of processes sharing a tty, never the tty's foreground process group, so the honest claim is
    /// "these are running here" — plural, and never a pick.
    ///
    /// What it carries is **the jobs**: the programs that are neither a shell nor one of the
    /// [`PROMPT_HELPERS`] (amended by B1 — see [`eligibility`]'s own "What `Busy` names"). A shell
    /// is never what a Banish would hide, and neither is the prompt's own daemon, so naming them
    /// spent the refusal's words on what the user does not need to hear. With no shell on the tty
    /// the distinction does not arise and every command is carried.
    Busy {
        /// The jobs, in the process table's own order. Never empty: an empty list would be a
        /// `Costless` pane wearing a refusal.
        commands: Vec<String>,
    },
    /// An agent's Harness runs here, but no **Raised** Session claims this pane — it was never
    /// Raised, or the user Buried it. Banishing it would put a running agent out of sight with no
    /// Card to bring it back.
    UnraisedSession {
        /// Which Harness, so the refusal can name it.
        harness: HarnessKind,
    },
    /// Nothing at all was attributed to this pane.
    ///
    /// Covers a pane with no tty, an unreadable process table, and a pane the process table simply
    /// did not mention — identically, because all three are "we do not know what is in there" and
    /// none of them is evidence that it is empty.
    Unattributable,
}

/// The shells a pane may hold and still be **costless**.
///
/// A closed list, and deliberately: this is the one rule in the module that *grants*, so it is
/// spelled out rather than inferred. A shell missing from it is refused **by name**, which the
/// user can read and act on in one keystroke — the failure direction the module doc promises.
///
/// Matched against [`TargetFacts::commands`], which carries the kernel's own truncated accounting
/// name, so every entry here is short enough to survive that truncation (16 bytes on macOS, 15 on
/// Linux).
pub const SHELLS: &[&str] = &[
    "sh", "bash", "zsh", "fish", "dash", "ksh", "mksh", "tcsh", "csh", "ash", "nu", "elvish",
    "xonsh",
];

/// Whether `command` is one of the [`SHELLS`].
///
/// ASCII case-insensitive and leading-`-`-tolerant: a **login** shell is reported by many systems
/// as `-zsh`, which is the same program wearing the kernel's own marker, and refusing it would
/// refuse exactly the panes a person opens by hand. Nothing else is normalized — a path is not a
/// command name, and stripping directories here would let `/opt/evil/sh` read as a shell.
///
/// Total: the empty string is not a shell.
#[must_use]
pub fn is_shell(command: &str) -> bool {
    SHELLS
        .iter()
        .any(|shell| shell.eq_ignore_ascii_case(marker_stripped(command)))
}

/// The programs a **prompt** puts on a shell's tty and keeps there — matched as **prefixes**, and
/// forgiven only on a pane that already holds a shell.
///
/// # Why this exists at all (measured, 2026-08-15)
///
/// The first draft of [`eligibility`] read "exactly one command, and it is a shell" as *costless*.
/// On the author's own machine that predicate **never fires**: every `WezTerm` tty carries
/// `4× zsh` plus `gitstatusd-darwi` (powerlevel10k's git daemon, truncated by the kernel's own
/// 16-byte accounting name), so every idle shell pane was refused as `Busy` — naming a daemon the
/// user never started, on every pane, forever. A gate whose granting half cannot fire is not a
/// strict gate, it is a broken one.
///
/// # The narrowness, which is the whole safety argument
///
/// An entry here **never grants on its own**. It only stops a program from counting as a *job* on
/// a pane that already has a shell in it ([`eligibility`] step 3): a pane holding nothing but a
/// prompt helper is refused exactly as any other program is. So the worst a wrong entry can do is
/// let a cast take a shell pane that also had one of these running — and the one thing every entry
/// has in common is that it is *the prompt's*, not the user's.
///
/// The matching is by **prefix**, not exact name ([`is_prompt_helper`]), which bounds a wrong
/// *match* the same way: any program whose name happens to begin with an entry — `gitstatusd-evil`
/// — is forgiven, but only on a pane that also holds a shell. Forgiveness still only removes a name
/// from the jobs list; it never grants on its own, and the pane it wrongly waved through is
/// recoverable via `gentle shadowrealm release` like any other Banish. Prefix matching is not a choice
/// this module made — it is forced by the kernel's own sixteen-byte `ucomm` truncation, which is
/// the reason `PROMPT_HELPERS` has to be matched as a prefix at all.
///
/// # The failure direction, and it is refusal
///
/// A prompt helper this list does not name is refused **by name** — "pane 5 is running
/// `some-daemon`, so it is not an idle shell". That is honest, it teaches, and the remedy is one
/// keystroke (point at another pane). Growing the list is a measurement, not a guess: each entry
/// below records how it earned its place.
pub const PROMPT_HELPERS: &[&str] = &[
    // Measured 2026-08-15 on the author's machine: present on **every** tty, beside four `zsh`
    // processes, on idle panes. powerlevel10k's own git daemon.
    "gitstatusd",
    // Reasoned, not measured: a prompt renderer that runs per-prompt and exits, so a listing can
    // catch it mid-render. Nobody runs it as a foreground job. Named here rather than left to bite
    // the next user the way `gitstatusd` bit this one.
    "starship",
];

/// Whether `command` is one of the [`PROMPT_HELPERS`].
///
/// **Prefix**, ASCII case-insensitive, marker-stripped — because the kernel truncates: the measured
/// value is `gitstatusd-darwi`, which is `gitstatusd-darwin-arm64` cut at sixteen bytes. Matching
/// the whole name would have missed the very process this list was written for.
///
/// # Total, and it had to be made so
///
/// The first version sliced `stripped[..helper.len()]`, which **panics** on any command name whose
/// byte at that index is not a character boundary — `is_prompt_helper("日本語アプリケーション")`
/// took the process down. A command name is other programs' output: it comes off `ps`, lossily
/// decoded, and `docs/PRINCIPLES.md` is explicit that other programs' files and output are *input*
/// and that library code never panics on input.
///
/// The comparison is therefore over **bytes**, not a string slice. Every entry of
/// [`PROMPT_HELPERS`] is ASCII, so the byte-prefix comparison never panics regardless of where a
/// multibyte character's bytes fall — and a multibyte name **matches** iff its own leading bytes
/// match an entry, exactly as `gitstatusdは` does below: it is not "refused because it is
/// multibyte", it is judged by the same byte-prefix rule as any other name.
///
/// The empty string is not a prompt helper, and neither is a bare `-`.
#[must_use]
pub fn is_prompt_helper(command: &str) -> bool {
    let stripped = marker_stripped(command).as_bytes();
    if stripped.is_empty() {
        return false;
    }
    PROMPT_HELPERS.iter().any(|helper| {
        let helper = helper.as_bytes();
        stripped.len() >= helper.len() && stripped[..helper.len()].eq_ignore_ascii_case(helper)
    })
}

/// One command name with the kernel's own login-shell marker taken off — at most one leading `-`.
///
/// Shared by [`is_shell`] and [`is_prompt_helper`] so the two can never disagree about what a
/// command name *is*. Deliberately not a path split: stripping directories would let
/// `/opt/evil/sh` read as a shell.
fn marker_stripped(command: &str) -> &str {
    command.strip_prefix('-').unwrap_or(command)
}

/// **The rule**: whether the pane `facts` describes may be taken as a cast's destination.
///
/// Pure, total, and deterministic. Never panics on any input, including an empty
/// [`TargetFacts::commands`] and a `commands` list holding empty strings.
///
/// # The decision, in order, and the order is the rule
///
/// 1. **A Raised Card owns this pane** ⇒ [`Eligibility::CardIsTheWayBack`]. Checked *first*, and
///    that precedence is load-bearing: a Raised agent's pane also holds a recognized Harness and
///    would otherwise fall to `UnraisedSession`, which is the exact case this whole design exists
///    to permit.
/// 2. **A Harness was attributed** ⇒ [`Ineligible::UnraisedSession`]. An agent with no Card is the
///    one refusal a user is most likely to disagree with, and the remedy is one keystroke: Raise
///    it from the Finder, then cast.
/// 3. **A shell is on the tty** ([`is_shell`]) ⇒ look at what *else* is:
///    - nothing but shells and [`PROMPT_HELPERS`] ⇒ [`Eligibility::Costless`], carrying the first
///      shell verbatim (the `-` marker included, if the table reported one — what is named is what
///      was observed);
///    - anything else ⇒ [`Ineligible::Busy`], carrying **the jobs** — the programs that are
///      neither a shell nor a prompt helper, in the table's own order.
/// 4. **No shell, exactly one command** ⇒ [`Ineligible::Program`].
/// 5. **No shell, two or more commands** ⇒ [`Ineligible::Busy`], carrying every one of them.
/// 6. **No commands at all** ⇒ [`Ineligible::Unattributable`].
///
/// Steps 3–5 are reached only when no Harness was attributed, so a pane running an agent can never
/// be read as a shell with a job in it.
///
/// # How many shells is a shell pane
///
/// **Any number** (measured, 2026-08-15 — see [`PROMPT_HELPERS`]). A login `zsh` on a real machine
/// forks itself several times over, so "exactly one command, and it is a shell" was a predicate
/// that could not fire. What makes a pane costless is *the absence of a job*, never the count of
/// shells in it.
///
/// # What `Busy` names, and why it changed
///
/// It names **the jobs**, not everything on the tty. The first draft named everything, on the
/// honest ground that agentlemancer reads a tty's process set and never its foreground process group,
/// so it could not tell which one the user was looking at. That is still true — but a *shell* is
/// never the thing a Banish would hide, and neither is the prompt's own daemon, so listing them
/// spent the refusal's words on the two things the user does not need to hear. What a cast would
/// hide is exactly what is named. With no shell on the tty (step 5) the distinction does not
/// arise, and every command is named.
#[must_use]
pub fn eligibility(facts: &TargetFacts) -> Eligibility {
    if let Some(card) = &facts.raised_card {
        return Eligibility::CardIsTheWayBack { card: card.clone() };
    }
    if let Some(harness) = facts.harness {
        return Eligibility::Refused(Ineligible::UnraisedSession { harness });
    }
    let Some(shell) = facts
        .commands
        .iter()
        .find(|command| is_shell(command))
        .cloned()
    else {
        return match facts.commands.as_slice() {
            [] => Eligibility::Refused(Ineligible::Unattributable),
            [one] => Eligibility::Refused(Ineligible::Program {
                command: one.clone(),
            }),
            many => Eligibility::Refused(Ineligible::Busy {
                commands: many.to_vec(),
            }),
        };
    };
    let jobs: Vec<String> = facts
        .commands
        .iter()
        .filter(|command| !is_shell(command) && !is_prompt_helper(command))
        .cloned()
        .collect();
    if jobs.is_empty() {
        Eligibility::Costless { shell }
    } else {
        Eligibility::Refused(Ineligible::Busy { commands: jobs })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::SessionId;

    fn card(id: &str) -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(id.to_owned()),
        }
    }

    fn facts(commands: &[&str]) -> TargetFacts {
        TargetFacts {
            pane: PaneId::new(7),
            cwd: None,
            commands: commands.iter().map(|word| (*word).to_owned()).collect(),
            harness: None,
            raised_card: None,
        }
    }

    #[test]
    fn every_listed_shell_is_a_shell() {
        for shell in SHELLS {
            assert!(is_shell(shell), "{shell} is in SHELLS but is_shell said no");
        }
    }

    #[test]
    fn a_login_shell_wears_the_kernels_dash_and_is_still_a_shell() {
        assert!(is_shell("-zsh"));
        assert!(is_shell("-bash"));
    }

    #[test]
    fn shell_matching_is_ascii_case_insensitive() {
        assert!(is_shell("ZSH"));
        assert!(is_shell("-Bash"));
    }

    #[test]
    fn a_path_is_not_a_command_name_and_is_not_a_shell() {
        assert!(
            !is_shell("/bin/zsh"),
            "stripping directories here would let /opt/evil/sh read as a shell"
        );
    }

    #[test]
    fn nothing_and_a_bare_marker_are_not_shells() {
        assert!(!is_shell(""));
        assert!(!is_shell("-"));
    }

    #[test]
    fn an_editor_is_not_a_shell() {
        assert!(!is_shell("hx"));
        assert!(!is_shell("nvim"));
        assert!(!is_shell("psql"));
    }

    #[test]
    fn a_raised_cards_pane_is_the_one_pane_a_cast_may_always_take() {
        let mut facts = facts(&["claude"]);
        facts.harness = Some(HarnessKind::ClaudeCode);
        facts.raised_card = Some(card("s1"));
        assert_eq!(
            eligibility(&facts),
            Eligibility::CardIsTheWayBack { card: card("s1") },
            "a Raised Card is the way back, and that must outrank the Harness attribution \
             sitting on the very same pane"
        );
    }

    #[test]
    fn an_agent_with_no_raised_card_is_refused_naming_its_harness() {
        let mut facts = facts(&["opencode"]);
        facts.harness = Some(HarnessKind::Opencode);
        assert_eq!(
            eligibility(&facts),
            Eligibility::Refused(Ineligible::UnraisedSession {
                harness: HarnessKind::Opencode
            })
        );
    }

    #[test]
    fn a_buried_sessions_pane_is_refused_because_a_buried_card_is_not_a_way_back() {
        // `raised_card` is `None` for a buried Session by its own contract — the shell never fills
        // it — so this is the same shape as an untracked agent, and refuses for the same reason.
        let mut facts = facts(&["claude"]);
        facts.harness = Some(HarnessKind::ClaudeCode);
        facts.raised_card = None;
        assert_eq!(
            eligibility(&facts),
            Eligibility::Refused(Ineligible::UnraisedSession {
                harness: HarnessKind::ClaudeCode
            })
        );
    }

    #[test]
    fn a_bare_idle_shell_is_costless_and_names_what_was_observed() {
        assert_eq!(
            eligibility(&facts(&["-zsh"])),
            Eligibility::Costless {
                shell: "-zsh".to_owned()
            },
            "the shell is named verbatim: what is reported is what was observed"
        );
    }

    /// The shape **measured on the author's own machine, 2026-08-15**, on every idle `WezTerm`
    /// tty: a login `zsh` forked several times over, plus powerlevel10k's git daemon under the
    /// kernel's own truncated accounting name.
    ///
    /// This is the fixture the first draft of `eligibility` failed. It is written out rather than
    /// generated, because what makes it worth keeping is that it is a *record of what was there*.
    fn measured_p10k_pane() -> TargetFacts {
        facts(&["zsh", "zsh", "zsh", "zsh", "gitstatusd-darwi"])
    }

    #[test]
    fn the_shell_pane_measured_on_a_real_machine_is_costless() {
        // B1. Under "exactly one command, and it is a shell", this pane — and every other pane on
        // that machine — was refused as Busy, naming a daemon the user never started.
        assert_eq!(
            eligibility(&measured_p10k_pane()),
            Eligibility::Costless {
                shell: "zsh".to_owned()
            },
            "a gate whose granting half cannot fire is not a strict gate, it is a broken one"
        );
    }

    #[test]
    fn any_number_of_shell_processes_is_still_a_shell_pane() {
        for count in 1..=8 {
            let commands: Vec<&str> = std::iter::repeat_n("zsh", count).collect();
            assert!(
                matches!(eligibility(&facts(&commands)), Eligibility::Costless { .. }),
                "{count} shells is a shell pane; what makes a pane costless is the absence of a                  job, never the count of shells in it"
            );
        }
    }

    #[test]
    fn a_prompt_helper_beside_a_shell_is_forgiven_but_never_grants_on_its_own() {
        assert!(matches!(
            eligibility(&facts(&["zsh", "gitstatusd-darwi"])),
            Eligibility::Costless { .. }
        ));
        // The narrowness that is the whole safety argument: alone, it is an ordinary program.
        assert_eq!(
            eligibility(&facts(&["gitstatusd-darwi"])),
            Eligibility::Refused(Ineligible::Program {
                command: "gitstatusd-darwi".to_owned()
            }),
            "an entry in PROMPT_HELPERS may forgive, never grant"
        );
    }

    #[test]
    fn a_multibyte_command_name_is_refused_rather_than_panicking() {
        // D1. `stripped[..helper.len()]` panicked whenever that byte index was not a character
        // boundary — and a command name is other programs' output, lossily decoded off `ps`
        // (`docs/PRINCIPLES.md`: library code never panics on input).
        for name in [
            "日本語アプリケーション",
            "ｇitstatusd",
            "-日本語",
            "é",
            "\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}",
        ] {
            assert!(!is_prompt_helper(name), "{name} must be refused, not fatal");
            assert!(!is_shell(name));
        }
        // And the boundary the panic actually sat on: a name whose *bytes* begin with an entry
        // and then continue into a multibyte character. The prefix rule is what the kernel's
        // truncation forces, so this is a match — and the point is that answering it at all is
        // now possible.
        assert!(is_prompt_helper("gitstatusdは"));
    }

    #[test]
    fn a_multibyte_command_name_survives_the_whole_rule() {
        // The same input through `eligibility` itself, since that is the only caller production
        // has and the panic took a whole tick with it.
        assert_eq!(
            eligibility(&facts(&["日本語アプリケーション"])),
            Eligibility::Refused(Ineligible::Program {
                command: "日本語アプリケーション".to_owned()
            })
        );
        assert!(matches!(
            eligibility(&facts(&["zsh", "日本語アプリケーション"])),
            Eligibility::Refused(Ineligible::Busy { .. })
        ));
    }

    #[test]
    fn a_prompt_helper_is_matched_as_a_prefix_because_the_kernel_truncates() {
        // `gitstatusd-darwi` is `gitstatusd-darwin-arm64` cut at the kernel's sixteen bytes.
        // Matching the whole name would have missed the very process the list was written for.
        assert!(is_prompt_helper("gitstatusd-darwi"));
        assert!(is_prompt_helper("gitstatusd"));
        assert!(is_prompt_helper("gitstatusd-linux-x86_64"));
        assert!(
            !is_prompt_helper("gitstatus"),
            "a prefix of the entry is not the entry"
        );
        assert!(!is_prompt_helper(""));
        assert!(!is_prompt_helper("-"));
    }

    #[test]
    fn a_real_foreground_job_beside_a_p10k_shell_is_still_refused_naming_the_job() {
        for job in ["sleep", "vim", "ssh", "cat", "psql"] {
            let mut commands = vec!["zsh", "zsh", "gitstatusd-darwi"];
            commands.push(job);
            assert_eq!(
                eligibility(&facts(&commands)),
                Eligibility::Refused(Ineligible::Busy {
                    commands: vec![job.to_owned()]
                }),
                "the carve-out forgives the prompt's own daemon, never a job the user started"
            );
        }
    }

    #[test]
    fn a_busy_refusal_names_the_jobs_and_not_the_shells_around_them() {
        assert_eq!(
            eligibility(&facts(&["zsh", "psql", "zsh", "vim", "gitstatusd-darwi"])),
            Eligibility::Refused(Ineligible::Busy {
                commands: vec!["psql".to_owned(), "vim".to_owned()]
            }),
            "what a cast would hide is exactly what is named, in the table's own order"
        );
    }

    #[test]
    fn one_program_that_is_not_a_shell_is_refused_by_name() {
        assert_eq!(
            eligibility(&facts(&["hx"])),
            Eligibility::Refused(Ineligible::Program {
                command: "hx".to_owned()
            })
        );
    }

    #[test]
    fn a_shell_with_a_job_in_it_is_busy_and_names_the_job() {
        // Amended by B1: the first draft named *everything on the tty*, on the honest ground that
        // agentlemancer reads a process set and never a foreground process group. Still true — but a
        // shell is never what a Banish would hide, so listing it spent the refusal's words on the
        // one thing the user does not need to hear.
        assert_eq!(
            eligibility(&facts(&["zsh", "psql"])),
            Eligibility::Refused(Ineligible::Busy {
                commands: vec!["psql".to_owned()]
            })
        );
    }

    #[test]
    fn with_no_shell_on_the_tty_every_command_is_still_named() {
        // Step 5: the shell/job distinction does not arise, so nothing is filtered away.
        assert_eq!(
            eligibility(&facts(&["hx", "rg"])),
            Eligibility::Refused(Ineligible::Busy {
                commands: vec!["hx".to_owned(), "rg".to_owned()]
            })
        );
    }

    #[test]
    fn a_pane_nothing_was_attributed_to_is_refused_never_read_as_empty() {
        assert_eq!(
            eligibility(&facts(&[])),
            Eligibility::Refused(Ineligible::Unattributable),
            "an unreadable process table is not evidence that a pane is empty"
        );
    }

    #[test]
    fn the_harness_check_runs_before_the_command_check() {
        // A pane running an agent through a shell: two commands, one of them a shell. Without the
        // ordering rule this would read as `Busy`, which names the wrong fact — the reason it may
        // not be taken is the agent, not the shell.
        let mut facts = facts(&["zsh", "claude"]);
        facts.harness = Some(HarnessKind::ClaudeCode);
        assert_eq!(
            eligibility(&facts),
            Eligibility::Refused(Ineligible::UnraisedSession {
                harness: HarnessKind::ClaudeCode
            })
        );
    }
}

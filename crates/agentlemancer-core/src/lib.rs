//! Pure core of agentlemancer: the CONTEXT.md vocabulary as types, the port traits,
//! the order-tolerant event fold, `reconcile`, `plan`, and the [`lexicon`] — the one
//! two-column table every user-facing word is drawn from (`ADR-0015`).
//!
//! Zero I/O by construction — time enters only as `Timestamp` data stamped by the shell.
//! The workspace map: `docs/ARCHITECTURE.md`; the decision: `ADR-0003`.

pub mod calendar;
pub mod domain;
pub mod events_fold;
pub mod finder;
pub mod git_facts;
pub mod github;
pub mod landing;
pub mod ledger;
pub mod ledger_driver;
pub mod lexicon;
pub mod lineage;
pub mod options_end;
pub mod pane_identity;
pub mod plan;
pub mod ports;
pub mod preview;
pub mod prune;
pub mod raise;
pub mod reconcile;
pub mod rules;
pub mod screen;
pub mod short_name;
pub mod spell;
pub mod sweep;
pub mod target;
pub mod text;
pub mod tick_schedule;
pub mod worktree_create;
pub mod worktree_path;
pub mod worktree_remove;

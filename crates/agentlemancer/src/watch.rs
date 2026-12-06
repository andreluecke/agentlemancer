//! File watchers: hook events landing, and another instance writing `state.json`.
//!
//! Watchers are an *optimization on latency, never a source of truth*. Everything they report
//! is re-derived from disk by the next tick anyway (`docs/acceptance/persistence.feature`:
//! "Startup backfill reconstructs state from disk"), so a watcher that cannot be created, or
//! that dies mid-run, degrades the sidebar from "instant" to "within a second" and is surfaced
//! as a notice — it never stops agentlemancer and never leaves it showing something stale as if it
//! were fresh.
//!
//! Two directories, both non-recursive:
//!
//! - the **event root**, where the fire-and-forget reporter appends — one file per Session;
//! - the **data dir**, where `state.json` is replaced by an atomic rename (so the interesting
//!   event arrives on the *directory*, not on the file, which is why the file itself is not
//!   watched directly).
//!
//! (The `WezTerm` bridge's focus feed and its directory are retired, `ADR-0025`'s 2026-11-13 amendment.)
//!
//! Both exist by the time this runs: `Store::open` created the data dir and `EventLog::open`
//! created the event root. Watching a path that does not exist is an error rather than a wait,
//! and this module does not paper over it.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use notify::event::{AccessKind, AccessMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

use crate::poll::Wake;

/// The running watchers.
///
/// Holding this value is what keeps them alive — a dropped `notify` watcher stops watching. It
/// exposes nothing: everything it does arrives on the [`Wake`] channel.
pub struct Watchers {
    /// The single underlying watcher, watching both directories.
    _watcher: RecommendedWatcher,
}

/// Starts watching the event root and the data dir.
///
/// `state_path` is the file whose changes mean "another instance wrote tracking data"; its
/// parent is what is actually watched, because an atomic rename replaces the directory entry.
///
/// # Errors
///
/// `notify`'s own error when the platform watcher cannot be created or a directory cannot be
/// watched. The caller surfaces it as a notice and carries on with the ticker alone.
pub fn start(
    events_root: &Path,
    state_path: &Path,
    wake: Sender<Wake>,
) -> Result<Watchers, notify::Error> {
    let watched_events_root = events_root.to_path_buf();
    let watched_state_path = state_path.to_path_buf();
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<Event>| {
        let messages = match result {
            Ok(event) => classify(&event, &watched_events_root, &watched_state_path),
            // A watcher error is not a file change: report it rather than treating it as one,
            // so a broken watcher cannot masquerade as a quiet filesystem.
            Err(error) => ClassifiedWakes(vec![Wake::WatchFailed(error.to_string())]),
        };
        for message in messages.0 {
            // The loop is gone; there is nobody left to tell, and the watcher is about to be
            // dropped with it.
            let _ = wake.send(message);
        }
    })?;

    watcher.watch(events_root, RecursiveMode::NonRecursive)?;
    if let Some(data_dir) = state_path.parent() {
        // The event root lives inside the data dir, so this second watch is what catches
        // `state.json` — and only that, since neither watch recurses.
        watcher.watch(data_dir, RecursiveMode::NonRecursive)?;
    }

    Ok(Watchers { _watcher: watcher })
}

/// Every level wake a filesystem event is worth, each at most once.
///
/// Pure, so the mapping is testable without a filesystem. An event touching neither the event
/// root nor `state.json` is `None`: the data dir holds both, and waking the loop for a
/// temporary file that `Store::save` is about to rename away would be work for nothing.
///
/// A `notify` batch may span subjects, so classification is additive: events and state
/// changes both survive together rather than competing through a precedence rule.
#[derive(Debug)]
struct ClassifiedWakes(Vec<Wake>);

impl ClassifiedWakes {
    #[cfg(test)]
    fn contains(&self, wake: &Wake) -> bool {
        self.0.contains(wake)
    }
}

// Keeps the four pre-Arc-7 single-subject assertions source-identical while the return shape
// widens to all relevant level wakes. The mixed-batch assertion uses `contains` directly.
impl PartialEq<Option<Wake>> for ClassifiedWakes {
    fn eq(&self, other: &Option<Wake>) -> bool {
        match other {
            Some(wake) => self.0.len() == 1 && &self.0[0] == wake,
            None => self.0.is_empty(),
        }
    }
}

fn classify(event: &Event, events_root: &Path, state_path: &Path) -> ClassifiedWakes {
    if !may_change_bytes(event.kind) {
        return ClassifiedWakes(Vec::new());
    }
    let mut events = false;
    let mut state = false;
    for path in &event.paths {
        if path.parent() == Some(events_root) {
            events = true;
        }
        if path == state_path {
            state = true;
        }
    }
    let mut wakes = Vec::new();
    if events {
        wakes.push(Wake::Events);
    }
    if state {
        wakes.push(Wake::State);
    }
    ClassifiedWakes(wakes)
}

/// Whether an event can mean the watched bytes changed.
///
/// A read is not a change, and agentlemancer itself reads all three subjects on every pass: `notify`'s
/// inotify backend reports every open, so waking on one made each pass request the next and the
/// loop never idled (measured 2026-10-07: >100% CPU). A close after writing still counts — it is
/// how a writer that never appends announces it is done.
pub(crate) fn may_change_bytes(kind: EventKind) -> bool {
    match kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write))
        | EventKind::Any
        | EventKind::Create(_)
        | EventKind::Modify(_)
        | EventKind::Remove(_)
        | EventKind::Other => true,
        EventKind::Access(
            AccessKind::Any
            | AccessKind::Read
            | AccessKind::Open(_)
            | AccessKind::Close(
                AccessMode::Any | AccessMode::Execute | AccessMode::Read | AccessMode::Other,
            )
            | AccessKind::Other,
        ) => false,
    }
}

/// The paths this module watches, for a caller that wants to name them in a report.
///
/// Exists so a diagnostic ("watching …") cannot drift from what `start` actually watches.
#[must_use]
pub fn watched(events_root: &Path, state_path: &Path) -> Vec<PathBuf> {
    let mut paths = vec![events_root.to_path_buf()];
    if let Some(data_dir) = state_path.parent() {
        paths.push(data_dir.to_path_buf());
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::classify;
    use crate::poll::Wake;
    use notify::Event;
    use notify::event::{AccessKind, AccessMode, CreateKind, EventKind};
    use std::path::{Path, PathBuf};

    fn event(paths: &[&str]) -> Event {
        Event {
            kind: EventKind::Create(CreateKind::File),
            paths: paths.iter().map(PathBuf::from).collect(),
            attrs: notify::event::EventAttributes::new(),
        }
    }

    fn events_root() -> &'static Path {
        Path::new("/data/agentlemancer/events")
    }

    fn state_path() -> &'static Path {
        Path::new("/data/agentlemancer/state.json")
    }

    #[test]
    fn an_appended_event_file_wakes_the_loop_for_events() {
        assert_eq!(
            classify(
                &event(&["/data/agentlemancer/events/claude-code-s1.jsonl"]),
                events_root(),
                state_path()
            ),
            Some(Wake::Events)
        );
    }

    #[test]
    fn a_replaced_state_file_wakes_the_loop_for_state() {
        assert_eq!(
            classify(
                &event(&["/data/agentlemancer/state.json"]),
                events_root(),
                state_path()
            ),
            Some(Wake::State)
        );
    }

    #[test]
    fn the_temporary_file_a_save_renames_away_wakes_nothing() {
        // `Store::save` writes a temp file next to `state.json` and renames it. Waking for the
        // temp file would double every save's work for no new information.
        assert_eq!(
            classify(
                &event(&["/data/agentlemancer/state.json.tmp.1234"]),
                events_root(),
                state_path()
            ),
            None
        );
    }

    #[test]
    fn reading_a_watched_file_wakes_nothing() {
        // Every pass reads all three subjects, and `notify`'s inotify backend reports each open.
        // Were a read a wake, each pass would request the next and the loop would never idle
        // (measured 2026-10-07: >100% CPU, the main thread never blocked).
        for kind in [
            AccessKind::Open(AccessMode::Any),
            AccessKind::Close(AccessMode::Read),
        ] {
            let read = Event {
                kind: EventKind::Access(kind),
                ..event(&[
                    "/data/agentlemancer/state.json",
                    "/data/agentlemancer/events/claude-code-s1.jsonl",
                ])
            };
            assert_eq!(
                classify(&read, events_root(), state_path()),
                None,
                "{kind:?}"
            );
        }
    }

    #[test]
    fn a_retired_feed_file_wakes_nothing() {
        // The bridge directory is no longer watched or classified: a v4 module that stays installed keeps appending
        // to `bridge/focus.jsonl` and the cockpit must neither wake for it nor read it (OP-12).
        assert_eq!(
            classify(
                &event(&["/data/agentlemancer/bridge/focus.jsonl"]),
                events_root(),
                state_path(),
            ),
            None
        );
    }

    #[test]
    fn a_batch_touching_both_is_classified_deterministically() {
        let wakes = classify(
            &event(&[
                "/data/agentlemancer/state.json",
                "/data/agentlemancer/events/claude-code-s1.jsonl",
            ]),
            events_root(),
            state_path(),
        );
        assert!(wakes.contains(&Wake::Events), "events must wake");
        assert!(
            wakes.contains(&Wake::State),
            "state must wake in the same batch"
        );
    }

    #[test]
    fn a_nested_path_under_the_event_root_is_not_an_event_file() {
        // The event log holds one flat file per Session and never recurses, so anything deeper
        // is somebody else's; treating it as an event would wake the loop for nothing.
        assert_eq!(
            classify(
                &event(&["/data/agentlemancer/events/nested/deeper.jsonl"]),
                events_root(),
                state_path()
            ),
            None
        );
    }
}

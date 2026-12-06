//! Per-folder repository resolution cache for the worker's gather path (`ADR-0024`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use agentlemancer_core::tick_schedule::{ElapsedMillis, REPO_CACHE_TTL_MILLIS};

use crate::repo_probe::{RepoInfo, RepoProbe, RepoProbeError};

/// One folder's resolution as the probe gave it: an answer, or the refusal it made instead.
type Resolution = Result<Option<RepoInfo>, RepoProbeError>;

/// A per-folder cache of `RepoProbe::resolve` answers and **terminal** refusals.
///
/// Owned by the gather worker, which is also the only thread that reads or mutates this cache
/// (`observe_folders` and `resolve` share it). A successful answer and a terminal error (one
/// [`RepoProbeError::retriable`] says a retry answers the same) are inserted; a retriable error
/// never is. Every entry is forgotten the instant the complete Session-folder set changes (the
/// first observed set included, so an initially-empty set still counts as an observation) or the
/// UI thread's `RepoCacheInvalidator` advances the shared generation. Each entry records the
/// generation it was inserted under, and no entry is served unless that generation still equals
/// the shared counter right now. The age of a cached answer is measured in injected monotonic
/// elapsed time (`ADR-0024` D7); no wall clock is read here.
#[derive(Debug, Clone)]
pub struct RepoCache {
    probe: RepoProbe,
    entries: BTreeMap<PathBuf, (ElapsedMillis, u64, Resolution)>,
    folders: Option<BTreeSet<PathBuf>>,
    invalidation_generation: Arc<AtomicU64>,
    observed_invalidation_generation: u64,
}

/// A cheap synchronous handle that clears every worker-owned repository answer.
///
/// Probes remain on the gather worker. The UI thread holds only this handle so a worktree-removal
/// attempt can invalidate before reporting its outcome without waiting for the worker's current
/// subprocess. Every cache clone keeps independent provisional entries but shares this generation;
/// no entry from an older generation may be served or committed.
#[derive(Debug, Clone)]
pub struct RepoCacheInvalidator {
    generation: Arc<AtomicU64>,
}

impl RepoCache {
    /// Constructs an empty cache around the production probe.
    #[must_use]
    pub fn new(probe: RepoProbe) -> Self {
        Self {
            probe,
            entries: BTreeMap::new(),
            folders: None,
            invalidation_generation: Arc::new(AtomicU64::new(0)),
            observed_invalidation_generation: 0,
        }
    }

    /// Clears the whole cache immediately when the complete Session-folder set changes.
    pub fn observe_folders(&mut self, folders: &BTreeSet<PathBuf>) {
        if self.folders.as_ref() != Some(folders) {
            // Never a partial clear: a sibling folder's answer is stale for the same reason its
            // neighbour's is, and a folder set this cache has never seen — the first observation
            // included — forces every entry to re-probe. Runs on the same thread that owns the
            // entry map, so no generation bump is needed here — the atomic is only ever advanced
            // by `RepoCacheInvalidator`.
            self.entries.clear();
            self.folders = Some(folders.clone());
        }
    }

    /// Resolves one folder, serving an answer or terminal refusal younger than the fixed TTL.
    ///
    /// An entry is served only when all three hold at once: it exists, it is younger than
    /// [`REPO_CACHE_TTL_MILLIS`] against `now`, and it was inserted under the generation the
    /// shared counter still holds right now — an invalidation that raced an in-flight probe is
    /// therefore never rescued by an entry the probe completed afterward. The per-entry
    /// generation is the binding check; the observed-generation fast path below only clears
    /// the whole body in advance of it.
    ///
    /// # Errors
    ///
    /// Returns the production probe's typed error. A terminal error is cached exactly like an
    /// answer: git already spoke, and asking again inside the TTL would spawn a process every
    /// gather to hear the same refusal (measured 2026-10-15: five broken worktree links cost
    /// six `git` calls a second). A retriable error (`Unavailable`, `Timeout`) is never
    /// cached and is retried on the next gather, so a transient failure never ages into a
    /// freshness bound.
    pub fn resolve(
        &mut self,
        folder: &Path,
        now: ElapsedMillis,
    ) -> Result<Option<RepoInfo>, RepoProbeError> {
        let generation = self.invalidation_generation.load(Ordering::SeqCst);
        if self.observed_invalidation_generation != generation {
            // The UI thread invalidated while we were not looking: every entry this cache holds is
            // disqualified regardless of its own age. Clear the whole body and adopt the current
            // generation before reading or probing anything, so no stale answer is ever served.
            self.entries.clear();
            self.observed_invalidation_generation = generation;
        }
        if let Some((inserted_at, inserted_generation, answer)) = self.entries.get(folder) {
            let age = now.as_u64().saturating_sub(inserted_at.as_u64());
            if *inserted_generation == generation && age < REPO_CACHE_TTL_MILLIS {
                return answer.clone();
            }
        }
        let answer = self.probe.resolve(folder);
        let generation_after = self.invalidation_generation.load(Ordering::SeqCst);
        if generation_after == generation {
            // The generation did not move while the subprocess was out: the answer is from this
            // instant and may be cached. If it did move, the invalidation raced us and must win —
            // nothing from the pre-invalidation world is committed.
            if cacheable(&answer) {
                self.entries
                    .insert(folder.to_path_buf(), (now, generation, answer.clone()));
            }
        }
        answer
    }

    /// The shared invalidation generation as it stands now: the worktree refs lane keys its own
    /// cache by it, so a worktree-removal attempt invalidates both caches at once (`ADR-0032`).
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.invalidation_generation.load(Ordering::SeqCst)
    }

    /// Returns the UI thread's clear-only handle; it cannot resolve or inspect cached answers.
    #[must_use]
    pub fn invalidator(&self) -> RepoCacheInvalidator {
        RepoCacheInvalidator {
            generation: Arc::clone(&self.invalidation_generation),
        }
    }
}

/// Whether `answer` may be cached: an answer or a terminal error, never a retriable one.
///
/// [`RepoProbeError::retriable`] is the one classification; this cache asks it rather than
/// keeping a second list of variants.
fn cacheable(answer: &Resolution) -> bool {
    match answer {
        Ok(_) => true,
        Err(error) => !error.retriable(),
    }
}

impl RepoCacheInvalidator {
    /// Invalidates the whole cache synchronously by advancing the insertion guard.
    ///
    /// Called after every worktree write attempt — a removal, and since `ADR-0044` a creation —
    /// whatever its result; the name is the removal's, kept for its callers.
    ///
    /// This operation never runs `git` and never waits for an in-flight probe. Every cache clone
    /// must clear its private entries before its next read, and the generation guard prevents a
    /// probe already in flight from inserting its pre-invalidation answer afterward.
    pub fn invalidate_after_worktree_remove_attempt(&self) {
        // Advancing the shared counter is the whole job: `RepoCache::resolve` detects the move on
        // its next call and clears its whole entry map before reading, and the probe that started
        // before this call re-reads the generation after probing and refuses to insert. A plain
        // counter can also never tie with itself, which is exactly why D3 chose it over a clock.
        self.generation.fetch_add(1, Ordering::SeqCst);
    }
}

//! Rule Mw — omp's context window by full provider/model (ADR-0049): the custom models
//! file (`<agent_dir>/models.yml`, read with `yaml-rust2`) over the model cache database
//! (`<agent_dir>/models.db`, `model_cache`, read-only SQLite).
//!
//! A custom file that cannot be read or parsed makes the window unknown and the cache is **not**
//! consulted: the file could have overridden it. Nothing here writes; SQLite's `-shm` coordination
//! file is the one permitted side effect (ADR-0049).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use agentlemancer_core::ledger::{
    Fact, FactSource, Reason, Sourced, Tokens, WindowMiss, WindowNote,
};
use rusqlite::{Connection, OpenFlags, params, types::ValueRef};
use serde_json::Value;
use yaml_rust2::{Yaml, YamlLoader};

use super::OmpLedgerRoots;
use crate::ledger_jsonl::{
    RealFs, SourceError, SourceFs as _, SourceMeta, read_chunk, stat_regular,
};

/// The custom models file under the agent dir.
pub const MODELS_FILE_NAME: &str = "models.yml";
/// The model cache database under the agent dir.
pub const MODEL_CACHE_FILE_NAME: &str = "models.db";
/// The one query of the model cache (bound, prepared, read-only): the provider's own rows (one per
/// omp build since omp 19, keyed by `materialization_policy`) and its legacy versioned rows
/// (`<provider>:<version>`), newest first. The newest row that lists the model decides (ADR-0049,
/// amended 2026-12-06).
pub const MODEL_CACHE_QUERY: &str = "SELECT provider_id, length(models), models, updated_at \
     FROM model_cache WHERE provider_id = ?1 OR substr(provider_id, 1, length(?1) + 1) = ?1 || ':' \
     ORDER BY updated_at DESC, provider_id";
/// The largest custom models file read (larger: `window unavailable`, unreadable).
pub const MAX_MODELS_FILE_BYTES: u64 = 1024 * 1024;
/// The largest `models` cell parsed (larger: unreadable).
pub const MAX_MODEL_CACHE_ROW_BYTES: u64 = 16 * 1024 * 1024;

/// How many `(provider, model)` outcomes the memo holds before it starts over.
const MEMO_CAPACITY: usize = 64;

/// Rule Mw's outcome for one model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowOutcome {
    /// The window fact and where it came from.
    pub window: Sourced<Tokens>,
    /// Why there is none.
    pub miss: Option<WindowMiss>,
    /// What the lookup saw beside the window it used (`gentle doctor`'s note).
    pub note: Option<WindowNote>,
}

impl WindowOutcome {
    fn found(tokens: u64, source: FactSource, note: Option<WindowNote>) -> Self {
        Self {
            window: Sourced::new(Fact::Exact(Tokens::new(tokens)), source),
            miss: None,
            note,
        }
    }

    fn missed(miss: WindowMiss, source: FactSource) -> Self {
        Self {
            window: Sourced::new(Fact::Unknown(Reason::WindowUnavailable), source),
            miss: Some(miss),
            note: None,
        }
    }

    /// No model is known to look up.
    #[must_use]
    pub fn no_model() -> Self {
        Self::missed(WindowMiss::NoModel, FactSource::OmpModelCache)
    }
}

/// Identities (`stat` only) of the three files an outcome depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Identities([Option<SourceMeta>; 3]);

/// Outcomes memoized by `(provider, model)`, valid while the files' identities are unchanged.
#[derive(Debug, Default)]
pub struct WindowMemo {
    held: BTreeMap<(String, String), (Identities, WindowOutcome)>,
}

impl WindowMemo {
    /// Rule Mw for `(provider, model)`: the memoized outcome while `models.yml`, `models.db` and
    /// `models.db-wal` are unchanged, else a fresh lookup.
    pub fn lookup(&mut self, roots: &OmpLedgerRoots, provider: &str, model: &str) -> WindowOutcome {
        let identities = identities(roots);
        let key = (provider.to_owned(), model.to_owned());
        if let Some((held, outcome)) = self.held.get(&key)
            && *held == identities
        {
            return outcome.clone();
        }
        let (outcome, transient) = compute(roots, provider, model);
        if transient {
            // The database was busy at this moment: the answer stands for this read only, and the
            // next lookup asks again whatever the files' identities say.
            self.held.remove(&key);
            return outcome;
        }
        if self.held.len() >= MEMO_CAPACITY {
            self.held.clear();
        }
        self.held.insert(key, (identities, outcome.clone()));
        outcome
    }
}

fn models_path(roots: &OmpLedgerRoots) -> PathBuf {
    roots.agent_dir.join(MODELS_FILE_NAME)
}

fn cache_path(roots: &OmpLedgerRoots) -> PathBuf {
    roots.agent_dir.join(MODEL_CACHE_FILE_NAME)
}

fn identities(roots: &OmpLedgerRoots) -> Identities {
    let cache = cache_path(roots);
    let wal = with_suffix(&cache, "-wal");
    Identities([
        RealFs.metadata(&models_path(roots)).ok(),
        RealFs.metadata(&cache).ok(),
        RealFs.metadata(&wal).ok(),
    ])
}

/// `path` with `suffix` appended to its file name.
pub(super) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn label(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// What the custom models file said.
enum Custom {
    /// No custom window for this model: consult the cache.
    Pass,
    /// A custom window.
    Window(u64),
}

fn compute(roots: &OmpLedgerRoots, provider: &str, model: &str) -> (WindowOutcome, bool) {
    match custom(&models_path(roots), provider, model) {
        Ok(Custom::Window(tokens)) => {
            return (
                WindowOutcome::found(tokens, FactSource::OmpModelsFile, None),
                false,
            );
        }
        Ok(Custom::Pass) => {}
        Err(miss) => {
            return (
                WindowOutcome::missed(miss, FactSource::OmpModelsFile),
                false,
            );
        }
    }
    match cache(&cache_path(roots), provider, model) {
        Ok((tokens, older)) => (
            WindowOutcome::found(
                tokens,
                FactSource::OmpModelCache,
                (older > 0).then_some(WindowNote::OlderCacheRowsDiffer { rows: older }),
            ),
            false,
        ),
        Err(failure) => (
            WindowOutcome::missed(failure.miss, FactSource::OmpModelCache),
            failure.transient,
        ),
    }
}

/// Step 1: the custom models file.
fn custom(path: &Path, provider: &str, model: &str) -> Result<Custom, WindowMiss> {
    let unreadable = || WindowMiss::ConfigUnreadable(label(path));
    let malformed = || WindowMiss::ConfigMalformed(label(path));
    let meta = match stat_regular(&RealFs, path) {
        Ok(meta) => meta,
        Err(SourceError::Absent) => return Ok(Custom::Pass),
        Err(SourceError::NotAFile | SourceError::Unreadable { .. }) => return Err(unreadable()),
    };
    if meta.len > MAX_MODELS_FILE_BYTES {
        return Err(unreadable());
    }
    let content = read_chunk(&RealFs, path, &meta, 0, meta.len).map_err(|_| unreadable())?;
    if content.len() as u64 != meta.len {
        return Err(unreadable());
    }
    let text = String::from_utf8(content).map_err(|_| malformed())?;
    let mut documents = YamlLoader::load_from_str(&text).map_err(|_| malformed())?;
    let (Some(root), 0) = (documents.pop(), documents.len()) else {
        return Err(malformed());
    };
    let Yaml::Hash(root) = root else {
        return Err(malformed());
    };
    let key = |name: &str| Yaml::String(name.to_owned());
    let Some(providers) = root.get(&key("providers")) else {
        return Ok(Custom::Pass);
    };
    let Yaml::Hash(providers) = providers else {
        return Err(malformed());
    };
    let Some(entry) = providers.get(&key(provider)) else {
        return Ok(Custom::Pass);
    };
    let Yaml::Hash(entry) = entry else {
        return Err(malformed());
    };
    let Some(models) = entry.get(&key("models")) else {
        return Ok(Custom::Pass);
    };
    let Yaml::Array(models) = models else {
        return Err(malformed());
    };
    let mut windows: Vec<u64> = Vec::new();
    for candidate in models {
        let Yaml::Hash(candidate) = candidate else {
            continue;
        };
        if candidate.get(&key("id")) != Some(&Yaml::String(model.to_owned())) {
            continue;
        }
        match candidate.get(&key("contextWindow")) {
            None | Some(Yaml::Null) => {}
            Some(Yaml::Integer(n)) if *n > 0 => {
                windows.push(u64::try_from(*n).map_err(|_| malformed())?);
            }
            Some(_) => return Err(malformed()),
        }
    }
    match windows.split_first() {
        None => Ok(Custom::Pass),
        Some((first, rest)) if rest.iter().all(|w| w == first) => Ok(Custom::Window(*first)),
        Some(_) => Err(malformed()),
    }
}

/// A cache lookup that missed: why, and whether the miss is only the database being busy at this
/// moment (`SQLITE_BUSY` / `SQLITE_LOCKED`) — a transient miss is answered but never memoized.
struct CacheFailure {
    miss: WindowMiss,
    transient: bool,
}

impl From<WindowMiss> for CacheFailure {
    fn from(miss: WindowMiss) -> Self {
        Self {
            miss,
            transient: false,
        }
    }
}

/// How a SQLite failure reads: by primary code, never by message.
fn cache_error(error: &rusqlite::Error, preparing: bool, path: &Path) -> CacheFailure {
    use rusqlite::ErrorCode as Code;
    let transient = matches!(
        error,
        rusqlite::Error::SqliteFailure(failure, _)
            if matches!(failure.code, Code::DatabaseBusy | Code::DatabaseLocked)
    );
    let miss = match error {
        rusqlite::Error::SqliteFailure(failure, _) => match failure.code {
            Code::DatabaseCorrupt | Code::NotADatabase => WindowMiss::CatalogMalformed(label(path)),
            Code::DatabaseBusy
            | Code::DatabaseLocked
            | Code::CannotOpen
            | Code::SystemIoFailure
            | Code::PermissionDenied
            | Code::AuthorizationForStatementDenied
            | Code::ReadOnly
            | Code::OutOfMemory
            | Code::FileLockingProtocolFailed => WindowMiss::CatalogUnreadable(label(path)),
            _ if preparing => WindowMiss::CatalogMalformed(label(path)),
            _ => WindowMiss::CatalogUnreadable(label(path)),
        },
        _ => WindowMiss::CatalogMalformed(label(path)),
    };
    CacheFailure { miss, transient }
}

/// What one model-cache row says about the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowSays {
    /// The row does not list the model.
    Silent,
    /// The row's entries for the model give this one window.
    Window(u64),
    /// The row's entries for the model give more than one window.
    Disagrees,
    /// The row's `models` cell is over its bound.
    Unreadable,
    /// The row is not what omp writes: not a JSON array of objects, or a window that is no
    /// positive token count.
    Malformed,
}

/// What `row` (one result of [`MODEL_CACHE_QUERY`]) says about `provider`'s `model`.
fn row_says(row: &rusqlite::Row<'_>, provider: &str, model: &str) -> RowSays {
    let Ok(length) = row.get::<_, i64>(1) else {
        return RowSays::Malformed;
    };
    if u64::try_from(length).map_or(true, |len| len > MAX_MODEL_CACHE_ROW_BYTES) {
        return RowSays::Unreadable;
    }
    let parsed: Result<Value, _> = match row.get_ref(2) {
        Ok(ValueRef::Text(text)) => serde_json::from_slice(text),
        Ok(ValueRef::Blob(blob)) => serde_json::from_slice(blob),
        _ => return RowSays::Malformed,
    };
    let Ok(Value::Array(models)) = parsed else {
        return RowSays::Malformed;
    };
    let mut says = RowSays::Silent;
    for candidate in &models {
        let Value::Object(candidate) = candidate else {
            return RowSays::Malformed;
        };
        if candidate.get("id").and_then(Value::as_str) != Some(model) {
            continue;
        }
        match candidate.get("provider") {
            None | Some(Value::Null) => {}
            Some(Value::String(named)) if named == provider => {}
            Some(_) => continue,
        }
        let window = match candidate.get("contextWindow").and_then(Value::as_u64) {
            Some(window) if window > 0 => window,
            _ => return RowSays::Malformed,
        };
        says = match says {
            RowSays::Silent => RowSays::Window(window),
            RowSays::Window(held) if held == window => says,
            RowSays::Window(_) | RowSays::Disagrees | RowSays::Unreadable | RowSays::Malformed => {
                RowSays::Disagrees
            }
        };
    }
    says
}

/// Step 2: the model cache database. omp keeps one row per provider for each omp build that ran
/// (omp 19), and older omp kept versioned rows: the newest row (`updated_at`) that lists the model
/// decides its window. Rows as new as the deciding one must agree with it; older rows that give
/// another window, or none readable, are counted for `gentle doctor`'s note. The answer is the
/// window and that count.
fn cache(path: &Path, provider: &str, model: &str) -> Result<(u64, u64), CacheFailure> {
    match stat_regular(&RealFs, path) {
        Ok(_) => {}
        Err(SourceError::Absent) => return Err(WindowMiss::CatalogAbsent(label(path)).into()),
        Err(SourceError::NotAFile | SourceError::Unreadable { .. }) => {
            return Err(WindowMiss::CatalogUnreadable(label(path)).into());
        }
    }
    let unreadable = || CacheFailure::from(WindowMiss::CatalogUnreadable(label(path)));
    let malformed = || CacheFailure::from(WindowMiss::CatalogMalformed(label(path)));
    let disagrees = || CacheFailure::from(WindowMiss::CatalogDisagrees(label(path)));
    let deciding_failure = |says: RowSays| match says {
        RowSays::Unreadable => unreadable(),
        RowSays::Malformed => malformed(),
        RowSays::Silent | RowSays::Window(_) | RowSays::Disagrees => disagrees(),
    };
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| cache_error(&e, false, path))?;
    conn.busy_timeout(Duration::ZERO)
        .map_err(|e| cache_error(&e, false, path))?;
    let mut statement = conn
        .prepare(MODEL_CACHE_QUERY)
        .map_err(|e| cache_error(&e, true, path))?;
    let mut rows = statement
        .query(params![provider])
        .map_err(|e| cache_error(&e, false, path))?;
    // The deciding row's `updated_at` and window, once a row lists the model.
    let mut decided: Option<(i64, u64)> = None;
    let mut older_differ = 0_u64;
    while let Some(row) = rows.next().map_err(|e| cache_error(&e, false, path))? {
        let updated_at: i64 = row.get(3).map_err(|_| malformed())?;
        let says = row_says(row, provider, model);
        match (decided, says) {
            (_, RowSays::Silent) => {}
            (None, RowSays::Window(window)) => decided = Some((updated_at, window)),
            (None, RowSays::Disagrees | RowSays::Unreadable | RowSays::Malformed) => {
                return Err(deciding_failure(says));
            }
            (Some((_, window)), RowSays::Window(other)) if other == window => {}
            // As new as the deciding row: not an older build's, so it must agree.
            (Some((newest, _)), _) if updated_at == newest => return Err(deciding_failure(says)),
            (
                Some(_),
                RowSays::Window(_) | RowSays::Disagrees | RowSays::Unreadable | RowSays::Malformed,
            ) => older_differ += 1,
        }
    }
    decided
        .map(|(_, window)| (window, older_differ))
        .ok_or_else(|| WindowMiss::NoEntry.into())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::must::Must;

    fn roots(dir: &tempfile::TempDir) -> OmpLedgerRoots {
        OmpLedgerRoots {
            agent_dir: dir.path().to_path_buf(),
        }
    }

    fn window(roots: &OmpLedgerRoots, provider: &str, model: &str) -> WindowOutcome {
        WindowMemo::default().lookup(roots, provider, model)
    }

    /// A cache whose rows are written oldest first: each row's `updated_at` is one more than the
    /// last, as omp stamps the row it writes.
    fn write_cache(dir: &tempfile::TempDir, rows: &[(&str, &str)]) {
        let conn = Connection::open(dir.path().join(MODEL_CACHE_FILE_NAME)).must();
        conn.execute(
            "CREATE TABLE model_cache (provider_id TEXT NOT NULL, \
             materialization_policy TEXT NOT NULL DEFAULT '', updated_at INTEGER NOT NULL, \
             models TEXT NOT NULL, PRIMARY KEY (provider_id, materialization_policy))",
            [],
        )
        .must();
        drop(conn);
        for (id, models) in rows {
            write_cache_row(dir, id, models);
        }
    }

    #[test]
    fn a_custom_window_wins_over_the_cache_for_the_same_provider_and_model() {
        let dir = tempfile::tempdir().must();
        write_cache(
            &dir,
            &[("p", r#"[{"id":"m","provider":"p","contextWindow":10}]"#)],
        );
        fs::write(
            dir.path().join(MODELS_FILE_NAME),
            "providers:\n  p:\n    models:\n      - id: m\n        contextWindow: 20\n",
        )
        .must();
        let outcome = window(&roots(&dir), "p", "m");
        assert_eq!(outcome.window.fact, Fact::Exact(Tokens::new(20)));
        assert_eq!(outcome.window.source, FactSource::OmpModelsFile);
        // Another provider's entry, even with the same id, gives nothing.
        let other = window(&roots(&dir), "q", "m");
        assert_eq!(other.miss, Some(WindowMiss::NoEntry));
    }

    #[test]
    fn the_newest_row_decides_and_older_rows_that_differ_are_counted() {
        let dir = tempfile::tempdir().must();
        write_cache(
            &dir,
            &[
                ("p:1", r#"[{"id":"m","contextWindow":10}]"#),
                ("p:2", r#"[{"id":"m","contextWindow":10}]"#),
                ("pp", r#"[{"id":"m","contextWindow":99}]"#),
            ],
        );
        let r = roots(&dir);
        let agreeing = window(&r, "p", "m");
        assert_eq!(agreeing.window.fact, Fact::Exact(Tokens::new(10)));
        assert_eq!(agreeing.note, None, "older rows that agree say nothing");
        // A newer build's row with another window decides; the two older rows are counted.
        write_cache_row(&dir, "p:3", r#"[{"id":"m","contextWindow":11}]"#);
        let newest = window(&r, "p", "m");
        assert_eq!(newest.window.fact, Fact::Exact(Tokens::new(11)));
        assert_eq!(
            newest.note,
            Some(WindowNote::OlderCacheRowsDiffer { rows: 2 })
        );
        // An older row that cannot be read does not decide; it is counted too.
        write_cache_row_at(&dir, "p:0", r#"[{"id":"m","contextWindow":null}]"#, 0);
        assert_eq!(
            window(&r, "p", "m").note,
            Some(WindowNote::OlderCacheRowsDiffer { rows: 3 })
        );
        // A row that does not list the model is no evidence either way.
        write_cache_row(&dir, "p:4", r#"[{"id":"other","contextWindow":5}]"#);
        assert_eq!(
            window(&r, "p", "m").window.fact,
            Fact::Exact(Tokens::new(11))
        );
    }

    #[test]
    fn rows_as_new_as_the_deciding_one_must_agree() {
        let path = |dir: &tempfile::TempDir| label(&dir.path().join(MODEL_CACHE_FILE_NAME));
        let dir = tempfile::tempdir().must();
        write_cache(&dir, &[]);
        write_cache_row_at(&dir, "p:1", r#"[{"id":"m","contextWindow":10}]"#, 7);
        write_cache_row_at(&dir, "p:2", r#"[{"id":"m","contextWindow":11}]"#, 7);
        assert_eq!(
            window(&roots(&dir), "p", "m").miss,
            Some(WindowMiss::CatalogDisagrees(path(&dir)))
        );
        // The newest row that lists the model is not what omp writes: no older row stands in.
        let dir = tempfile::tempdir().must();
        write_cache(
            &dir,
            &[
                ("p:1", r#"[{"id":"m","contextWindow":10}]"#),
                ("p:2", r#"[{"id":"m","contextWindow":"ten"}]"#),
            ],
        );
        assert_eq!(
            window(&roots(&dir), "p", "m").miss,
            Some(WindowMiss::CatalogMalformed(path(&dir)))
        );
    }

    /// One row, newer than every row already there.
    fn write_cache_row(dir: &tempfile::TempDir, id: &str, models: &str) {
        let conn = Connection::open(dir.path().join(MODEL_CACHE_FILE_NAME)).must();
        let newest: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(updated_at), 0) FROM model_cache",
                [],
                |row| row.get(0),
            )
            .must();
        drop(conn);
        insert_row(dir, id, "", models, newest + 1);
    }

    /// One row stamped `updated_at`.
    fn write_cache_row_at(dir: &tempfile::TempDir, id: &str, models: &str, updated_at: i64) {
        insert_row(dir, id, "", models, updated_at);
    }

    fn insert_row(dir: &tempfile::TempDir, id: &str, policy: &str, models: &str, at: i64) {
        let conn = Connection::open(dir.path().join(MODEL_CACHE_FILE_NAME)).must();
        conn.execute(
            "INSERT INTO model_cache (provider_id, materialization_policy, updated_at, models) \
             VALUES (?1, ?2, ?3, ?4)",
            params![id, policy, at, models],
        )
        .must();
    }

    /// omp 19's shape: one row per omp build under the same `provider_id`, told apart by
    /// `materialization_policy` (measured: omp 19.1.1's `models.db`). The newest build's decides.
    #[test]
    fn one_row_per_omp_build_the_newest_decides() {
        let dir = tempfile::tempdir().must();
        write_cache(&dir, &[]);
        insert_row(
            &dir,
            "kilo",
            "app-18.18.0:builder-1:rules-1-a",
            r#"[{"id":"m","contextWindow":131072}]"#,
            1_000,
        );
        insert_row(
            &dir,
            "kilo",
            "app-19.4.7:builder-2:rules-1-b",
            r#"[{"id":"m","contextWindow":163840}]"#,
            2_000,
        );
        insert_row(
            &dir,
            "kilo",
            "app-19.1.1:builder-2:rules-1-c",
            r#"[{"id":"m","contextWindow":null}]"#,
            1_500,
        );
        let outcome = window(&roots(&dir), "kilo", "m");
        assert_eq!(outcome.window.fact, Fact::Exact(Tokens::new(163_840)));
        assert_eq!(outcome.window.source, FactSource::OmpModelCache);
        assert_eq!(
            outcome.note,
            Some(WindowNote::OlderCacheRowsDiffer { rows: 2 })
        );
    }

    #[test]
    fn a_broken_custom_file_blocks_the_cache_and_names_itself() {
        let dir = tempfile::tempdir().must();
        write_cache(&dir, &[("p", r#"[{"id":"m","contextWindow":10}]"#)]);
        let models = dir.path().join(MODELS_FILE_NAME);
        for text in [
            "providers: [unclosed\n",
            "- a\n- b\n",
            "a: 1\n---\nb: 2\n",
            "providers:\n  p:\n    models:\n      - id: m\n        contextWindow: ten\n",
            "providers:\n  p:\n    models:\n      - id: m\n        contextWindow: 3\n      - id: m\n        contextWindow: 4\n",
        ] {
            fs::write(&models, text).must();
            let outcome = window(&roots(&dir), "p", "m");
            assert_eq!(
                outcome.window.fact,
                Fact::Unknown(Reason::WindowUnavailable),
                "{text}"
            );
            assert_eq!(
                outcome.miss,
                Some(WindowMiss::ConfigMalformed(label(&models))),
                "{text}"
            );
        }
        let over = usize::try_from(MAX_MODELS_FILE_BYTES + 1).must();
        fs::write(&models, vec![b'#'; over]).must();
        assert_eq!(
            window(&roots(&dir), "p", "m").miss,
            Some(WindowMiss::ConfigUnreadable(label(&models)))
        );
        fs::write(&models, [0xff, 0xfe]).must();
        assert!(matches!(
            window(&roots(&dir), "p", "m").miss,
            Some(WindowMiss::ConfigMalformed(_))
        ));
    }

    #[test]
    fn an_entry_without_a_window_falls_through_to_the_cache() {
        let dir = tempfile::tempdir().must();
        write_cache(&dir, &[("p", r#"[{"id":"m","contextWindow":10}]"#)]);
        fs::write(
            dir.path().join(MODELS_FILE_NAME),
            "providers:\n  p:\n    models:\n      - id: m\n        name: no window here\n",
        )
        .must();
        let outcome = window(&roots(&dir), "p", "m");
        assert_eq!(outcome.window.fact, Fact::Exact(Tokens::new(10)));
        assert_eq!(outcome.window.source, FactSource::OmpModelCache);
    }

    #[test]
    fn a_missing_table_is_malformed_and_a_missing_file_is_absent() {
        let dir = tempfile::tempdir().must();
        let path = dir.path().join(MODEL_CACHE_FILE_NAME);
        assert_eq!(
            window(&roots(&dir), "p", "m").miss,
            Some(WindowMiss::CatalogAbsent(label(&path)))
        );
        Connection::open(&path)
            .must()
            .execute("CREATE TABLE other (x)", [])
            .must();
        assert_eq!(
            window(&roots(&dir), "p", "m").miss,
            Some(WindowMiss::CatalogMalformed(label(&path)))
        );
    }

    #[test]
    fn an_outcome_is_memoized_until_a_file_it_depends_on_changes() {
        let dir = tempfile::tempdir().must();
        write_cache(&dir, &[("p", r#"[{"id":"m","contextWindow":10}]"#)]);
        let r = roots(&dir);
        let mut memo = WindowMemo::default();
        let first = memo.lookup(&r, "p", "m");
        // Same file, rewritten row by another connection: the cache file's identity moved.
        write_cache_row(&dir, "p:9", r#"[{"id":"m","contextWindow":12}]"#);
        let second = memo.lookup(&r, "p", "m");
        assert_eq!(first.window.fact, Fact::Exact(Tokens::new(10)));
        assert_eq!(second.window.fact, Fact::Exact(Tokens::new(12)));
        assert_eq!(
            second.note,
            Some(WindowNote::OlderCacheRowsDiffer { rows: 1 })
        );
        let third = memo.lookup(&r, "p", "m");
        assert_eq!(third, second, "unchanged files, memoized");
    }
}

#[cfg(test)]
mod busy_tests {
    use super::*;
    use crate::must::Must;

    /// A database another connection holds exclusively answers `SQLITE_BUSY`: the miss is
    /// reported, never remembered — the files' identities do not move when the lock is released,
    /// and the next lookup must read the window.
    #[test]
    fn a_busy_database_is_not_memoized_as_unreadable() {
        let dir = tempfile::tempdir().must();
        let path = dir.path().join(MODEL_CACHE_FILE_NAME);
        let writer = Connection::open(&path).must();
        writer
            .execute_batch(
                "CREATE TABLE model_cache (provider_id TEXT PRIMARY KEY, updated_at INTEGER, \
                 models TEXT);
                 INSERT INTO model_cache VALUES ('p', 1, '[{\"id\":\"m\",\"contextWindow\":10}]');",
            )
            .must();
        let roots = OmpLedgerRoots {
            agent_dir: dir.path().to_path_buf(),
        };
        let mut memo = WindowMemo::default();
        writer.execute_batch("BEGIN EXCLUSIVE").must();
        let busy = memo.lookup(&roots, "p", "m");
        assert_eq!(
            busy.miss,
            Some(WindowMiss::CatalogUnreadable(label(&path))),
            "a held lock reads as unreadable for now"
        );
        writer.execute_batch("COMMIT").must();
        let later = memo.lookup(&roots, "p", "m");
        assert_eq!(
            later.window.fact,
            Fact::Exact(Tokens::new(10)),
            "the same files, the lock released: the window is read, not the remembered failure"
        );
    }
}

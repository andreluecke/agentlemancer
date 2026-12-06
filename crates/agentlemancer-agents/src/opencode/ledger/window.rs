//! Rule Ow (ADR-0049): the model's context window from opencode's config layers and its
//! models.dev catalog cache, read as the build's **Side** phase — every file through
//! [`stat_regular`] and budgeted [`read_chunk`] slices carried across steps, never whole.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use agentlemancer_core::ledger::{Fact, FactSource, Reason, Sourced, Tokens, WindowMiss};
use jsonc_parser::ParseOptions;
use serde_json::Value;

use super::{
    CATALOG_CACHE_FILE_NAME, DOT_OPENCODE_FILE_NAMES, GLOBAL_CONFIG_FILE_NAMES, MAX_CATALOG_BYTES,
    MAX_CONFIG_BYTES, MIN_SIDE_CHUNK_BYTES, OpencodeLedgerRoots, PROJECT_CONFIG_FILE_NAMES, Spend,
};
use crate::ledger_jsonl::{
    RealFs, RegularReadError, SourceError, SourceMeta, read_chunk, same_identity, stat_regular,
};

/// The label of the inline layer.
pub const INLINE_LABEL: &str = "OPENCODE_CONFIG_CONTENT";

/// opencode's own JSONC dialect, and nothing more (ruling R2): it reads a layer with the Microsoft
/// `jsonc-parser`'s `parse(text, errors, { allowTrailingComma: true })` and refuses it on any error
/// (`config/parse.ts:10`), so comments and trailing commas are the whole of it. Every one of the
/// nine fields of `jsonc-parser` 0.34 is written out and none is left to a default: a field a later
/// release adds is a compile error here, not a silently permissive parse.
#[must_use]
pub fn opencode_config_dialect() -> ParseOptions {
    ParseOptions {
        allow_comments: true,
        allow_trailing_commas: true,
        allow_loose_object_property_names: false,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
    }
}

/// What the window lookup found, and what it read to find it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowOutcome {
    /// The window.
    pub window: Sourced<Tokens>,
    /// Why there is none.
    pub miss: Option<WindowMiss>,
    /// Bytes of the config layers and catalog the lookup drew on.
    pub bytes: u64,
    /// How many files it drew on.
    pub files: u32,
}

impl WindowOutcome {
    /// No model is known to look up: nothing is read.
    pub fn no_model() -> Self {
        Self::missed(WindowMiss::NoModel, 0, 0)
    }

    fn missed(miss: WindowMiss, bytes: u64, files: u32) -> Self {
        let source = match miss {
            WindowMiss::NoModel => FactSource::LatestRequest,
            WindowMiss::ZeroLimit(_)
            | WindowMiss::ConfigUnreadable(_)
            | WindowMiss::ConfigMalformed(_) => FactSource::ModelConfig,
            WindowMiss::NoEntry
            | WindowMiss::CatalogAbsent(_)
            | WindowMiss::CatalogUnreadable(_)
            | WindowMiss::CatalogMalformed(_)
            | WindowMiss::CatalogDisagrees(_) => FactSource::ModelCatalog,
        };
        Self {
            window: Sourced::new(Fact::Unknown(Reason::WindowUnavailable), source),
            miss: Some(miss),
            bytes,
            files,
        }
    }

    fn exact(tokens: u64, source: FactSource, bytes: u64, files: u32) -> Self {
        Self {
            window: Sourced::new(Fact::Exact(Tokens::new(tokens)), source),
            miss: None,
            bytes,
            files,
        }
    }
}

// ---- the layers ------------------------------------------------------------------------------

/// `folder` and its ancestors up to and including the nearest holding a `.git` entry (file or
/// directory) — with none, up to the filesystem root. Innermost first. A linked worktree has a
/// `.git` file, so it is its own root.
pub fn project_dirs(folder: &Path, has_git: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for dir in folder.ancestors() {
        if dir.as_os_str().is_empty() {
            break;
        }
        dirs.push(dir.to_path_buf());
        if has_git(dir) {
            break;
        }
    }
    dirs
}

/// Where a layer's text comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerSource {
    /// A config file.
    File(PathBuf),
    /// `OPENCODE_CONFIG_CONTENT`.
    Inline,
    /// A relative `OPENCODE_CONFIG` or `OPENCODE_CONFIG_DIR`: the observer cannot tell opencode's
    /// working directory, so the layer cannot be read.
    Relative,
}

/// One config layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    /// The path's lossy text, or [`INLINE_LABEL`].
    pub label: String,
    /// Where it is read from.
    pub source: LayerSource,
}

fn file_layer(path: PathBuf) -> Layer {
    Layer {
        label: path.to_string_lossy().into_owned(),
        source: LayerSource::File(path),
    }
}

/// Every config layer the window is read from (ADR-0049), lowest precedence first.
pub fn layers(roots: &OpencodeLedgerRoots, folder: &Path) -> Vec<Layer> {
    let env = &roots.env;
    let mut out: Vec<Layer> = GLOBAL_CONFIG_FILE_NAMES
        .iter()
        .map(|name| file_layer(roots.config_dir.join(name)))
        .collect();
    if let Some(path) = &env.config {
        out.push(if path.is_absolute() {
            file_layer(path.clone())
        } else {
            Layer {
                label: path.to_string_lossy().into_owned(),
                source: LayerSource::Relative,
            }
        });
    }
    let dirs = if env.disable_project {
        Vec::new()
    } else {
        project_dirs(folder, |dir| dir.join(".git").symlink_metadata().is_ok())
    };
    for dir in dirs.iter().rev() {
        for name in PROJECT_CONFIG_FILE_NAMES {
            out.push(file_layer(dir.join(name)));
        }
    }
    let mut dot: Vec<PathBuf> = Vec::new();
    let mut relative: Option<&PathBuf> = None;
    for dir in &dirs {
        dot.push(dir.join(".opencode"));
    }
    dot.push(roots.home_dir.join(".opencode"));
    match &env.config_dir {
        Some(dir) if dir.is_absolute() => dot.push(dir.clone()),
        Some(dir) => relative = Some(dir),
        None => {}
    }
    let mut seen: Vec<&PathBuf> = Vec::new();
    for dir in &dot {
        if seen.contains(&dir) {
            continue;
        }
        seen.push(dir);
        for name in DOT_OPENCODE_FILE_NAMES {
            out.push(file_layer(dir.join(name)));
        }
    }
    if let Some(dir) = relative {
        out.push(Layer {
            label: dir.to_string_lossy().into_owned(),
            source: LayerSource::Relative,
        });
    }
    if env.content.is_some() {
        out.push(Layer {
            label: INLINE_LABEL.to_owned(),
            source: LayerSource::Inline,
        });
    }
    for name in PROJECT_CONFIG_FILE_NAMES {
        out.push(file_layer(roots.managed_dir.join(name)));
    }
    out
}

/// The catalog cache's path.
pub fn catalog_path(roots: &OpencodeLedgerRoots) -> PathBuf {
    roots.cache_dir.join(CATALOG_CACHE_FILE_NAME)
}

// ---- the catalog ------------------------------------------------------------------------------

/// A catalog entry's `limit.context`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    Val(u64),
    /// Present and not a token count.
    Wrong,
}

type CatalogMap = HashMap<String, HashMap<String, Context>>;

/// The parsed catalog, kept by the file's identity.
#[derive(Debug)]
pub struct CatalogCache {
    identity: SourceMeta,
    /// `Err` when the file is not JSON or not an object.
    entries: Result<CatalogMap, ()>,
}

/// Reduces the catalog to `provider → model → limit.context`, only for entries with a limit.
fn parse_catalog(bytes: &[u8]) -> Result<CatalogMap, ()> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ())?;
    let providers = value.as_object().ok_or(())?;
    let mut map = CatalogMap::new();
    for (provider, entry) in providers {
        let Some(models) = entry.get("models").and_then(Value::as_object) else {
            continue;
        };
        for (model, entry) in models {
            let context = match entry.get("limit").and_then(|l| l.get("context")) {
                None | Some(Value::Null) => continue,
                Some(Value::Number(n)) => n.as_u64().map_or(Context::Wrong, Context::Val),
                Some(_) => Context::Wrong,
            };
            map.entry(provider.clone())
                .or_default()
                .insert(model.clone(), context);
        }
    }
    Ok(map)
}

// ---- the side phase ----------------------------------------------------------------------------

/// The layer or catalog under way.
#[derive(Debug)]
struct Current {
    /// A file's identity; `None` for the inline layer.
    expected: Option<SourceMeta>,
    len: u64,
    offset: u64,
    buf: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Layers,
    Catalog,
    Verify,
}

/// What one side step did.
pub enum SideStep {
    /// The budget is spent; the next step goes on.
    More,
    /// The lookup is complete.
    Done(WindowOutcome),
    /// A file moved under the read: the phase starts over.
    Restart,
}

/// The side phase's progress: it crosses steps.
#[derive(Debug)]
pub struct Side {
    provider: String,
    model: String,
    layers: Vec<Layer>,
    idx: usize,
    stage: Stage,
    cur: Option<Current>,
    /// The highest layer's `limit.context` so far, with its label.
    chosen: Option<(u64, String)>,
    /// A fault that ends the lookup.
    stop: Option<WindowMiss>,
    /// The catalog's answer.
    catalog: Option<Result<u64, WindowMiss>>,
    files: Vec<(PathBuf, SourceMeta)>,
    bytes: u64,
    drawn: u32,
}

impl Side {
    /// A lookup of `(provider, model)` for a Session in `folder`.
    pub fn new(roots: &OpencodeLedgerRoots, folder: &Path, model: (String, String)) -> Self {
        Self {
            provider: model.0,
            model: model.1,
            layers: layers(roots, folder),
            idx: 0,
            stage: Stage::Layers,
            cur: None,
            chosen: None,
            stop: None,
            catalog: None,
            files: Vec::new(),
            bytes: 0,
            drawn: 0,
        }
    }

    fn stop_with(&mut self, miss: WindowMiss) {
        self.stop = Some(miss);
        self.cur = None;
        self.stage = Stage::Verify;
    }

    /// One step: as many slices as the budget allows, at least one.
    pub fn step(
        &mut self,
        roots: &OpencodeLedgerRoots,
        catalog: &mut Option<CatalogCache>,
        spend: &mut Spend,
    ) -> SideStep {
        let fs = RealFs;
        loop {
            match self.stage {
                Stage::Layers => {
                    if self.idx >= self.layers.len() {
                        self.stage = if self.chosen.is_some() {
                            Stage::Verify
                        } else {
                            Stage::Catalog
                        };
                        continue;
                    }
                    if let Some(step) = self.layer_step(roots, fs, spend) {
                        return step;
                    }
                }
                Stage::Catalog => {
                    if let Some(step) = self.catalog_step(roots, fs, catalog, spend) {
                        return step;
                    }
                }
                Stage::Verify => {
                    for (path, meta) in &self.files {
                        match stat_regular(&fs, path) {
                            Ok(now) if same_identity(&now, meta) => {}
                            _ => return SideStep::Restart,
                        }
                    }
                    return SideStep::Done(self.outcome());
                }
            }
        }
    }

    fn layer_step(
        &mut self,
        roots: &OpencodeLedgerRoots,
        fs: RealFs,
        spend: &mut Spend,
    ) -> Option<SideStep> {
        let layer = self.layers[self.idx].clone();
        if self.cur.is_none() {
            match &layer.source {
                LayerSource::Relative => {
                    self.stop_with(WindowMiss::ConfigUnreadable(layer.label));
                    return None;
                }
                LayerSource::Inline => {
                    let len = roots.env.content.as_ref().map_or(0, String::len) as u64;
                    if len > MAX_CONFIG_BYTES {
                        self.stop_with(WindowMiss::ConfigUnreadable(layer.label));
                        return None;
                    }
                    self.cur = Some(Current {
                        expected: None,
                        len,
                        offset: 0,
                        buf: Vec::new(),
                    });
                }
                LayerSource::File(path) => match stat_regular(&fs, path) {
                    Err(SourceError::Absent) => {
                        self.idx += 1;
                        return None;
                    }
                    Err(SourceError::NotAFile | SourceError::Unreadable { .. }) => {
                        self.stop_with(WindowMiss::ConfigUnreadable(layer.label));
                        return None;
                    }
                    Ok(meta) if meta.len > MAX_CONFIG_BYTES => {
                        self.stop_with(WindowMiss::ConfigUnreadable(layer.label));
                        return None;
                    }
                    Ok(meta) => {
                        self.cur = Some(Current {
                            expected: Some(meta),
                            len: meta.len,
                            offset: 0,
                            buf: Vec::new(),
                        });
                    }
                },
            }
        }
        if spend.exhausted() {
            return Some(SideStep::More);
        }
        let want = spend.remaining().max(MIN_SIDE_CHUNK_BYTES);
        let cur = self.cur.as_mut()?;
        let chunk = match &layer.source {
            LayerSource::Inline => {
                let content = roots.env.content.as_deref().unwrap_or("").as_bytes();
                let from = usize::try_from(cur.offset)
                    .unwrap_or(usize::MAX)
                    .min(content.len());
                let to = usize::try_from(cur.offset.saturating_add(want))
                    .unwrap_or(usize::MAX)
                    .min(content.len());
                content[from..to].to_vec()
            }
            LayerSource::File(path) => {
                let Some(expected) = cur.expected else {
                    return Some(SideStep::Restart);
                };
                match read_chunk(&fs, path, &expected, cur.offset, want) {
                    Ok(chunk) => chunk,
                    Err(
                        RegularReadError::Changed | RegularReadError::Source(SourceError::Absent),
                    ) => {
                        return Some(SideStep::Restart);
                    }
                    Err(RegularReadError::Source(_)) => {
                        self.stop_with(WindowMiss::ConfigUnreadable(layer.label));
                        return None;
                    }
                }
            }
            LayerSource::Relative => return None,
        };
        spend.take(chunk.len() as u64);
        cur.offset += chunk.len() as u64;
        cur.buf.extend_from_slice(&chunk);
        if !(chunk.is_empty() || cur.offset >= cur.len) {
            return None;
        }
        // The layer is complete.
        let done = self.cur.take()?;
        if let (LayerSource::File(path), Some(expected)) = (&layer.source, done.expected) {
            match stat_regular(&fs, path) {
                Ok(now) if same_identity(&now, &expected) => {
                    self.files.push((path.clone(), expected));
                }
                Ok(_) | Err(_) => return Some(SideStep::Restart),
            }
        }
        self.bytes += done.buf.len() as u64;
        self.drawn += 1;
        self.idx += 1;
        self.fold_layer(&layer.label, &done.buf);
        None
    }

    /// Parses one complete layer and walks it for the model's limit.
    fn fold_layer(&mut self, label: &str, bytes: &[u8]) {
        let Ok(text) = std::str::from_utf8(bytes) else {
            self.stop_with(WindowMiss::ConfigUnreadable(label.to_owned()));
            return;
        };
        let parsed = jsonc_parser::parse_to_serde_value::<Value>(text, &opencode_config_dialect());
        let malformed = || WindowMiss::ConfigMalformed(label.to_owned());
        let Ok(value) = parsed else {
            self.stop_with(malformed());
            return;
        };
        if !value.is_object() {
            self.stop_with(malformed());
            return;
        }
        match walk(&value, &self.provider, &self.model) {
            Ok(Some(context)) => self.chosen = Some((context, label.to_owned())),
            Ok(None) => {}
            Err(()) => self.stop_with(malformed()),
        }
    }

    fn catalog_step(
        &mut self,
        roots: &OpencodeLedgerRoots,
        fs: RealFs,
        cache: &mut Option<CatalogCache>,
        spend: &mut Spend,
    ) -> Option<SideStep> {
        let path = catalog_path(roots);
        let label = path.to_string_lossy().into_owned();
        if self.cur.is_none() {
            match stat_regular(&fs, &path) {
                Err(SourceError::Absent) => {
                    self.catalog = Some(Err(WindowMiss::CatalogAbsent(label)));
                    self.stage = Stage::Verify;
                    return None;
                }
                Err(SourceError::NotAFile | SourceError::Unreadable { .. }) => {
                    self.catalog = Some(Err(WindowMiss::CatalogUnreadable(label)));
                    self.stage = Stage::Verify;
                    return None;
                }
                Ok(meta) if meta.len > MAX_CATALOG_BYTES => {
                    self.catalog = Some(Err(WindowMiss::CatalogUnreadable(label)));
                    self.stage = Stage::Verify;
                    return None;
                }
                Ok(meta) => {
                    if let Some(held) = cache.as_ref().filter(|c| same_identity(&c.identity, &meta))
                    {
                        self.catalog = Some(self.lookup(&held.entries, &label));
                        self.bytes += meta.len;
                        self.drawn += 1;
                        self.files.push((path, meta));
                        self.stage = Stage::Verify;
                        return None;
                    }
                    self.cur = Some(Current {
                        expected: Some(meta),
                        len: meta.len,
                        offset: 0,
                        buf: Vec::new(),
                    });
                }
            }
        }
        if spend.exhausted() {
            return Some(SideStep::More);
        }
        let want = spend.remaining().max(MIN_SIDE_CHUNK_BYTES);
        let cur = self.cur.as_mut()?;
        let expected = cur.expected?;
        let chunk = match read_chunk(&fs, &path, &expected, cur.offset, want) {
            Ok(chunk) => chunk,
            Err(RegularReadError::Changed | RegularReadError::Source(SourceError::Absent)) => {
                return Some(SideStep::Restart);
            }
            Err(RegularReadError::Source(_)) => {
                self.catalog = Some(Err(WindowMiss::CatalogUnreadable(label)));
                self.cur = None;
                self.stage = Stage::Verify;
                return None;
            }
        };
        spend.take(chunk.len() as u64);
        cur.offset += chunk.len() as u64;
        cur.buf.extend_from_slice(&chunk);
        if !(chunk.is_empty() || cur.offset >= cur.len) {
            return None;
        }
        let done = self.cur.take()?;
        match stat_regular(&fs, &path) {
            Ok(now) if same_identity(&now, &expected) => {}
            Ok(_) | Err(_) => return Some(SideStep::Restart),
        }
        let entries = parse_catalog(&done.buf);
        self.bytes += done.buf.len() as u64;
        self.drawn += 1;
        self.files.push((path, expected));
        self.catalog = Some(self.lookup(&entries, &label));
        *cache = Some(CatalogCache {
            identity: expected,
            entries,
        });
        self.stage = Stage::Verify;
        None
    }

    fn lookup(&self, entries: &Result<CatalogMap, ()>, label: &str) -> Result<u64, WindowMiss> {
        let Ok(map) = entries else {
            return Err(WindowMiss::CatalogMalformed(label.to_owned()));
        };
        match map.get(&self.provider).and_then(|m| m.get(&self.model)) {
            None | Some(Context::Val(0)) => Err(WindowMiss::NoEntry),
            Some(Context::Wrong) => Err(WindowMiss::CatalogMalformed(label.to_owned())),
            Some(Context::Val(n)) => Ok(*n),
        }
    }

    fn outcome(&self) -> WindowOutcome {
        let (bytes, files) = (self.bytes, self.drawn);
        if let Some(miss) = &self.stop {
            return WindowOutcome::missed(miss.clone(), bytes, files);
        }
        if let Some((context, label)) = &self.chosen {
            return if *context == 0 {
                WindowOutcome::missed(WindowMiss::ZeroLimit(label.clone()), bytes, files)
            } else {
                WindowOutcome::exact(*context, FactSource::ModelConfig, bytes, files)
            };
        }
        match &self.catalog {
            Some(Ok(context)) => {
                WindowOutcome::exact(*context, FactSource::ModelCatalog, bytes, files)
            }
            Some(Err(miss)) => WindowOutcome::missed(miss.clone(), bytes, files),
            None => WindowOutcome::missed(WindowMiss::NoEntry, bytes, files),
        }
    }
}

/// `provider.<provider>.models.<model>.limit.context` of one layer. A missing key at any step is
/// no value (it does not mask a lower layer); a present step that is not an object, or a context
/// that is not a token count, is `Err`.
fn walk(layer: &Value, provider: &str, model: &str) -> Result<Option<u64>, ()> {
    let mut current = layer;
    for key in ["provider", provider, "models", model, "limit"] {
        let Some(object) = current.as_object() else {
            return Err(());
        };
        match object.get(key) {
            None => return Ok(None),
            Some(next) => current = next,
        }
    }
    let Some(object) = current.as_object() else {
        return Err(());
    };
    match object.get("context") {
        None => Ok(None),
        Some(Value::Number(n)) => n.as_u64().map(Some).ok_or(()),
        Some(_) => Err(()),
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test's failed `unwrap` is its failure"
    )]

    use super::super::OpencodeConfigEnv;
    use super::*;

    fn roots(env: OpencodeConfigEnv) -> OpencodeLedgerRoots {
        OpencodeLedgerRoots {
            data_dir: "/d".into(),
            config_dir: "/g".into(),
            cache_dir: "/c".into(),
            home_dir: "/h".into(),
            managed_dir: "/m".into(),
            env,
        }
    }

    fn labels(roots: &OpencodeLedgerRoots, folder: &str) -> Vec<String> {
        layers(roots, Path::new(folder))
            .into_iter()
            .map(|layer| layer.label)
            .collect()
    }

    #[test]
    fn the_dialect_is_comments_and_trailing_commas_and_nothing_else() {
        let o = opencode_config_dialect();
        // The two constructs opencode's own parser allows, and none of the seven it does not.
        assert!(o.allow_comments && o.allow_trailing_commas);
        for (what, allowed) in [
            ("loose property names", o.allow_loose_object_property_names),
            ("missing commas", o.allow_missing_commas),
            ("single-quoted strings", o.allow_single_quoted_strings),
            ("hexadecimal numbers", o.allow_hexadecimal_numbers),
            ("unary plus numbers", o.allow_unary_plus_numbers),
            ("bare decimal points", o.allow_bare_decimal_point_numbers),
            ("non-finite numbers", o.allow_non_finite_numbers),
            ("extended string escapes", o.allow_extended_string_escapes),
        ] {
            assert!(!allowed, "{what} are JSON5, not opencode's dialect");
        }
    }

    #[test]
    fn project_dirs_stop_at_the_nearest_git_entry_or_the_root() {
        let git = |at: &'static str| move |dir: &Path| dir == Path::new(at);
        assert_eq!(
            project_dirs(Path::new("/r/a/b"), git("/r")),
            [Path::new("/r/a/b"), Path::new("/r/a"), Path::new("/r")]
        );
        assert_eq!(
            project_dirs(Path::new("/r/a/b"), git("/r/a")),
            [Path::new("/r/a/b"), Path::new("/r/a")],
            "the nearest wins: a linked worktree is its own root"
        );
        assert_eq!(
            project_dirs(Path::new("/r/a"), |_| false),
            [Path::new("/r/a"), Path::new("/r"), Path::new("/")],
            "without a repository the walk reaches the filesystem root"
        );
        assert_eq!(project_dirs(Path::new("/x"), git("/x")), [Path::new("/x")]);
    }

    #[test]
    fn layers_run_lowest_to_highest_in_the_measured_order() {
        let env = OpencodeConfigEnv {
            config: Some("/etc/one.json".into()),
            config_dir: Some("/extra".into()),
            content: Some("{}".into()),
            disable_project: false,
        };
        // `/nowhere/p` has no `.git` above it: every ancestor is a project directory.
        let all = labels(&roots(env), "/nowhere/p");
        let at = |label: &str| all.iter().position(|l| l == label).unwrap();
        let order = [
            "/g/config.json",
            "/g/opencode.jsonc",
            "/etc/one.json",
            "/opencode.json",
            "/nowhere/opencode.json",
            "/nowhere/p/opencode.jsonc",
            "/nowhere/p/.opencode/opencode.json",
            "/nowhere/.opencode/opencode.json",
            "/.opencode/opencode.json",
            "/h/.opencode/opencode.json",
            "/extra/opencode.json",
            INLINE_LABEL,
            "/m/opencode.json",
            "/m/opencode.jsonc",
        ];
        let positions: Vec<usize> = order.iter().map(|l| at(l)).collect();
        assert!(
            positions.windows(2).all(|w| w[0] < w[1]),
            "{positions:?} in {all:?}"
        );
    }

    #[test]
    fn a_disabled_project_walk_drops_both_walks_and_keeps_the_rest() {
        let env = OpencodeConfigEnv {
            config_dir: Some("/extra".into()),
            disable_project: true,
            ..OpencodeConfigEnv::default()
        };
        let all = labels(&roots(env), "/p/q");
        assert!(!all.iter().any(|l| l.starts_with("/p")), "{all:?}");
        assert!(all.contains(&"/h/.opencode/opencode.json".to_owned()));
        assert!(all.contains(&"/extra/opencode.jsonc".to_owned()));
        assert!(all.contains(&"/g/opencode.json".to_owned()));
        assert!(all.contains(&"/m/opencode.json".to_owned()));
    }

    #[test]
    fn a_directory_already_listed_is_not_listed_again_and_a_relative_variable_is_unreadable() {
        // `~/.opencode` is also the project's `.opencode`: opencode's `unique` keeps the first.
        let mut roots = roots(OpencodeConfigEnv::default());
        roots.home_dir = "/p".into();
        let all = labels(&roots, "/p");
        let count = all
            .iter()
            .filter(|l| *l == "/p/.opencode/opencode.json")
            .count();
        assert_eq!(count, 1, "{all:?}");

        let env = OpencodeConfigEnv {
            config: Some("rel.json".into()),
            config_dir: Some("reldir".into()),
            ..OpencodeConfigEnv::default()
        };
        let relative: Vec<Layer> = layers(&super::tests::roots(env), Path::new("/p"))
            .into_iter()
            .filter(|layer| layer.source == LayerSource::Relative)
            .collect();
        assert_eq!(relative.len(), 2, "{relative:?}");
    }

    #[test]
    fn walk_reads_one_models_context_and_a_missing_key_masks_nothing() {
        let layer = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        let ctx = r#"{"provider": {"p": {"models": {"m": {"limit": {"context": 42}}}}}}"#;
        assert_eq!(walk(&layer(ctx), "p", "m"), Ok(Some(42)));
        assert_eq!(walk(&layer(ctx), "p", "other"), Ok(None));
        assert_eq!(walk(&layer(ctx), "q", "m"), Ok(None));
        assert_eq!(walk(&layer("{}"), "p", "m"), Ok(None));
        let renamed = r#"{"provider": {"p": {"models": {"m": {"name": "x"}}}}}"#;
        assert_eq!(walk(&layer(renamed), "p", "m"), Ok(None));
        let zero = r#"{"provider": {"p": {"models": {"m": {"limit": {"context": 0}}}}}}"#;
        assert_eq!(walk(&layer(zero), "p", "m"), Ok(Some(0)));
        for bad in [
            r#"{"provider": []}"#,
            r#"{"provider": {"p": {"models": {"m": {"limit": {"context": "9"}}}}}}"#,
            r#"{"provider": {"p": {"models": {"m": {"limit": {"context": -1}}}}}}"#,
            r#"{"provider": {"p": {"models": {"m": {"limit": {"context": 1.5}}}}}}"#,
        ] {
            assert_eq!(walk(&layer(bad), "p", "m"), Err(()), "{bad}");
        }
    }

    #[test]
    fn the_catalog_keeps_only_entries_with_a_limit_and_flags_a_wrong_type() {
        let map = parse_catalog(
            br#"{"a": {"models": {"x": {"limit": {"context": 7}}, "y": {"name": "n"},
                 "z": {"limit": {"context": "big"}}}}, "b": {"id": "b"}}"#,
        )
        .unwrap();
        assert_eq!(map["a"]["x"], Context::Val(7));
        assert_eq!(map["a"]["z"], Context::Wrong);
        assert!(!map["a"].contains_key("y"));
        assert!(!map.contains_key("b"));
        assert_eq!(parse_catalog(b"{"), Err(()));
        assert_eq!(parse_catalog(b"[]"), Err(()));
    }
}

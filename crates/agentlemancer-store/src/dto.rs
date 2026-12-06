//! The private, versioned on-disk shape of `state.json` (v1) and its mapping to and from
//! `TrackingState`. See the crate root docs for the pinned JSON shape and the strictness rules
//! this module enforces. Nothing here is exported: the schema is pinned by
//! `tests/state_file.rs` (fixture strings in, written bytes out), never by a type anyone
//! outside this crate may name.
//!
//! Pure mapping only — no filesystem I/O. `Store` owns reading the bytes and the atomic
//! temp-plus-rename write; this module only turns bytes into a `TrackingState` and back
//! (Pure Core, Imperative Shell).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{
    CardId, ChamberId, CryptId, HarnessKind, SessionId, Timestamp, TrackingState,
    TrackingStateParts,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{SCHEMA_VERSION, StoreError};

/// One `program` + `session` pair as written to disk — an object, never a joined string, so an
/// opaque session id containing any character survives.
///
/// `program` is the wire spelling of `state.json`'s per-card field; the concept is the
/// **Harness** (CONTEXT.md). It stays `program` here on purpose — this schema is a one-way door
/// (`ADR-0014`'s identifier sweep names it explicitly).
#[derive(Debug, Clone, Deserialize, Serialize)]
struct CardEntry {
    program: String,
    session: String,
}

/// One alias entry: a Card plus the user's local alias text.
///
/// `program`: the same wire-spelling note as [`CardEntry`]'s own field.
#[derive(Debug, Deserialize, Serialize)]
struct AliasEntry {
    program: String,
    session: String,
    alias: String,
}

/// One Crypt's Card order.
#[derive(Debug, Deserialize, Serialize)]
struct CardOrderEntry {
    group: String,
    cards: Vec<CardEntry>,
}

/// One seen mark: a Card plus the instant the operator last looked at it (`ADR-0029`).
///
/// `program`: the same wire-spelling note as [`CardEntry`]'s own field.
///
/// `at` is the raw millisecond stamp (`Timestamp::as_millis`) written as a JSON integer rather
/// than a formatted date: it is unvalidated, like every timestamp read off or written for another
/// program's clock, so a stamp predating the epoch or sitting in the future round-trips unchanged
/// instead of being clamped into a plausible one. A differently-typed `at` is `Corrupt`, the same
/// refusal every other v1 field gets.
#[derive(Debug, Deserialize, Serialize)]
struct SeenEntry {
    program: String,
    session: String,
    at: i64,
}

/// The full v1 document.
#[derive(Debug, Deserialize, Serialize)]
struct StateFileV1 {
    v: u32,
    tracked: Vec<CardEntry>,
    buried: Vec<CardEntry>,
    /// Which of `buried` the first-start adoption pass buried rather than the user
    /// (`ADR-0008`, `ADR-0011`).
    ///
    /// **Add-only, and optional on read**: every file written before this field existed simply
    /// has no key here, and `serde(default)` reads that as the empty set — which means "every
    /// burial in this file is the user's own choice". That is the deliberate safe default, and
    /// it is also *exactly* what an older agentlemancer does with a file that has the key: it ignores
    /// it and treats every burial as the user's. The safe default and the old-reader behaviour
    /// being the same rule is what makes this field add-only in substance and not just in name.
    ///
    /// Unlike every other v1 field, a missing one here is therefore **not** `Corrupt`: the
    /// strictness the rest of the schema has exists so a truncated file cannot silently unbury
    /// Cards, and defaulting this key can only ever make agentlemancer *more* conservative about a
    /// burial, never less.
    #[serde(default)]
    adopted: Vec<CardEntry>,
    aliases: Vec<AliasEntry>,
    group_order: Vec<String>,
    collapsed: Vec<String>,
    card_order: Vec<CardOrderEntry>,
    /// The head Cards whose **Lineage** fold the user opened (`ADR-0012`).
    ///
    /// **Add-only, and optional on read**, for exactly the reasons `adopted` is: a file written
    /// before this field existed has no key here, `serde(default)` reads that as the empty set,
    /// and the empty set means "every fold is collapsed" — which is also precisely what an older
    /// agentlemancer does with a file that *does* carry the key. The safe default and the old-reader
    /// behaviour being the same rule is what makes the field add-only in substance.
    ///
    /// A missing key here is therefore not `Corrupt` either. The worst it can do is show the user
    /// a fold they had opened as closed again, which is one keystroke away from repaired; nothing
    /// about it can hide a Card that was not already folded (`reconcile` Rule Ln decides *what*
    /// folds; this decides only whether the fold is open).
    #[serde(default)]
    lineage_expanded: Vec<CardEntry>,
    /// The per-Session **seen marks** (`ADR-0029`): for each Card, the latest instant the
    /// operator is known to have looked at it — the fact that makes a *later* turn-end edge
    /// `Done` and an earlier one not.
    ///
    /// **Add-only, optional on read, and omitted from the file when there is no mark.** An absent
    /// key and an empty array are one reading — no marks — and that reading is *seen* for every
    /// Card (A4): the deliberate safe default, because it shows no Done flood on a file written
    /// before this field existed, and it is exactly what an older agentlemancer makes of a file that
    /// does carry the key (it ignores the key and knows no marks). Defaulting can therefore only
    /// ever *suppress* a Done, never fabricate one, which is why a missing key here is not
    /// `Corrupt` while a missing `tracked` is.
    ///
    /// The key is not written at all while the map is empty — unlike `adopted`, which an empty
    /// value still writes. That keeps the bytes a pre-`seen` build wrote byte-identical under a
    /// save that changes nothing else: no new key, no rewritten file, no watcher woken for
    /// nothing. A mark is written only when a Done clears, and moves only forward; nothing in v1
    /// prunes a mark once written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    seen: Vec<SeenEntry>,
    /// The projects the operator added (`gentle project add`, `ADR-0031`): absolute, resolved paths.
    ///
    /// **Add-only, optional on read, and omitted when empty**, exactly as `seen` is: an absent key
    /// and an empty array are one reading — nothing added — which is also what an older agentlemancer
    /// makes of a file that carries the key. A duplicate is `Corrupt`, as `seen`'s are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    projects_added: Vec<String>,
    /// The projects the operator hid (`gentle project hide`, the header key, `ADR-0031`): absolute,
    /// resolved paths. The same add-only rules as `projects_added`; an older agentlemancer ignores the
    /// key and simply shows the project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    projects_hidden: Vec<String>,
    /// The worktrees the operator folded (`ADR-0037`, design R7): absolute worktree paths,
    /// written sorted. **Add-only, optional on read, and omitted when empty**, exactly as `seen`
    /// is: an absent key and an empty array are one reading — every worktree open — which is
    /// also what an older agentlemancer makes of a file that carries the key (it ignores the key and
    /// draws every worktree open). So a save that folds nothing leaves an Arc 17 file
    /// byte-identical. Never pruned: a path naming no worktree today folds nothing, and a
    /// worktree recreated at that path comes back folded. A duplicate is `Corrupt`, as the
    /// project keys' are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    folded_chambers: Vec<String>,
}

/// Parses `text` — the full contents of `state.json` at `path` — into a `TrackingState`.
///
/// The version is read and validated before anything else is touched, so a genuinely newer
/// file is reported as `StoreError::SchemaTooNew` rather than `StoreError::Corrupt`. Once the
/// version resolves to a version this build can place, every v1 field is required and strictly
/// typed: a missing or retyped field, an unrecognized Harness wire name, an empty session
/// id, or a duplicated identity are all `StoreError::Corrupt`. Unknown fields, at any level, are
/// silently ignored.
pub(crate) fn parse(text: &str, path: &Path) -> Result<TrackingState, StoreError> {
    let value: Value = serde_json::from_str(text).map_err(|error| StoreError::Corrupt {
        path: path.to_path_buf(),
        expected: "a JSON object with an integer `v` field".to_owned(),
        found: format!("{error}: {text}"),
    })?;

    let object = value.as_object().ok_or_else(|| StoreError::Corrupt {
        path: path.to_path_buf(),
        expected: "a JSON object with an integer `v` field".to_owned(),
        found: describe(&value),
    })?;

    let version_value = object.get("v").ok_or_else(|| StoreError::Corrupt {
        path: path.to_path_buf(),
        expected: "an integer `v` field naming the schema version".to_owned(),
        found: "no `v` field".to_owned(),
    })?;
    let version = read_version(version_value, path)?;

    if version == 0 {
        return Err(StoreError::Corrupt {
            path: path.to_path_buf(),
            expected: format!("a schema version between 1 and {SCHEMA_VERSION}"),
            found: "version 0, which no agentlemancer has ever written".to_owned(),
        });
    }
    if version > SCHEMA_VERSION {
        return Err(StoreError::SchemaTooNew {
            path: path.to_path_buf(),
            found: version,
            supported: SCHEMA_VERSION,
        });
    }

    // `version` is confirmed in 1..=SCHEMA_VERSION, and only v1 exists today.
    parse_v1(value, path)
}

/// Validates the raw `v` value is a schema version this build could ever place: an integer that
/// fits `u32`. Anything else (a string, a float, a negative number, a number too large for
/// `u32`, `null`) is `Corrupt` — distinct from a real too-new version, which is a valid `u32`
/// greater than `SCHEMA_VERSION`.
fn read_version(value: &Value, path: &Path) -> Result<u32, StoreError> {
    value
        .as_u64()
        .and_then(|raw| u32::try_from(raw).ok())
        .ok_or_else(|| StoreError::Corrupt {
            path: path.to_path_buf(),
            expected: "an integer `v` field that fits in 32 bits".to_owned(),
            found: describe(value),
        })
}

fn parse_v1(value: Value, path: &Path) -> Result<TrackingState, StoreError> {
    let dto: StateFileV1 = serde_json::from_value(value).map_err(|error| StoreError::Corrupt {
        path: path.to_path_buf(),
        expected: "a v1 state.json: `v`, `tracked`, `buried`, `aliases`, `group_order`, \
                   `collapsed`, `card_order`, each in the pinned shape"
            .to_owned(),
        found: error.to_string(),
    })?;
    let StateFileV1 {
        v,
        tracked,
        buried,
        adopted,
        aliases,
        group_order,
        collapsed,
        card_order,
        lineage_expanded,
        seen,
        projects_added,
        projects_hidden,
        folded_chambers,
    } = dto;
    let _ = v; // already validated by `parse` before the body was parsed at all

    let tracked = to_card_set(&tracked, path)?;
    let buried = to_card_set(&buried, path)?;
    let adopted = to_card_set(&adopted, path)?;
    let aliases = to_alias_map(&aliases, path)?;
    let group_order = group_order.into_iter().map(to_crypt_id).collect();
    let collapsed = to_crypt_set(&collapsed, path)?;
    let card_order = to_card_order_map(&card_order, path)?;
    let lineage_expanded = to_card_set(&lineage_expanded, path)?;
    let seen = to_seen_map(&seen, path)?;
    let crypts_added = to_project_set(&projects_added, "projects_added", path)?;
    let crypts_hidden = to_project_set(&projects_hidden, "projects_hidden", path)?;
    let folded_chambers = to_chamber_set(&folded_chambers, path)?;

    Ok(TrackingState::from_parts(TrackingStateParts {
        tracked,
        buried,
        adopted,
        aliases,
        group_order,
        collapsed,
        card_order,
        lineage_expanded,
        seen,
        crypts_added,
        crypts_hidden,
        folded_chambers,
    }))
}

/// One of the two project-path keys: each path listed at most once.
fn to_project_set(raw: &[String], key: &str, path: &Path) -> Result<BTreeSet<CryptId>, StoreError> {
    let mut set = BTreeSet::new();
    for project in raw {
        if !set.insert(to_crypt_id(project.clone())) {
            return Err(StoreError::Corrupt {
                path: path.to_path_buf(),
                expected: format!("each project listed at most once in {key}"),
                found: format!("duplicate {key} entry {project:?}"),
            });
        }
    }
    Ok(set)
}

/// `folded_chambers`: each worktree path listed at most once.
fn to_chamber_set(raw: &[String], path: &Path) -> Result<BTreeSet<ChamberId>, StoreError> {
    let mut set = BTreeSet::new();
    for chamber in raw {
        if !set.insert(ChamberId::new(PathBuf::from(chamber))) {
            return Err(StoreError::Corrupt {
                path: path.to_path_buf(),
                expected: "each worktree listed at most once in folded_chambers".to_owned(),
                found: format!("duplicate folded_chambers entry {chamber:?}"),
            });
        }
    }
    Ok(set)
}

fn to_crypt_id(raw: String) -> CryptId {
    CryptId::new(PathBuf::from(raw))
}

fn to_card_id(entry: &CardEntry, path: &Path) -> Result<CardId, StoreError> {
    if entry.session.is_empty() {
        return Err(StoreError::Corrupt {
            path: path.to_path_buf(),
            expected: "a non-empty session id".to_owned(),
            found: format!("an empty session id for harness {:?}", entry.program),
        });
    }
    let harness = HarnessKind::from_wire(&entry.program).ok_or_else(|| StoreError::Corrupt {
        path: path.to_path_buf(),
        expected: format!(
            "a recognized Harness wire name ({})",
            HarnessKind::ALL.map(HarnessKind::wire_name).join(", ")
        ),
        found: format!("unrecognized Harness {:?}", entry.program),
    })?;
    Ok(CardId {
        harness,
        session: SessionId::new(entry.session.clone()),
    })
}

fn to_card_set(entries: &[CardEntry], path: &Path) -> Result<BTreeSet<CardId>, StoreError> {
    let mut set = BTreeSet::new();
    for entry in entries {
        let id = to_card_id(entry, path)?;
        if !set.insert(id) {
            return Err(StoreError::Corrupt {
                path: path.to_path_buf(),
                expected: "each session listed at most once".to_owned(),
                found: format!(
                    "duplicate entry for harness {:?} session {:?}",
                    entry.program, entry.session
                ),
            });
        }
    }
    Ok(set)
}

fn to_alias_map(
    entries: &[AliasEntry],
    path: &Path,
) -> Result<BTreeMap<CardId, String>, StoreError> {
    let mut map = BTreeMap::new();
    for entry in entries {
        let id = to_card_id(
            &CardEntry {
                program: entry.program.clone(),
                session: entry.session.clone(),
            },
            path,
        )?;
        if map.insert(id, entry.alias.clone()).is_some() {
            return Err(StoreError::Corrupt {
                path: path.to_path_buf(),
                expected: "each session listed at most once in aliases".to_owned(),
                found: format!(
                    "duplicate alias entry for harness {:?} session {:?}",
                    entry.program, entry.session
                ),
            });
        }
    }
    Ok(map)
}

fn to_crypt_set(raw: &[String], path: &Path) -> Result<BTreeSet<CryptId>, StoreError> {
    let mut set = BTreeSet::new();
    for group in raw {
        if !set.insert(to_crypt_id(group.clone())) {
            return Err(StoreError::Corrupt {
                path: path.to_path_buf(),
                expected: "each group listed at most once".to_owned(),
                found: format!("duplicate group entry {group:?}"),
            });
        }
    }
    Ok(set)
}

fn to_card_order_map(
    entries: &[CardOrderEntry],
    path: &Path,
) -> Result<BTreeMap<CryptId, Vec<CardId>>, StoreError> {
    let mut map = BTreeMap::new();
    for entry in entries {
        let group = to_crypt_id(entry.group.clone());
        let cards = entry
            .cards
            .iter()
            .map(|card| to_card_id(card, path))
            .collect::<Result<Vec<_>, _>>()?;
        if map.insert(group, cards).is_some() {
            return Err(StoreError::Corrupt {
                path: path.to_path_buf(),
                expected: "each group listed at most once in card_order".to_owned(),
                found: format!("duplicate card_order entry for group {:?}", entry.group),
            });
        }
    }
    Ok(map)
}

/// The seen marks, keyed by Card.
///
/// Strict as every other v1 collection: an identity this build cannot place (an unrecognized
/// Harness wire name, an empty session id) is `Corrupt`, and one Card listed twice is `Corrupt`
/// rather than "last one wins" — two marks for one Session is a file no agentlemancer could have
/// written, and choosing between them would be a guess about which one the operator's attention
/// fell on. Unknown keys inside an entry are ignored, as everywhere in this schema.
fn to_seen_map(
    entries: &[SeenEntry],
    path: &Path,
) -> Result<BTreeMap<CardId, Timestamp>, StoreError> {
    let mut map = BTreeMap::new();
    for entry in entries {
        let id = to_card_id(
            &CardEntry {
                program: entry.program.clone(),
                session: entry.session.clone(),
            },
            path,
        )?;
        if map.insert(id, Timestamp::new(entry.at)).is_some() {
            return Err(StoreError::Corrupt {
                path: path.to_path_buf(),
                expected: "each session listed at most once in seen".to_owned(),
                found: format!(
                    "duplicate seen entry for harness {:?} session {:?}",
                    entry.program, entry.session
                ),
            });
        }
    }
    Ok(map)
}

/// A short, human-legible description of a JSON value's shape, for `Corrupt.found` when the
/// offending thing is a type or shape rather than specific text.
fn describe(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(_) | Value::Number(_) | Value::String(_) => value.to_string(),
        Value::Array(_) => format!("a JSON array: {value}"),
        Value::Object(_) => format!("a JSON object: {value}"),
    }
}

/// Serializes `state` into the deterministic v1 bytes `Store::save` writes: identical input
/// produces identical output, because the sets and maps it walks are already in the domain's
/// own `BTreeSet`/`BTreeMap` order.
///
/// `path` is used only to name the file in a raised `StoreError::Unrepresentable`.
///
/// # Errors
///
/// `StoreError::Unrepresentable` if a `CryptId`'s path is not valid UTF-8 — the one value this
/// schema cannot express.
pub(crate) fn to_bytes(state: &TrackingState, path: &Path) -> Result<Vec<u8>, StoreError> {
    let tracked = state.tracked().iter().map(from_card_id).collect();
    let buried = state.buried().iter().map(from_card_id).collect();
    let adopted = state.adopted().iter().map(from_card_id).collect();
    let aliases = state
        .aliases()
        .iter()
        .map(|(id, alias)| AliasEntry {
            program: id.harness.wire_name().to_owned(),
            session: id.session.as_str().to_owned(),
            alias: alias.clone(),
        })
        .collect();
    let group_order = state
        .group_order()
        .iter()
        .map(|group| from_crypt_id(group, path))
        .collect::<Result<Vec<_>, _>>()?;
    let collapsed = state
        .collapsed()
        .iter()
        .map(|group| from_crypt_id(group, path))
        .collect::<Result<Vec<_>, _>>()?;
    let card_order = state
        .card_order()
        .iter()
        .map(|(group, cards)| {
            Ok(CardOrderEntry {
                group: from_crypt_id(group, path)?,
                cards: cards.iter().map(from_card_id).collect(),
            })
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
    let lineage_expanded = state.lineage_expanded().iter().map(from_card_id).collect();
    let seen = state
        .seen_marks()
        .iter()
        .map(|(id, at)| SeenEntry {
            program: id.harness.wire_name().to_owned(),
            session: id.session.as_str().to_owned(),
            at: at.as_millis(),
        })
        .collect();
    let projects_added = state
        .crypts_added()
        .iter()
        .map(|crypt| from_crypt_id(crypt, path))
        .collect::<Result<Vec<_>, _>>()?;
    let projects_hidden = state
        .crypts_hidden()
        .iter()
        .map(|crypt| from_crypt_id(crypt, path))
        .collect::<Result<Vec<_>, _>>()?;
    // R8: `plan` refuses a fold whose path is not UTF-8, so this cannot fail on a fold the
    // user made; a non-UTF-8 entry could only come from a hand-built `TrackingState`.
    let folded_chambers = state
        .folded_chambers()
        .iter()
        .map(|chamber| {
            chamber
                .as_path()
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| StoreError::Unrepresentable {
                    path: path.to_path_buf(),
                    expected: "a UTF-8 worktree path".to_owned(),
                    found: chamber.as_path().display().to_string(),
                })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let dto = StateFileV1 {
        v: SCHEMA_VERSION,
        tracked,
        buried,
        adopted,
        aliases,
        group_order,
        collapsed,
        card_order,
        lineage_expanded,
        seen,
        projects_added,
        projects_hidden,
        folded_chambers,
    };

    serde_json::to_vec_pretty(&dto).map_err(|error| StoreError::Unrepresentable {
        path: path.to_path_buf(),
        expected: "a serializable v1 state document".to_owned(),
        found: error.to_string(),
    })
}

fn from_card_id(id: &CardId) -> CardEntry {
    CardEntry {
        program: id.harness.wire_name().to_owned(),
        session: id.session.as_str().to_owned(),
    }
}

fn from_crypt_id(id: &CryptId, path: &Path) -> Result<String, StoreError> {
    id.as_path()
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| StoreError::Unrepresentable {
            path: path.to_path_buf(),
            expected: "a UTF-8 group folder path".to_owned(),
            found: id.as_path().display().to_string(),
        })
}

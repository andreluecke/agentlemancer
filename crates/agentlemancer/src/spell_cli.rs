//! `gentle spell new <name>` and `gentle spell check [<file>]` (ADR-0057): the passive reference
//! file, and the shared checker's findings on stdout — never a Spell run, never a flag.

use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::InertText;
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::spell::catalog::{CatalogGeneration, KeyClaim};
use agentlemancer_core::spell::check::{Finding, Problem, sort_findings};
use agentlemancer_core::spell::{
    SpellEntry, SpellHeader, SpellId, SpellRefusal, SpellbookSnapshot, doctor_escape,
    is_spell_file_name, read_header,
};
use agentlemancer_system::spell::read_head;

use crate::spell_catalog::{CatalogScan, record, scan};
use crate::spell_check::{ProcessGit, check_scanned, read_scanned};
use crate::{config, paths};

/// The reference `spell new` writes: every line a comment (ADR-0057).
const REFERENCE: &str = include_str!("spell_reference.txt");

fn inert(text: &str) -> String {
    InertText::from_untrusted(text).as_str().to_owned()
}

fn shown(path: &Path) -> String {
    inert(&path.to_string_lossy())
}

/// Runs `gentle spell new <name>`: `<name>.toml` in the spells folder, created exclusively.
///
/// # Errors
///
/// A folder that cannot be made, a file that exists, or a write that failed — each said with what
/// is on disk now.
pub(crate) fn new(name: &str) -> anyhow::Result<()> {
    let dir = paths::spells_dir()?;
    let path = dir.join(format!("{name}.toml"));
    if let Err(error) = std::fs::create_dir_all(&dir) {
        anyhow::bail!(
            "could not create the spells folder {}: {} — nothing was written",
            shown(&dir),
            inert(&error.to_string())
        );
    }
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => anyhow::bail!(
            "{} already exists — nothing was written; pick another name or edit that file",
            shown(&path)
        ),
        Err(error) => anyhow::bail!(
            "could not write {}: {}",
            shown(&path),
            inert(&error.to_string())
        ),
    };
    if let Err(error) = file.write_all(REFERENCE.as_bytes()) {
        anyhow::bail!(
            "could not write {}: {}; {} exists now and may be incomplete — remove it before trying \
             again",
            shown(&path),
            inert(&error.to_string()),
            shown(&path)
        );
    }
    let _ = writeln!(crate::terminal::stdout(), "{}", shown(&path));
    Ok(())
}

/// Runs `gentle spell check [<file>]`; `Ok(true)` when there is nothing to report.
///
/// # Errors
///
/// A configuration that cannot be read (only its presentation is used).
pub(crate) fn check(file: Option<&Path>) -> anyhow::Result<bool> {
    let words = config::load(&paths::config_path()?)?.config.words();
    let mut out = crate::terminal::stdout();
    let mut clean = true;
    let mut say = |line: String| {
        clean = false;
        let _ = writeln!(out, "{line}");
    };
    let dir = paths::spells_dir()?;
    let scanned = scan(&dir, words, CatalogGeneration::ZERO.next());
    if let Some(file) = file {
        check_one(file, &dir, &scanned, words, &mut say);
    } else {
        match &scanned.catalog.snapshot {
            SpellbookSnapshot::Absent { .. } => {}
            SpellbookSnapshot::Refused(refusal) => say(refused_line(&dir, refusal, words)),
            SpellbookSnapshot::Present { entries, .. } => {
                for entry in entries {
                    check_entry(entry, &scanned, words, &mut say);
                }
            }
        }
    }
    Ok(clean)
}

/// The line both forms of `check` print for a spells folder that could not be listed: the folder
/// and the refusal's words.
fn refused_line(dir: &Path, refusal: &SpellRefusal, words: Words) -> String {
    format!("{}: {}", shown(dir), refusal.full_in(words))
}

/// One discovered row, checked as discovery classified it.
fn check_entry(
    entry: &SpellEntry,
    scanned: &CatalogScan,
    words: Words,
    say: &mut dyn FnMut(String),
) {
    let path = entry.id.as_path();
    let shown_path = shown(path);
    if let Some(refusal) = &entry.refusal {
        match refusal {
            SpellRefusal::BadHeader { problem, .. } => {
                say(format!("{shown_path}: {}", problem.words()));
            }
            other => say(format!("{shown_path}: {}", other.full_in(words))),
        }
        return;
    }
    if entry.header == SpellHeader::File
        && let (Some(read), Some(record)) = (
            scanned.read.get(&entry.id),
            scanned.catalog.files.get(&entry.id),
        )
    {
        for finding in check_scanned(path, read, record, &ProcessGit).findings {
            say(finding.render(&shown_path, words));
        }
    }
}

/// `path` made absolute lexically: a relative path joined to the working directory, `.` components
/// dropped; `..` and symlinks are not resolved.
fn lexically_absolute(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| path.to_path_buf(), |cwd| cwd.join(path))
    };
    joined
        .components()
        .filter(|component| !matches!(component, std::path::Component::CurDir))
        .collect()
}

/// An explicit `<file>`, classified as discovery would classify it.
fn check_one(
    path: &Path,
    dir: &Path,
    scanned: &CatalogScan,
    words: Words,
    say: &mut dyn FnMut(String),
) {
    let shown_path = shown(path);
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) => {
            say(format!(
                "{shown_path}: cannot be read: {} — check the path",
                inert(&error.to_string())
            ));
            return;
        }
    };
    if !metadata.is_file() {
        say(format!(
            "{shown_path}: is not a regular file — a Spell is a file"
        ));
        return;
    }
    let name = path.file_name().map(doctor_escape).unwrap_or_default();
    if metadata.mode() & 0o111 != 0 {
        if let Err(problem) = read_header(&read_head(path)) {
            say(format!("{shown_path}: {}", problem.words()));
        }
    } else if is_spell_file_name(&name) {
        check_spell_file(path, &shown_path, dir, scanned, words, say);
    } else {
        say(format!(
            "{shown_path}: is neither a Spell file (<name>.toml) nor an executable Spell — rename it \
             to end in .toml or make it executable"
        ));
    }
}

/// One Spell file named on the command line: read now, compared with the spells folder's claims. The
/// argument is a catalog entry when it equals an entry's identity (lexically), and then only that
/// entry is excluded; anything else is a draft judged against every entry.
fn check_spell_file(
    path: &Path,
    shown_path: &str,
    dir: &Path,
    scanned: &CatalogScan,
    words: Words,
    say: &mut dyn FnMut(String),
) {
    let own_read = read_scanned(path);
    let id = SpellId::new(lexically_absolute(path));
    let mut record = record(&SpellId::new(path.to_path_buf()), &own_read);
    if let KeyClaim::Claims { key, line } = record.claim {
        let exclude = scanned.catalog.files.contains_key(&id).then_some(&id);
        let others = scanned.catalog.other_claimants(key, exclude);
        if !others.is_empty() {
            record
                .findings
                .push(Finding::at(line, Problem::KeyClaimedTwice { key, others }));
            sort_findings(&mut record.findings);
        }
    }
    for finding in check_scanned(path, &own_read, &record, &ProcessGit).findings {
        say(finding.render(shown_path, words));
    }
    // A file that claims a key is compared with the folder's entries; when the folder could not be
    // listed they are unobserved, not absent (D-21).
    if let (KeyClaim::Claims { .. }, SpellbookSnapshot::Refused(refusal)) =
        (record.claim, &scanned.catalog.snapshot)
    {
        say(refused_line(dir, refusal, words));
    }
}

//! The Spell catalog's imperative half (ADR-0058): one scan of the spells folder
//! that reads every Spell file once — the key, the glyph, the definition and the witness all come from
//! that one read — and the visible catalog's refresh, off the UI thread and off the tick. A scan runs
//! no git, no process and no mux: directory listing, followed metadata and bounded non-blocking file
//! reads only.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use agentlemancer_core::lexicon::Words;
use agentlemancer_core::spell::catalog::{
    CatalogDemand, CatalogFile, CatalogGeneration, FallbackWhy, FileDetail, GlyphSlot, KeyClaim,
    SpellCatalog, SpellKey, SpellRevision, refresh_due,
};
use agentlemancer_core::spell::check::{Finding, Problem, Wanted, sort_findings};
use agentlemancer_core::spell::fixed::FixedCheck;
use agentlemancer_core::spell::{SpellHeader, SpellId, SpellbookSnapshot, doctor_escape};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_system::spell::{FilesystemSpellDirectory, discover};
use agentlemancer_ui::{BarSlot, bar_slots};

use crate::poll::Wake;
use crate::spell_check::{ScannedFile, read_scanned};

/// What a scan found: the catalog and, per Spell file, the one read it came from.
pub(crate) struct CatalogScan {
    /// The catalog every reader draws.
    pub(crate) catalog: SpellCatalog,
    /// The read of each Spell file the catalog's record of it was built from.
    pub(crate) read: BTreeMap<SpellId, ScannedFile>,
}

/// What the one read of a Spell file says beyond its record: its Step kinds in order (empty when it did
/// not read) and its content revision (`ADR-0058`).
pub(crate) fn detail(scanned: &ScannedFile) -> FileDetail {
    let definition = scanned
        .outcome
        .as_ref()
        .ok()
        .and_then(|fixed| fixed.definition.as_ref());
    let problem = scanned
        .outcome
        .as_ref()
        .err()
        .map(|problem| format!("{problem:?}"));
    FileDetail {
        steps: definition.map_or_else(Vec::new, |definition| {
            definition
                .steps
                .iter()
                .map(agentlemancer_core::spell::definition::StepDeclaration::kind)
                .collect()
        }),
        revision: SpellRevision::of(
            &scanned.witness.bytes,
            scanned.witness.regular_non_executable,
            problem.as_deref(),
        ),
    }
}

/// The catalog record of one Spell file read once (`F67` is added when the catalog is assembled).
pub(crate) fn record(id: &SpellId, scanned: &ScannedFile) -> CatalogFile {
    let file = id.file_name().map(doctor_escape).unwrap_or_default();
    let fixed: Option<&FixedCheck> = scanned.outcome.as_ref().ok();
    let definition = fixed.and_then(|fixed| fixed.definition.as_ref());
    let wrong_typed = |field: &str| {
        fixed.is_some_and(|fixed| {
            fixed.findings.iter().any(|finding| {
                matches!(&finding.problem, Problem::WrongType { field: found, wanted: Wanted::Integer | Wanted::String } if found == field)
            })
        })
    };
    let claim = match (definition, fixed) {
        (Some(definition), _) => match &definition.key {
            Some(key) => SpellKey::new(key.value).map_or(
                KeyClaim::Invalid {
                    value: Some(key.value),
                },
                |digit| KeyClaim::Claims {
                    key: digit,
                    line: key.line,
                },
            ),
            None if wrong_typed("key") => KeyClaim::Invalid { value: None },
            None => KeyClaim::NoKey,
        },
        (None, _) => KeyClaim::Unread,
    };
    let mut findings: Vec<Finding> = fixed.map_or_else(
        || match &scanned.outcome {
            Err(problem) => vec![Finding {
                line: None,
                problem: problem.clone(),
            }],
            Ok(_) => Vec::new(),
        },
        |fixed| fixed.findings.clone(),
    );
    let glyph = match definition {
        None => GlyphSlot::Fallback(FallbackWhy::Unread),
        Some(definition) => match &definition.glyph {
            Some(glyph) => match agentlemancer_ui::judge_glyph(&glyph.value) {
                Ok(judged) => GlyphSlot::Own(judged),
                Err(refusal) => {
                    findings.push(Finding::at(
                        glyph.line,
                        Problem::GlyphRefused {
                            raw: glyph.value.clone(),
                            refusal,
                        },
                    ));
                    GlyphSlot::Fallback(FallbackWhy::Refused(refusal))
                }
            },
            None if wrong_typed("glyph") => GlyphSlot::Fallback(FallbackWhy::Unread),
            None => GlyphSlot::Fallback(FallbackWhy::NoneSet),
        },
    };
    sort_findings(&mut findings);
    CatalogFile {
        id: id.clone(),
        file,
        name: definition.map(|definition| definition.name.clone()),
        claim,
        glyph,
        inputs: definition.map_or(0, |definition| definition.inputs.len()),
        findings,
    }
}

/// One scan of `spells_dir`: the listing, then every Spell file read once.
pub(crate) fn scan(spells_dir: &Path, words: Words, generation: CatalogGeneration) -> CatalogScan {
    let snapshot = discover(spells_dir, words, &mut FilesystemSpellDirectory);
    let mut files = Vec::new();
    let mut details = BTreeMap::new();
    let mut read = BTreeMap::new();
    if let SpellbookSnapshot::Present { entries, .. } = &snapshot {
        for entry in entries {
            if entry.header == SpellHeader::File {
                let scanned = read_scanned(entry.id.as_path());
                files.push(record(&entry.id, &scanned));
                details.insert(entry.id.clone(), detail(&scanned));
                read.insert(entry.id.clone(), scanned);
            }
        }
    }
    CatalogScan {
        catalog: SpellCatalog::assemble(generation, snapshot, files).with_details(details),
        read,
    }
}

/// A refresh scan's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CatalogAnswer {
    /// The scan's ordinal.
    pub(crate) generation: CatalogGeneration,
    /// What it found.
    pub(crate) catalog: SpellCatalog,
}

/// One scan of the spells folder: what the refresh thread runs (a test swaps it).
type Scanner = Arc<dyn Fn(&Path, Words, CatalogGeneration) -> CatalogScan + Send + Sync>;

/// The visible refresh's scheduling: one scan in flight, asked for by the tick (`ADR-0058`). The
/// one place the opening and cadence rules live.
pub(crate) struct CatalogRefresh {
    in_flight: Option<(CatalogGeneration, JoinHandle<()>)>,
    /// A scan is wanted: the first, a rise of the demand from nothing to the bar, or the cadence.
    pending: bool,
    /// A Full scan is owed: the demand rose to `Full` (an **opening** of the Spellbook or `?`).
    pending_full: bool,
    last_requested: Option<ElapsedMillis>,
    was_demand: CatalogDemand,
    scanner: Scanner,
}

impl CatalogRefresh {
    pub(crate) fn new() -> Self {
        Self::with_scanner(Arc::new(scan))
    }

    fn with_scanner(scanner: Scanner) -> Self {
        Self {
            in_flight: None,
            // The first scan is wanted at start, so a first `S` finds a catalog.
            pending: true,
            pending_full: false,
            last_requested: None,
            was_demand: CatalogDemand::None,
            scanner,
        }
    }

    /// The tick's and every key's call: starts a scan when one is wanted — the first, an opening, a
    /// bar that just became drawable, or the cadence — never while another is in flight.
    ///
    /// - **Opening** (D-a): a rise of `demand` **to `Full`** owes a Full scan; a rise from `None` to
    ///   `Bar` wants one; any fall wants nothing.
    /// - **Cadence** (D-b): [`refresh_due`].
    /// - **Mode** (D-c): Full when a Full scan is owed or the demand is `Full`, else Bar. Only a Bar
    ///   scan may end without a wake — when its bar slots equal `installed()`'s (D-21).
    /// - **An opening during a scan** (D-d): the flying scan is never counted as its answer; the next
    ///   call after it is reaped starts the Full scan.
    pub(crate) fn pump(
        &mut self,
        demand: CatalogDemand,
        now: ElapsedMillis,
        (spells_dir, words, wake): (&Path, Words, &Sender<Wake>),
        next_generation: &mut dyn FnMut() -> CatalogGeneration,
        installed: &mut dyn FnMut() -> Option<Vec<BarSlot>>,
    ) {
        if self
            .in_flight
            .as_ref()
            .is_some_and(|(_, handle)| handle.is_finished())
        {
            // A thread that ended without answering — a silent scan, or one that was lost — leaves the
            // installed catalog as the last observation; the next due tick asks again (no notice).
            if let Some((_, handle)) = self.in_flight.take() {
                let _ = handle.join();
            }
        }
        if demand > self.was_demand {
            if demand == CatalogDemand::Full {
                self.pending_full = true;
            } else if self.was_demand == CatalogDemand::None {
                self.pending = true;
            }
        }
        self.was_demand = demand;
        if refresh_due(self.last_requested, now, demand) {
            self.pending = true;
        }
        if !(self.pending || self.pending_full) || self.in_flight.is_some() {
            return;
        }
        let full = self.pending_full || demand == CatalogDemand::Full;
        self.pending = false;
        if full {
            self.pending_full = false;
        }
        self.last_requested = Some(now);
        let generation = next_generation();
        let known = if full { None } else { installed() };
        let (dir, wake, run_scan) = (spells_dir.to_path_buf(), wake.clone(), self.scanner.clone());
        let started = std::thread::Builder::new()
            .name("agentlemancer-spell-catalog".to_owned())
            .spawn(move || {
                let scanned = run_scan(&dir, words, generation);
                // A Bar scan that changes nothing the bar draws is not a wake: the run loop draws after
                // every wake and the settled cockpit must draw nothing by itself.
                if !full && known.is_some_and(|known| known == bar_slots(&scanned.catalog)) {
                    return;
                }
                let _ = wake.send(Wake::SpellCatalog(Box::new(CatalogAnswer {
                    generation,
                    catalog: scanned.catalog,
                })));
            });
        if let Ok(handle) = started {
            self.in_flight = Some((generation, handle));
        }
    }

    /// An answer landed: the scan it belongs to is no longer in flight.
    pub(crate) fn answered(&mut self, generation: CatalogGeneration) {
        if self
            .in_flight
            .as_ref()
            .is_some_and(|(flying, _)| *flying == generation)
            && let Some((_, handle)) = self.in_flight.take()
        {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp() -> tempfile::TempDir {
        match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir: {error}"),
        }
    }

    fn write(dir: &Path, name: &str, body: &str) {
        assert!(fs::write(dir.join(name), body).is_ok(), "writing {name}");
    }

    fn spell(name: &str, extra: &str) -> String {
        format!(
            "version = 1\nname = \"{name}\"\n{extra}\n[[steps]]\nkind = \"run\"\ncommand = \"true\"\n"
        )
    }

    #[test]
    fn one_scan_reads_key_glyph_and_name_and_marks_a_claim_made_twice() {
        let dir = temp();
        write(
            dir.path(),
            "a.toml",
            &spell("Alpha", "key = 3\nglyph = \"🔥\"\n"),
        );
        write(
            dir.path(),
            "b.toml",
            &spell("Beta", "key = 3\nglyph = \"ab\"\n"),
        );
        write(dir.path(), "broken.toml", "version = 1\nkey = 3\n[[steps\n");
        let scanned = scan(
            dir.path(),
            Words::Necromancer,
            CatalogGeneration::ZERO.next(),
        );
        let files = &scanned.catalog.files;
        let a = &files[&SpellId::new(dir.path().join("a.toml"))];
        assert_eq!(
            a.name
                .as_ref()
                .map(agentlemancer_core::spell::SpellName::as_str),
            Some("Alpha")
        );
        assert!(a.fatal() && a.claimed_twice().is_some());
        assert!(matches!(a.glyph, GlyphSlot::Own(_)));
        let b = &files[&SpellId::new(dir.path().join("b.toml"))];
        assert!(matches!(
            b.glyph,
            GlyphSlot::Fallback(FallbackWhy::Refused(_))
        ));
        let broken = &files[&SpellId::new(dir.path().join("broken.toml"))];
        assert_eq!(
            broken.claim,
            KeyClaim::Unread,
            "an unparsed file claims nothing"
        );
        assert_eq!(scanned.read.len(), 3);
    }

    #[test]
    fn a_key_that_is_not_an_integer_or_not_in_range_is_invalid_not_a_claim() {
        let dir = temp();
        write(dir.path(), "ten.toml", &spell("Ten", "key = 10\n"));
        write(
            dir.path(),
            "word.toml",
            &spell("Word", "key = \"x\"\nglyph = 7\n"),
        );
        let scanned = scan(
            dir.path(),
            Words::Necromancer,
            CatalogGeneration::ZERO.next(),
        );
        let ten = &scanned.catalog.files[&SpellId::new(dir.path().join("ten.toml"))];
        assert_eq!(ten.claim, KeyClaim::Invalid { value: Some(10) });
        let word = &scanned.catalog.files[&SpellId::new(dir.path().join("word.toml"))];
        assert_eq!(word.claim, KeyClaim::Invalid { value: None });
        assert_eq!(word.glyph, GlyphSlot::Fallback(FallbackWhy::Unread));
    }

    #[test]
    fn a_folder_that_cannot_be_listed_is_a_refused_catalog_not_an_empty_one() {
        let dir = temp();
        write(dir.path(), "file", "not a folder");
        let scanned = scan(
            &dir.path().join("file"),
            Words::Necromancer,
            CatalogGeneration::ZERO.next(),
        );
        assert!(matches!(
            scanned.catalog.folder(),
            agentlemancer_core::spell::catalog::FolderObservation::Unreadable(_)
        ));
        assert!(scanned.catalog.files.is_empty());
    }

    // ---- the refresh's pump: openings, cadence and the silent bar scan (`ADR-0058`) -----------------

    use std::sync::mpsc::{Receiver, channel};
    use std::sync::{Condvar, Mutex};

    /// A closed-until-opened gate a test scanner waits on.
    #[derive(Default)]
    struct Gate {
        open: Mutex<bool>,
        changed: Condvar,
    }

    impl Gate {
        fn release(&self) {
            if let Ok(mut open) = self.open.lock() {
                *open = true;
            }
            self.changed.notify_all();
        }

        fn wait(&self) {
            if let Ok(mut open) = self.open.lock() {
                while !*open {
                    open = match self.changed.wait(open) {
                        Ok(open) => open,
                        Err(_) => return,
                    };
                }
            }
        }
    }

    struct Rig {
        dir: tempfile::TempDir,
        refresh: CatalogRefresh,
        wake: Sender<Wake>,
        wakes: Receiver<Wake>,
        installed: Option<Vec<BarSlot>>,
        counter: u64,
        installed_asked: usize,
    }

    impl Rig {
        fn new(gate: Option<Arc<Gate>>) -> Self {
            let (wake, wakes) = channel();
            let scanner: Scanner = Arc::new(move |dir, words, generation| {
                if let Some(gate) = &gate {
                    gate.wait();
                }
                scan(dir, words, generation)
            });
            Self {
                dir: temp(),
                refresh: CatalogRefresh::with_scanner(scanner),
                wake,
                wakes,
                installed: None,
                counter: 0,
                installed_asked: 0,
            }
        }

        fn pump(&mut self, demand: CatalogDemand, at: u64) {
            let counter = &mut self.counter;
            let installed = &self.installed;
            let asked = &mut self.installed_asked;
            self.refresh.pump(
                demand,
                ElapsedMillis::new(at),
                (self.dir.path(), Words::Necromancer, &self.wake),
                &mut || {
                    *counter += 1;
                    CatalogGeneration::from_counter(*counter)
                },
                &mut || {
                    *asked += 1;
                    installed.clone()
                },
            );
        }

        /// Waits for the scan in flight to end (a yield loop, never a sleep).
        fn settle(&self) {
            if let Some((_, handle)) = &self.refresh.in_flight {
                while !handle.is_finished() {
                    std::thread::yield_now();
                }
            }
        }

        /// What the shell does with an answer: the scan is no longer in flight and the catalog is
        /// installed. `None` when the scan ended silent.
        fn answer(&mut self) -> Option<SpellCatalog> {
            self.settle();
            match self.wakes.try_recv() {
                Ok(Wake::SpellCatalog(answer)) => {
                    self.refresh.answered(answer.generation);
                    self.installed = Some(bar_slots(&answer.catalog));
                    Some(answer.catalog)
                }
                Ok(_) => panic!("only a catalog answer is sent here"),
                Err(_) => None,
            }
        }

        fn keyed(&self, name: &str, key: u8) {
            write(
                self.dir.path(),
                name,
                &spell(name, &format!("key = {key}\n")),
            );
        }
    }

    #[test]
    fn an_opening_over_a_visible_bar_scans_again_though_the_cadence_is_not_due() {
        let mut rig = Rig::new(None);
        rig.keyed("one.toml", 1);
        rig.pump(CatalogDemand::Bar, 0);
        assert!(
            rig.answer().is_some(),
            "the first scan answers: nothing was installed"
        );
        rig.pump(CatalogDemand::Bar, 2_000);
        assert!(
            rig.answer().is_none(),
            "an unchanged bar: the scan ends silent, no wake"
        );
        write(rig.dir.path(), "notes.toml", &spell("Notes", ""));
        rig.pump(CatalogDemand::Bar, 2_010);
        rig.settle();
        assert!(
            rig.refresh.in_flight.is_none() || rig.answer().is_none(),
            "no opening, no scan"
        );
        rig.pump(CatalogDemand::Full, 2_020);
        let opened = rig.answer().map(|catalog| catalog.files.len());
        assert_eq!(
            opened,
            Some(2),
            "only the opening can have started this scan: it sees the unkeyed file"
        );
    }

    #[test]
    fn a_bar_scan_that_changes_a_slot_answers() {
        let mut rig = Rig::new(None);
        rig.keyed("one.toml", 1);
        rig.pump(CatalogDemand::Bar, 0);
        assert!(rig.answer().is_some());
        rig.keyed("two.toml", 2);
        rig.pump(CatalogDemand::Bar, 2_000);
        assert!(rig.answer().is_some(), "a new slot is a wake");
        rig.keyed("one.toml", 3);
        rig.pump(CatalogDemand::Bar, 4_000);
        assert!(rig.answer().is_some(), "a changed key is a wake");
    }

    #[test]
    fn an_opening_during_a_scan_is_never_lost_whatever_the_scan_decides() {
        for settled_catalog in [false, true] {
            let gate = Arc::new(Gate::default());
            let mut rig = Rig::new(Some(gate.clone()));
            rig.keyed("one.toml", 1);
            if settled_catalog {
                // An installed catalog equal to what the scan will find: the flying scan will be silent.
                let known = scan(
                    rig.dir.path(),
                    Words::Necromancer,
                    CatalogGeneration::ZERO.next(),
                );
                rig.installed = Some(bar_slots(&known.catalog));
            }
            rig.pump(CatalogDemand::Bar, 0);
            let flying = rig
                .refresh
                .in_flight
                .as_ref()
                .map(|(generation, _)| *generation);
            rig.pump(CatalogDemand::Full, 10);
            assert_eq!(
                rig.refresh
                    .in_flight
                    .as_ref()
                    .map(|(generation, _)| *generation),
                flying,
                "nothing starts while one scan flies"
            );
            assert!(rig.refresh.pending_full, "the opening is kept");
            gate.release();
            rig.settle();
            if settled_catalog {
                assert!(rig.answer().is_none(), "the flying scan stayed silent");
            } else {
                assert!(rig.answer().is_some(), "the first scan answered");
            }
            rig.pump(CatalogDemand::Full, 20);
            assert!(!rig.refresh.pending_full, "the Full scan took the opening");
            assert!(
                rig.answer().is_some(),
                "a Full scan always answers (installed catalog: {settled_catalog})"
            );
        }
    }

    #[test]
    fn no_opening_and_no_cadence_start_no_scan() {
        let mut rig = Rig::new(None);
        rig.keyed("one.toml", 1);
        rig.pump(CatalogDemand::Bar, 0);
        assert!(rig.answer().is_some());
        for at in [100, 1_000, 1_999] {
            rig.pump(CatalogDemand::Bar, at);
            assert!(
                rig.refresh.in_flight.is_none(),
                "Bar → Bar inside the cadence at {at}"
            );
        }
        rig.pump(CatalogDemand::Full, 3_000);
        assert!(rig.answer().is_some(), "the opening scans");
        rig.pump(CatalogDemand::Bar, 3_100);
        assert!(
            rig.refresh.in_flight.is_none(),
            "Full → Bar (an overlay closing) starts nothing"
        );
        rig.pump(CatalogDemand::None, 9_000);
        assert!(rig.refresh.in_flight.is_none(), "no demand, no scan");
    }

    #[test]
    fn full_none_full_is_two_openings() {
        let mut rig = Rig::new(None);
        rig.keyed("one.toml", 1);
        rig.pump(CatalogDemand::Full, 0);
        assert!(rig.answer().is_some());
        rig.pump(CatalogDemand::None, 10);
        rig.pump(CatalogDemand::Full, 20);
        assert!(
            rig.answer().is_some(),
            "the second opening scans though the cadence is not due"
        );
    }
}

//! The shared checker's imperative half (ADR-0057): bytes to a definition and its findings for the
//! cockpit's cast, `gentle spell check` and doctor. The pure checks are core's; what needs a process —
//! the repository a `repo` names, git's verdict on a branch name, the login-shell composer — is
//! asked here, through [`Git`], and judged by core's rules again so every gate speaks with one
//! wording. Nothing here executes a Spell.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use agentlemancer_core::spell::SpellId;
use agentlemancer_core::spell::cast::{DefinitionWitness, SpellFileSummary};
use agentlemancer_core::spell::catalog::{CatalogFile, GlyphSlot, KeyClaim};
use agentlemancer_core::spell::check::{
    BranchAnswer, Finding, Problem, branch_problem, sort_findings,
};
use agentlemancer_core::spell::definition::{SpellDefinition, StepBody};
use agentlemancer_core::spell::document::DocumentReading;
use agentlemancer_core::spell::fixed::{
    FixedCheck, branch_findings, branch_names, check_answers, check_document,
};
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_system::spell::{SpellFileReading, read_spell_file};
use agentlemancer_system::worktree_probe::WorktreeProbe;

use crate::spell_file::read_document;

/// What the checker asks of git.
pub(crate) trait Git {
    /// The main checkout of the repository at `repo` (already absolute), or why there is none.
    fn main_checkout(&self, repo: &Path) -> Result<PathBuf, String>;
    /// `git check-ref-format --branch <name>` from `root`.
    fn branch(&self, root: &Path, name: &str) -> BranchAnswer;
}

/// The production [`Git`]: the user's own `git` on `PATH`, read-only.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ProcessGit;

impl Git for ProcessGit {
    fn main_checkout(&self, repo: &Path) -> Result<PathBuf, String> {
        let canonical = std::fs::canonicalize(repo).map_err(|error| error.to_string())?;
        let probe = WorktreeProbe::for_process();
        match RepoProbe::on_path().resolve(&canonical) {
            Ok(Some(info)) => match probe.is_bare_hub(
                &info.root,
                agentlemancer_core::tick_schedule::ElapsedMillis::new(0),
            ) {
                Ok(false) => Ok(info.root),
                Ok(true) => Err("it is a bare repository with no main checkout".to_owned()),
                Err(failure) => Err(failure.found),
            },
            Ok(None) => Err("it is not in a git repository".to_owned()),
            Err(error) => Err(error.to_string()),
        }
    }

    fn branch(&self, root: &Path, name: &str) -> BranchAnswer {
        match RepoProbe::on_path().check_branch_name(root, name) {
            Ok(true) => BranchAnswer::Valid,
            Ok(false) => BranchAnswer::Invalid,
            Err(error) => BranchAnswer::Unavailable(error.to_string()),
        }
    }
}

/// One checked Spell file.
#[derive(Debug, Clone)]
pub(crate) struct FileCheck {
    /// What the file declares, when TOML read it (it may still have findings).
    pub(crate) definition: Option<SpellDefinition>,
    /// Every finding, in line order.
    pub(crate) findings: Vec<Finding>,
    /// What was read.
    pub(crate) witness: DefinitionWitness,
    /// The branch names git was asked about at the fixed gate.
    pub(crate) asked: BTreeSet<String>,
    /// The file's Key claim as the scan read it.
    pub(crate) claim: KeyClaim,
    /// The file's glyph as the slot draws it.
    pub(crate) glyph: GlyphSlot,
}

impl FileCheck {
    /// Whether any finding keeps the Spell from being cast: a refused glyph (F68) does not, ✧ is drawn.
    pub(crate) fn fatal(&self) -> bool {
        self.findings.iter().any(|finding| finding.problem.fatal())
    }

    /// The owned row doctor and the Spellbook read.
    pub(crate) fn summary(&self, file: &str) -> SpellFileSummary {
        SpellFileSummary {
            file: file.to_owned(),
            name: self
                .definition
                .as_ref()
                .map(|definition| definition.name.clone()),
            steps: self
                .definition
                .as_ref()
                .map_or(0, |definition| definition.steps.len()),
            inputs: self
                .definition
                .as_ref()
                .map_or(0, |definition| definition.inputs.len()),
            findings: self.findings.clone(),
            claim: self.claim,
            glyph: self.glyph.clone(),
        }
    }
}

/// A `repo` path as the cast resolves it: absolute kept, relative joined to the spells folder.
pub(crate) fn resolve_repo(spells_dir: &Path, value: &str) -> PathBuf {
    let path = Path::new(value);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        spells_dir.join(path)
    }
}

/// The folder a Spell file's relative `repo` paths and default git root are judged from: the
/// file's parent made absolute against the invoking working directory, so a bare `x.toml`
/// (whose parent is the empty path) and `./x.toml` check alike. The diagnostic identity of the
/// file stays the path as given.
fn base_dir(path: &Path) -> PathBuf {
    std::path::absolute(path)
        .ok()
        .and_then(|absolute| absolute.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// One read of a Spell file: the witness and either the pure gate's verdict or why it did not read.
#[derive(Debug, Clone)]
pub(crate) struct ScannedFile {
    /// The bytes read and whether the followed metadata showed a regular, non-executable file.
    pub(crate) witness: DefinitionWitness,
    /// The pure fixed gate's verdict, or the reason the file could not be read as text.
    pub(crate) outcome: Result<FixedCheck, Problem>,
}

/// Reads and parses the Spell file at `path` once, never blocking on it.
pub(crate) fn read_scanned(path: &Path) -> ScannedFile {
    let read = read_spell_file(path);
    let regular_non_executable = read.regular_non_executable;
    let failed = |problem: Problem| ScannedFile {
        witness: DefinitionWitness {
            bytes: Vec::new(),
            regular_non_executable,
        },
        outcome: Err(problem),
    };
    let bytes = match read.reading {
        SpellFileReading::Bytes(bytes) => bytes,
        SpellFileReading::TooLarge { .. } => return failed(Problem::TooLarge),
        SpellFileReading::Unreadable(detail) => {
            return failed(Problem::Unreadable {
                os: detail.as_str().to_owned(),
            });
        }
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return failed(Problem::NotUtf8);
    };
    let witness = DefinitionWitness {
        bytes: text.as_bytes().to_vec(),
        regular_non_executable,
    };
    let reading: DocumentReading = read_document(&text);
    ScannedFile {
        witness,
        outcome: Ok(check_document(
            &reading,
            &SpellId::new(path.to_path_buf()),
            agentlemancer_agents::prompt_refusal,
        )),
    }
}

/// Reads, parses and checks the Spell file at `path`: one read, its catalog record without any claim
/// made twice (the caller knows no folder), then [`check_scanned`]. The production readers all start
/// from a scan; this is the one-file form the checker's own tests use.
#[cfg(test)]
pub(crate) fn check_file(path: &Path, git: &dyn Git) -> FileCheck {
    let scanned = read_scanned(path);
    let record = crate::spell_catalog::record(&SpellId::new(path.to_path_buf()), &scanned);
    check_scanned(path, &scanned, &record, git)
}

/// The git half of the checker over bytes already read: `record` carries the pure gates' findings (the
/// fixed gate, F68 and F67); git is asked what the definition declares of repositories and branch names.
pub(crate) fn check_scanned(
    path: &Path,
    scanned: &ScannedFile,
    record: &CatalogFile,
    git: &dyn Git,
) -> FileCheck {
    let Ok(fixed) = &scanned.outcome else {
        return FileCheck {
            definition: None,
            findings: record.findings.clone(),
            witness: scanned.witness.clone(),
            asked: BTreeSet::new(),
            claim: record.claim,
            glyph: record.glyph.clone(),
        };
    };
    let spells_dir = base_dir(path);
    let mut findings = record.findings.clone();
    let mut asked = BTreeSet::new();
    // A definition over a structural limit is refused whole: no external validation is scheduled
    // for what it declares beyond the bound (the pure findings above still name every problem).
    let over_a_limit = findings
        .iter()
        .any(|finding| matches!(finding.problem, Problem::TooMany { .. }));
    if let Some(definition) = fixed.definition.as_ref().filter(|_| !over_a_limit) {
        let mut root_for_names: Option<PathBuf> = None;
        for step in &definition.steps {
            match &step.body {
                StepBody::WorktreeAdd {
                    repo: Some(repo), ..
                } => {
                    let resolved = resolve_repo(&spells_dir, &repo.value);
                    match git.main_checkout(&resolved) {
                        Ok(root) => {
                            root_for_names.get_or_insert(root);
                        }
                        Err(why) => findings.push(Finding::at(
                            repo.line,
                            Problem::NotRepository {
                                repo: repo.value.clone(),
                                why,
                            },
                        )),
                    }
                }
                StepBody::WorktreeAdd { repo: None, .. }
                | StepBody::Run { .. }
                | StepBody::Summon { .. }
                | StepBody::Pane { .. }
                | StepBody::NotRunnable(_) => {}
            }
        }
        let root = root_for_names.unwrap_or(spells_dir);
        let mut answers = BTreeMap::new();
        for name in branch_names(definition) {
            answers.insert(name.clone(), git.branch(&root, &name));
            asked.insert(name);
        }
        findings.extend(branch_findings(definition, &answers));
    }
    sort_findings(&mut findings);
    FileCheck {
        definition: fixed.definition.clone(),
        findings,
        witness: scanned.witness.clone(),
        asked,
        claim: record.claim,
        glyph: record.glyph.clone(),
    }
}

/// The answered gate's findings (ADR-0057): core's value rules, then git's verdict on each
/// name an Answer made that the fixed gate did not already ask about.
pub(crate) fn check_answered(
    definition: &SpellDefinition,
    answers: &[String],
    asked: &BTreeSet<String>,
    default_root: &Path,
    git: &dyn Git,
) -> Vec<Finding> {
    let checked = check_answers(definition, answers, agentlemancer_agents::prompt_refusal);
    let mut findings = checked.findings;
    let spells_dir = base_dir(definition.source.as_path());
    for question in checked.questions {
        if asked.contains(&question.name) {
            continue;
        }
        let root = match &question.repo {
            Some(repo) => git
                .main_checkout(&resolve_repo(&spells_dir, repo))
                .unwrap_or_else(|_| default_root.to_path_buf()),
            None => default_root.to_path_buf(),
        };
        let answer = git.branch(&root, &question.name);
        if let Some(problem) = branch_problem(&question.name, &answer) {
            findings.push(Finding::at(question.line, problem));
        }
    }
    sort_findings(&mut findings);
    findings
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Git, scripted: which repositories resolve, which names are refused, what was asked.
    struct Scripted {
        repos: Vec<(PathBuf, Result<PathBuf, String>)>,
        refused: Vec<String>,
        asked: Mutex<Vec<String>>,
        resolved: Mutex<usize>,
    }

    impl Scripted {
        fn new() -> Self {
            Self {
                repos: Vec::new(),
                refused: Vec::new(),
                asked: Mutex::new(Vec::new()),
                resolved: Mutex::new(0),
            }
        }

        fn resolutions(&self) -> usize {
            self.resolved
                .lock()
                .map(|resolved| *resolved)
                .unwrap_or_default()
        }

        fn asked(&self) -> Vec<String> {
            self.asked
                .lock()
                .map(|asked| asked.clone())
                .unwrap_or_default()
        }
    }

    impl Git for Scripted {
        fn main_checkout(&self, repo: &Path) -> Result<PathBuf, String> {
            if let Ok(mut resolved) = self.resolved.lock() {
                *resolved += 1;
            }
            self.repos
                .iter()
                .find(|(path, _)| path == repo)
                .map_or_else(
                    || Err("it is not in a git repository".to_owned()),
                    |(_, found)| found.clone(),
                )
        }

        fn branch(&self, _root: &Path, name: &str) -> BranchAnswer {
            if let Ok(mut asked) = self.asked.lock() {
                asked.push(name.to_owned());
            }
            if self.refused.iter().any(|refused| refused == name) {
                BranchAnswer::Invalid
            } else {
                BranchAnswer::Valid
            }
        }
    }

    fn file(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("x.toml");
        assert!(
            std::fs::write(&path, body).is_ok(),
            "writing the Spell file"
        );
        path
    }

    fn temp() -> tempfile::TempDir {
        match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir: {error}"),
        }
    }

    #[test]
    fn a_command_holding_a_single_quote_is_no_finding_for_the_shared_escaping() {
        let dir = temp();
        let path = file(
            dir.path(),
            "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"echo 'hi'\"\n",
        );
        let checked = check_file(&path, &Scripted::new());
        assert!(checked.findings.is_empty(), "{:?}", checked.findings);
    }

    #[test]
    fn a_prompt_a_harness_cannot_start_with_is_judged_by_the_agents_crate_at_the_prompts_line() {
        let dir = temp();
        let path = file(
            dir.path(),
            "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"summon\"\nharness = \"claude\"\ncwd = \"/tmp\"\nprompt = \"update\"\n",
        );
        let checked = check_file(&path, &Scripted::new());
        assert_eq!(checked.findings.len(), 1, "{:?}", checked.findings);
        assert!(matches!(
            checked.findings[0].problem,
            Problem::PromptRefused { .. }
        ));
        assert_eq!(
            checked.findings[0]
                .line
                .map(agentlemancer_core::spell::document::SourceLine::get),
            Some(8)
        );
    }

    #[test]
    fn a_repo_that_is_no_repository_is_a_finding_at_its_own_line() {
        let dir = temp();
        let path = file(
            dir.path(),
            "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"worktree.add\"\nrepo = \"/nowhere\"\nname = \"b\"\n",
        );
        let checked = check_file(&path, &Scripted::new());
        assert_eq!(checked.findings.len(), 1);
        assert_eq!(
            checked.findings[0]
                .line
                .map(agentlemancer_core::spell::document::SourceLine::get),
            Some(6)
        );
        assert!(matches!(
            checked.findings[0].problem,
            Problem::NotRepository { .. }
        ));
    }

    #[test]
    fn each_distinct_name_is_asked_once_and_the_answered_gate_asks_only_what_the_fixed_gate_did_not()
     {
        let dir = temp();
        let mut git = Scripted::new();
        git.refused.push("a..b".to_owned());
        let body = "version = 1\nname = \"X\"\n\n[[inputs]]\nid = \"k\"\nlabel = \"K\"\nchoices = [\"fix\", \"a..b\", \"fix\"]\n";
        // A duplicate choice is its own finding; the names asked are the distinct valid ones.
        let path = file(
            dir.path(),
            &format!("{body}\n[[steps]]\nkind = \"worktree.add\"\nname = \"{{input.k}}\"\n"),
        );
        let checked = check_file(&path, &git);
        assert_ne!(checked.findings.len(), 0);

        let two = "version = 1\nname = \"X\"\n\n[[inputs]]\nid = \"k\"\nlabel = \"K\"\nchoices = [\"fix\", \"feat\"]\n\n[[inputs]]\nid = \"t\"\nlabel = \"T\"\n\n[[steps]]\nkind = \"worktree.add\"\nname = \"{input.k}\"\n\n[[steps]]\nkind = \"worktree.add\"\nname = \"{input.t}\"\n";
        let path = file(dir.path(), two);
        let git = Scripted::new();
        let checked = check_file(&path, &git);
        assert!(checked.findings.is_empty(), "{:?}", checked.findings);
        assert_eq!(
            git.asked(),
            ["fix", "feat"],
            "only the choice-fed name is asked at the fixed gate"
        );
        let Some(definition) = &checked.definition else {
            panic!("a definition")
        };
        let again = Scripted::new();
        let findings = check_answered(
            definition,
            &["fix".to_owned(), "typed".to_owned()],
            &checked.asked,
            dir.path(),
            &again,
        );
        assert_eq!(findings.len(), 0);
        assert_eq!(
            again.asked(),
            ["typed"],
            "`fix` was already asked at the fixed gate"
        );
    }

    #[test]
    fn an_unreadable_file_and_a_file_that_is_not_utf8_are_findings_with_no_definition() {
        let dir = temp();
        let missing = check_file(&dir.path().join("gone.toml"), &Scripted::new());
        assert!(matches!(
            missing.findings[0].problem,
            Problem::Unreadable { .. }
        ));
        assert!(missing.definition.is_none());
        let path = dir.path().join("bin.toml");
        assert!(std::fs::write(&path, [0xff_u8, 0xfe]).is_ok());
        let binary = check_file(&path, &Scripted::new());
        assert!(matches!(binary.findings[0].problem, Problem::NotUtf8));
        let big = dir.path().join("big.toml");
        assert!(std::fs::write(&big, vec![b'#'; 65_537]).is_ok());
        assert!(matches!(
            check_file(&big, &Scripted::new()).findings[0].problem,
            Problem::TooLarge
        ));
    }

    /// F-16: a definition over a structural limit schedules no external validation at all.
    #[test]
    fn a_definition_over_the_step_limit_resolves_no_repository() {
        let dir = temp();
        let step = "\n[[steps]]\nkind = \"worktree.add\"\nrepo = \"/r\"\nname = \"b\"\n";
        let header = "version = 1\nname = \"X\"\n";
        let mut git = Scripted::new();
        git.repos
            .push((PathBuf::from("/r"), Ok(PathBuf::from("/r"))));
        let path = file(dir.path(), &format!("{header}{}", step.repeat(16)));
        let within = check_file(&path, &git);
        assert!(within.findings.is_empty(), "{:?}", within.findings);
        assert_eq!(git.resolutions(), 16, "the bound itself is checked");

        let git = Scripted::new();
        let path = file(dir.path(), &format!("{header}{}", step.repeat(17)));
        let over = check_file(&path, &git);
        assert!(
            over.findings
                .iter()
                .any(|finding| matches!(finding.problem, Problem::TooMany { .. })),
            "{:?}",
            over.findings
        );
        assert_eq!(
            git.resolutions(),
            0,
            "no repository is resolved beyond the bound"
        );
        assert_eq!(git.asked(), Vec::<String>::new());
    }

    /// F-17: a bare relative file name and `./name` are judged from the same absolute folder.
    #[test]
    fn a_bare_relative_path_is_judged_from_the_invoking_directory() {
        let Ok(here) = std::env::current_dir() else {
            panic!("a working directory")
        };
        assert_eq!(base_dir(Path::new("x.toml")), here);
        assert_eq!(base_dir(Path::new("./x.toml")), here);
        assert_eq!(base_dir(Path::new("sub/x.toml")), here.join("sub"));
        assert_eq!(base_dir(Path::new("/abs/x.toml")), PathBuf::from("/abs"));
    }

    /// F-18: a result's type follows its producing Step, not the key's spelling.
    #[test]
    fn a_run_output_named_pane_is_text_and_a_summon_pane_is_not() {
        let dir = temp();
        let run = "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"run\"\nid = \"r\"\ncommand = \"true\"\noutputs = [\"pane\"]\n\n[[steps]]\nkind = \"run\"\ncommand = \"true\"\ncwd = \"{steps.r.pane}\"\n";
        let checked = check_file(&file(dir.path(), run), &Scripted::new());
        assert!(checked.findings.is_empty(), "{:?}", checked.findings);

        let summon = "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"summon\"\nid = \"s\"\nharness = \"omp\"\ncwd = \"/tmp\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"true\"\ncwd = \"{steps.s.pane}\"\n";
        let checked = check_file(&file(dir.path(), summon), &Scripted::new());
        assert!(
            checked
                .findings
                .iter()
                .any(|finding| matches!(finding.problem, Problem::PaneAsText { .. })),
            "{:?}",
            checked.findings
        );
    }
}

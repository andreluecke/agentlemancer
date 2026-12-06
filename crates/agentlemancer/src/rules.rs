//! The rule engine's **file format**: the shell parses the compiled-in Claude Code manifest into
//! `agentlemancer_core::rules`' parserless values (`ADR-0030`, Q1).
//!
//! The manifest is `rules/claude.toml`, beside this module and compiled in with `include_str!`
//! — modified from herdr's `claude.toml` (Apache-2.0, commit `a124eed7`), its regex matchers
//! rewritten to the shipped literal subset (Q2). No user-editable rule path exists: a data-dir
//! rule file would be a one-way door this arc was not granted.
//!
//! A manifest that is unparsable, over a limit, or names an unknown field, region, matcher or
//! cause `word` is **refused whole**: the result holds no rule and the refusal, the engine
//! contributes no claim for any Card, and `gentle doctor`'s engine section names the refusal while
//! ticks continue. This module never panics on its input.
//!
//! A TOML syntax refusal quotes the file's own text on its `found` side: the file is agentlemancer's
//! reviewed bytes, never another program's, but a report that prints a refusal still mints the
//! string as untrusted like every other value it did not author (`ADR-0026`).

use agentlemancer_core::domain::Cause;
use agentlemancer_core::rules::{
    Gate, MAX_GATE_DEPTH, Matcher, Region, Rule, RuleOutcome, RuleRefusal, RuleSet, TitleClass,
    Visibility,
};

/// How `gentle doctor` names the compiled-in manifest's source.
pub const CLAUDE_MANIFEST_SOURCE: &str = "compiled-in rules/claude.toml";

/// A parsed manifest: where it came from, the version its file states, and the rule set — or the
/// refusal — `reconcile` borrows.
#[derive(Debug, Clone)]
pub struct LoadedManifest {
    /// The manifest's source, for `gentle doctor`.
    pub source: &'static str,
    /// The `version` the file states; `None` when the file was refused before one was read.
    pub version: Option<String>,
    /// The rules, or the refusal that replaced them.
    pub rules: RuleSet,
}

/// The compiled-in Claude Code manifest, parsed — the one rule set `run`, `doctor` and `raise`
/// hand to `reconcile`.
#[must_use]
pub fn compiled_in() -> LoadedManifest {
    parse_manifest(CLAUDE_MANIFEST_SOURCE, include_str!("rules/claude.toml"))
}

/// The one parsed manifest this process holds, on first use.
///
/// [`compiled_in`] re-parses the file, and a sidebar parses it twice per tick (twice more when
/// the worker's provisional pass and a `doctor` run ask as well) to be handed the same rule set
/// every time — the file is this binary's own bytes and cannot change underneath it, so
/// every one of those parses but the first is a verdict on nothing. This is the accessor every
/// `reconcile` call site uses, which is also what makes the engine **one** answer per process:
/// the sidebar, its worker's provisional pass, `doctor` and `gentle raise` in one binary can only
/// ever quote the same [`RuleSet`].
#[must_use]
pub fn shared_manifest() -> &'static LoadedManifest {
    static PARSED: std::sync::LazyLock<LoadedManifest> = std::sync::LazyLock::new(compiled_in);
    &PARSED
}

/// Parses one manifest's text. Total: every failure is a refused [`RuleSet`], never a panic and
/// never a partial set.
#[must_use]
pub fn parse_manifest(source: &'static str, text: &str) -> LoadedManifest {
    let (version, parsed) = parse_document(text);
    let rules = match parsed {
        Ok(rules) => RuleSet::new(rules),
        Err(found) => RuleSet::refused(RuleRefusal::Unparsable {
            expected: EXPECTED.to_owned(),
            found,
        }),
    };
    LoadedManifest {
        source,
        version,
        rules,
    }
}

/// The `rules` of a manifest that states none: zero rules is valid, and is the neutral set the
/// engine contributes nothing with.
const NO_RULES: Vec<toml::Value> = Vec::new();

/// What a manifest has to be, the `expected` side of every refusal this parser makes.
const EXPECTED: &str = "a rule manifest (`id`, `version`, then `[[rules]]`) written with the shipped field, region and matcher vocabulary";

/// The keys one manifest table may state. `min_engine_version`, `updated_at` and `aliases` are
/// herdr's remote-manifest fields: a compiled-in file has no engine to negotiate with and no
/// aliases to resolve, so a file naming them states something this parser never reads.
const MANIFEST_KEYS: [&str; 3] = ["id", "version", "rules"];

/// The keys one rule table may state: its own fields, then every gate key.
const RULE_KEYS: [&str; 19] = [
    "id",
    "state",
    "priority",
    "region",
    "visible_idle",
    "visible_blocker",
    "visible_working",
    "skip_state_update",
    "word",
    "contains",
    "starts_with",
    "line_contains",
    "line_starts_with",
    "line_ends_with",
    "line_equals",
    "title_class_prefix",
    "all",
    "any",
    "not",
];

/// The keys one gate may state: the matchers, then the deeper gates.
const GATE_KEYS: [&str; 10] = [
    "contains",
    "starts_with",
    "line_contains",
    "line_starts_with",
    "line_ends_with",
    "line_equals",
    "title_class_prefix",
    "all",
    "any",
    "not",
];

/// What one matcher key builds: the literal the file states becomes this [`Matcher`].
type MatcherBuilder = fn(String) -> Matcher;

/// The six literal matcher keys, each with the [`Matcher`] it names. herdr's `regex` and
/// `line_regex` are absent: naming one is a refusal (Q2), not a rule that never matches.
const LITERAL_MATCHERS: [(&str, MatcherBuilder); 6] = [
    ("contains", Matcher::Contains),
    ("starts_with", Matcher::StartsWith),
    ("line_contains", Matcher::LineContains),
    ("line_starts_with", Matcher::LineStartsWith),
    ("line_ends_with", Matcher::LineEndsWith),
    ("line_equals", Matcher::LineEquals),
];

/// The character classes `title_class_prefix` accepts, by their file spelling.
const TITLE_CLASSES: [(&str, TitleClass); 1] = [("spinner", TitleClass::Spinner)];

/// The classes as a refusal names them.
fn expected_classes() -> String {
    TITLE_CLASSES
        .iter()
        .map(|(name, _)| format!("{name:?}"))
        .collect::<Vec<_>>()
        .join(" or ")
}

/// The cause words `word` accepts, as a refusal names them.
fn expected_words() -> String {
    Cause::ALL
        .iter()
        .map(|cause| format!("{:?}", cause.word()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One manifest read as far as it could be read: the version it stated — `None` only when the
/// file was refused before one was read, so a file refused for its rules still names its version
/// to `gentle doctor` — with either its rules or the finding that refused them.
fn parse_document(text: &str) -> (Option<String>, Result<Vec<Rule>, String>) {
    let document = match toml::from_str::<toml::Value>(text) {
        Ok(toml::Value::Table(document)) => document,
        Ok(found) => {
            return (
                None,
                Err(format!("a manifest table, found {}", describe(&found))),
            );
        }
        Err(found) => return (None, Err(found.to_string())),
    };
    if let Some(key) = unknown_key(&document, &MANIFEST_KEYS) {
        return (
            None,
            Err(format!("a manifest field, found the unknown field {key:?}")),
        );
    }
    // The agent label the manifest is written for. One compiled-in manifest per Harness, chosen
    // by the code that includes it: the label is stated to be checked, never to be routed on.
    let _label = match string_field(&document, "id") {
        Ok(Some(label)) if !label.is_empty() => label,
        Ok(_) => return (None, Err("a non-empty manifest `id`".to_owned())),
        Err(found) => return (None, Err(found)),
    };
    let version = match string_field(&document, "version") {
        Ok(Some(version)) if !version.is_empty() => version.to_owned(),
        Ok(_) => return (None, Err("a non-empty manifest `version`".to_owned())),
        Err(found) => return (None, Err(found)),
    };
    let stated = match document.get("rules") {
        None => &NO_RULES,
        Some(toml::Value::Array(stated)) => stated,
        Some(found) => {
            return (
                Some(version),
                Err(format!(
                    "`rules` as an array of tables, found {}",
                    describe(found)
                )),
            );
        }
    };
    let mut rules = Vec::with_capacity(stated.len());
    for one in stated {
        let table = match one {
            toml::Value::Table(table) => table,
            found => {
                return (
                    Some(version),
                    Err(format!("a `[[rules]]` table, found {}", describe(found))),
                );
            }
        };
        match parse_rule(table) {
            Ok(rule) => rules.push(rule),
            Err(found) => return (Some(version), Err(found)),
        }
    }
    (Some(version), Ok(rules))
}

/// One `[[rules]]` table. Absent fields take herdr's defaults: state `unknown`, priority 0,
/// region `whole_recent`, no evidence flag.
fn parse_rule(table: &toml::Table) -> Result<Rule, String> {
    if let Some(key) = unknown_key(table, &RULE_KEYS) {
        return Err(format!("a rule field, found the unknown field {key:?}"));
    }
    let id = match string_field(table, "id")? {
        Some(id) => id.to_owned(),
        None => return Err("a rule `id`".to_owned()),
    };
    let outcome = match string_field(table, "state")? {
        Some("working") => RuleOutcome::Working,
        Some("idle") => RuleOutcome::Idle,
        Some("blocked") => RuleOutcome::Blocked,
        // herdr: a rule that states no `state` says nothing.
        Some("unknown") | None => RuleOutcome::Unknown,
        Some(found) => {
            return Err(format!(
                "rule {id:?}: a `state` of \"working\", \"idle\", \"blocked\" or \"unknown\", found {found:?}"
            ));
        }
    };
    let priority = match table.get("priority") {
        None => 0,
        Some(toml::Value::Integer(priority)) => i32::try_from(*priority)
            .map_err(|_| format!("rule {id:?}: a `priority` within an `i32`, found {priority}"))?,
        Some(found) => {
            return Err(format!(
                "rule {id:?}: `priority` as an integer, found {}",
                describe(found)
            ));
        }
    };
    let region = match string_field(table, "region")? {
        Some(region) => parse_region(region).map_err(|found| format!("rule {id:?}: {found}"))?,
        None => Region::WholeRecent,
    };
    let gate = parse_gate(table, 1, &RULE_KEYS).map_err(|found| format!("rule {id:?}: {found}"))?;
    let visible = Visibility {
        idle: bool_field(table, "visible_idle")?.unwrap_or(false),
        blocker: bool_field(table, "visible_blocker")?.unwrap_or(false),
        working: bool_field(table, "visible_working")?.unwrap_or(false),
    };
    let skip_state_update = bool_field(table, "skip_state_update")?.unwrap_or(false);
    let word = match string_field(table, "word")? {
        None => None,
        Some(word) => Some(Cause::from_word(word).ok_or_else(|| {
            format!(
                "rule {id:?}: a `word` of {}, found {word:?}",
                expected_words()
            )
        })?),
    };
    Ok(Rule {
        id,
        outcome,
        priority,
        region,
        gate,
        visible,
        skip_state_update,
        word,
    })
}

/// One gate: a rule's own at depth 1, or a nested one. `named` is the vocabulary its table is
/// written against — [`RULE_KEYS`] for a rule's own gate, whose table carries the rule's fields
/// beside its matchers, [`GATE_KEYS`] for a nested one. The [`MAX_GATE_DEPTH`] cap is enforced
/// here, so the recursion ends on a file nobody reviewed before the stack does.
fn parse_gate(table: &toml::Table, depth: usize, named: &[&str]) -> Result<Gate, String> {
    if depth > MAX_GATE_DEPTH {
        return Err(format!(
            "gates nested at most {MAX_GATE_DEPTH} deep, found one {depth} deep"
        ));
    }
    if let Some(key) = unknown_key(table, named) {
        return Err(format!(
            "a matcher or gate key, found the unknown key {key:?}"
        ));
    }
    let mut matchers = Vec::new();
    for (key, matcher) in LITERAL_MATCHERS {
        for literal in string_list(table, key)? {
            matchers.push(matcher(literal));
        }
    }
    for literal in string_list(table, "title_class_prefix")? {
        match TITLE_CLASSES.iter().find(|(name, _)| *name == literal) {
            Some((_, class)) => matchers.push(Matcher::TitleClassPrefix(*class)),
            None => {
                return Err(format!(
                    "a `title_class_prefix` of {}, found {literal:?}",
                    expected_classes()
                ));
            }
        }
    }
    Ok(Gate {
        matchers,
        all: gate_list(table, "all", depth)?,
        any: gate_list(table, "any", depth)?,
        not: gate_list(table, "not", depth)?,
    })
}

/// The gates one `all`/`any`/`not` key lists.
fn gate_list(table: &toml::Table, key: &str, depth: usize) -> Result<Vec<Gate>, String> {
    let stated = match table.get(key) {
        None => return Ok(Vec::new()),
        Some(toml::Value::Array(stated)) => stated,
        Some(found) => {
            return Err(format!(
                "`{key}` as an array of gates, found {}",
                describe(found)
            ));
        }
    };
    stated
        .iter()
        .map(|one| match one {
            toml::Value::Table(gate) => parse_gate(gate, depth + 1, &GATE_KEYS),
            found => Err(format!(
                "`{key}` to hold gate tables, found {}",
                describe(found)
            )),
        })
        .collect()
}

/// The region a rule reads, spelled as herdr spells it: a bare name, or a name with a line
/// count whose parentheses close — `bottom_lines(3`, with the closer missing, is no region
/// spelling, not a count with a typo. `osc_progress` and herdr's Codex marker regions are not
/// among the shipped names — `wezterm cli` cannot feed them — so naming
/// one refuses the file.
fn parse_region(text: &str) -> Result<Region, String> {
    let (name, argument) = match text.split_once('(') {
        Some((name, rest)) => match rest.strip_suffix(')') {
            Some(count) => (name, Some(count)),
            None => return Err(format!("a shipped region, found {text:?}")),
        },
        None => (text, None),
    };
    let count = |name: &str| -> Result<usize, String> {
        let spelled = argument.unwrap_or_default().trim();
        spelled.parse::<usize>().map_err(|_| {
            format!("`{name}(n)` wants a line count in its parentheses, found {text:?}")
        })
    };
    match (name, argument) {
        ("whole_recent", None) => Ok(Region::WholeRecent),
        ("osc_title", None) => Ok(Region::OscTitle),
        ("prompt_box_body", None) => Ok(Region::PromptBoxBody),
        ("above_prompt_box", None) => Ok(Region::AbovePromptBox),
        ("last_non_empty_above_prompt_box", None) => Ok(Region::LastNonEmptyAbovePromptBox),
        ("after_last_horizontal_rule", None) => Ok(Region::AfterLastHorizontalRule),
        ("bottom_lines", _) => Ok(Region::BottomLines(count("bottom_lines")?)),
        ("bottom_non_empty_lines", _) => Ok(Region::BottomNonEmptyLines(count(
            "bottom_non_empty_lines",
        )?)),
        ("top_non_empty_lines", _) => Ok(Region::TopNonEmptyLines(count("top_non_empty_lines")?)),
        _ => Err(format!("a shipped region, found {text:?}")),
    }
}

/// The first key a table states that the format never names — herdr's `deny_unknown_fields`.
/// It is what keeps criterion 12 honest: a rule written with a matcher this engine does not
/// implement is refused, never quietly loaded as a rule that can never match.
fn unknown_key<'a>(table: &'a toml::Table, allowed: &[&str]) -> Option<&'a str> {
    table
        .keys()
        .find(|key| !allowed.contains(&key.as_str()))
        .map(String::as_str)
}

/// One key read as a string: `None` when the key is absent.
fn string_field<'a>(table: &'a toml::Table, key: &str) -> Result<Option<&'a str>, String> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::String(value)) => Ok(Some(value)),
        Some(found) => Err(format!("`{key}` as a string, found {}", describe(found))),
    }
}

/// One key read as a boolean: `None` when the key is absent.
fn bool_field(table: &toml::Table, key: &str) -> Result<Option<bool>, String> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::Boolean(value)) => Ok(Some(*value)),
        Some(found) => Err(format!("`{key}` as a boolean, found {}", describe(found))),
    }
}

/// One key read as a list of literals: empty when the key is absent.
fn string_list(table: &toml::Table, key: &str) -> Result<Vec<String>, String> {
    let stated = match table.get(key) {
        None => return Ok(Vec::new()),
        Some(toml::Value::Array(stated)) => stated,
        Some(found) => {
            return Err(format!(
                "`{key}` as an array of strings, found {}",
                describe(found)
            ));
        }
    };
    stated
        .iter()
        .map(|one| match one {
            toml::Value::String(literal) => Ok(literal.clone()),
            found => Err(format!(
                "`{key}` to hold strings, found {}",
                describe(found)
            )),
        })
        .collect()
}

/// What a value is, for the `found` side of a refusal: named by its type, and by its content
/// only where the content is the finding — a key, region or class this format never names.
fn describe(value: &toml::Value) -> String {
    match value {
        toml::Value::String(found) => format!("the string {found:?}"),
        toml::Value::Boolean(_) => "a boolean".to_owned(),
        toml::Value::Integer(_) => "an integer".to_owned(),
        toml::Value::Float(_) => "a float".to_owned(),
        toml::Value::Datetime(_) => "a datetime".to_owned(),
        toml::Value::Array(_) => "an array".to_owned(),
        toml::Value::Table(_) => "a table".to_owned(),
    }
}

// Acceptance tests over the shipped Claude manifest (ADR-0013, ADR-0030) — this is the only crate
// that can parse it — and the manifest parse's refusals.
#[cfg(test)]
mod rules_acceptance_tests {
    use agentlemancer_core::rules::{PaneSurface, RuleOutcome, RuleRefusal};

    use super::{CLAUDE_MANIFEST_SOURCE, LoadedManifest, compiled_in, parse_manifest};

    const CAPTURE: &str =
        include_str!("../../../docs/captures/2026-08-11-claude-permission-dialog.txt");
    const BUSY_AGENTS: &str = include_str!(
        "../../agentlemancer-e2e/fixtures/screens/claude-code-2.1.226-busy-background-agents.screen.txt"
    );
    const IDLE_AFTER_TURN: &str = include_str!(
        "../../agentlemancer-e2e/fixtures/screens/claude-code-2.1.226-idle-after-turn.screen.txt"
    );
    const ZSH: &str =
        include_str!("../../agentlemancer-e2e/fixtures/screens/none-zsh-prompt.screen.txt");
    const YAZI: &str =
        include_str!("../../agentlemancer-e2e/fixtures/screens/none-yazi-file-manager.screen.txt");
    const SIDEBAR: &str = include_str!(
        "../../agentlemancer-e2e/fixtures/screens/none-agentlemancer-sidebar.screen.txt"
    );

    fn dialog() -> &'static str {
        match CAPTURE.split_once("# -------") {
            Some((_header, body)) => body.split_once('\n').map_or(body, |(_rest, screen)| screen),
            None => CAPTURE,
        }
    }

    /// The capture's dialog, from its full-width rule through its key-hint footer, indented as
    /// Claude renders assistant text: the same dialog quoted in prose rather than live on screen.
    fn quoted_dialog() -> String {
        let lines: Vec<&str> = dialog().lines().map(str::trim_end).collect();
        let start = lines.iter().position(|line| line.starts_with('─'));
        let end = lines
            .iter()
            .position(|line| line.starts_with(" Esc to cancel"));
        let quote = match (start, end) {
            (Some(start), Some(end)) if start <= end => &lines[start..=end],
            _ => &[][..],
        };
        assert!(!quote.is_empty(), "the capture holds the dialog");
        quote.iter().flat_map(|line| ["  ", line, "\n"]).collect()
    }

    /// The last six lines of the 2.1.226 idle fixture: its live prompt box and footer.
    fn idle_prompt_box() -> String {
        let lines: Vec<&str> = IDLE_AFTER_TURN.lines().collect();
        lines[lines.len().saturating_sub(6)..].join("\n")
    }

    /// The id of the rule the shipped manifest picks for `title` and `screen`, with its outcome.
    fn pick(
        manifest: &LoadedManifest,
        title: Option<&str>,
        screen: Option<&str>,
    ) -> Option<(String, RuleOutcome)> {
        let found = manifest.rules.evaluate(&PaneSurface { title, screen })?;
        let rule = manifest.rules.rule(found.rule)?;
        Some((rule.id.clone(), found.outcome))
    }

    fn picked(id: &str, outcome: RuleOutcome) -> Option<(String, RuleOutcome)> {
        (!id.is_empty()).then(|| (id.to_owned(), outcome))
    }

    // ---- criterion 13: the copied rules classify the measured states ----------------------------

    #[test]
    fn the_compiled_in_manifest_parses_whole_and_names_its_source() {
        let manifest = compiled_in();
        assert_eq!(manifest.source, CLAUDE_MANIFEST_SOURCE);
        assert!(
            manifest.rules.refusal().is_none(),
            "{:?}",
            manifest.rules.refusal()
        );
        assert!(manifest.version.as_deref().is_some_and(|v| !v.is_empty()));
        let ids: Vec<&str> = manifest
            .rules
            .rules()
            .iter()
            .map(|rule| rule.id.as_str())
            .collect();
        assert_eq!(ids.len(), 15, "herdr's 16 minus osc_progress_idle: {ids:?}");
        assert!(!ids.contains(&"osc_progress_idle"));
        for id in [
            "osc_title_working",
            "transcript_viewer",
            "live_blocked_form",
            "dynamic_workflow_prompt",
            "mcp_elicitation_prompt",
            "btw_overlay_working",
            "live_turn_working",
            "background_agents_working",
            "background_mcp_task_working",
            "live_prompt_box",
            "model_picker_menu",
            "bash_permission_prompt",
            "generic_permission_prompt",
            "legacy_no_prompt_blocker",
            "osc_title_idle",
        ] {
            assert!(ids.contains(&id), "{id} missing: {ids:?}");
        }
    }

    #[test]
    fn the_permission_dialog_is_blocked_with_and_without_its_idle_title() {
        let manifest = compiled_in();
        let expected = picked("bash_permission_prompt", RuleOutcome::Blocked);
        assert_eq!(pick(&manifest, None, Some(dialog())), expected);
        assert_eq!(
            pick(
                &manifest,
                Some("✳ Replace powerlevel10k with starship"),
                Some(dialog())
            ),
            expected
        );
    }

    #[test]
    fn the_background_agents_screen_is_working_and_the_spinner_title_outranks_it() {
        let manifest = compiled_in();
        assert_eq!(
            pick(&manifest, None, Some(BUSY_AGENTS)),
            picked("background_agents_working", RuleOutcome::Working)
        );
        assert_eq!(
            pick(&manifest, Some("⠂ Claude Code"), Some(BUSY_AGENTS)),
            picked("osc_title_working", RuleOutcome::Working)
        );
    }

    #[test]
    fn the_after_turn_screen_is_idle_by_its_prompt_box_title_or_not() {
        let manifest = compiled_in();
        let expected = picked("live_prompt_box", RuleOutcome::Idle);
        assert_eq!(pick(&manifest, None, Some(IDLE_AFTER_TURN)), expected);
        assert_eq!(
            pick(&manifest, Some("✳ Claude Code"), Some(IDLE_AFTER_TURN)),
            expected
        );
    }

    #[test]
    fn the_2_1_288_titles_classify_as_claude_live_measured() {
        let manifest = compiled_in();
        for (title, expected) in [
            ("✳ Claude Code", picked("osc_title_idle", RuleOutcome::Idle)),
            (
                "✳ Sleep 8 and echo ok",
                picked("osc_title_idle", RuleOutcome::Idle),
            ),
            (
                "◐ Claude Code",
                picked("osc_title_working", RuleOutcome::Working),
            ),
            (
                "◑ Sleep 8 and echo ok",
                picked("osc_title_working", RuleOutcome::Working),
            ),
            ("", None),
            ("claude", None),
            ("script", None),
        ] {
            assert_eq!(pick(&manifest, Some(title), None), expected, "{title:?}");
        }
    }

    #[test]
    fn screens_that_are_not_claude_match_no_rule() {
        let manifest = compiled_in();
        for (name, screen) in [("zsh", ZSH), ("yazi", YAZI), ("sidebar", SIDEBAR)] {
            assert_eq!(pick(&manifest, None, Some(screen)), None, "{name}");
        }
    }

    #[test]
    fn a_prose_quotation_of_the_captured_dialog_is_pinned_not_assumed() {
        let manifest = compiled_in();
        let quote = quoted_dialog();
        assert_eq!(
            pick(&manifest, None, Some(&quote)),
            picked("bash_permission_prompt", RuleOutcome::Blocked),
            "quote alone"
        );
        assert_eq!(
            pick(
                &manifest,
                None,
                Some(&format!("{quote}{}", idle_prompt_box()))
            ),
            picked("live_prompt_box", RuleOutcome::Idle),
            "quote + idle prompt box"
        );
        assert_eq!(
            pick(
                &manifest,
                None,
                Some(&format!("{quote}✻ Cogitating… (12s · esc to interrupt)\n"))
            ),
            picked("live_turn_working", RuleOutcome::Working),
            "quote + live spinner line"
        );
    }

    // ---- the parse refuses whole, never partially ----------------------------------------------------

    const MINIMAL: &str = r#"
id = "claude"
version = "2026.10.11.1"

[[rules]]
id = "dialog"
state = "blocked"
priority = 850
region = "whole_recent"
visible_blocker = true
contains = ["do you want to proceed?"]
"#;

    #[test]
    fn a_minimal_manifest_parses() {
        let manifest = parse_manifest("test", MINIMAL);
        assert!(
            manifest.rules.refusal().is_none(),
            "{:?}",
            manifest.rules.refusal()
        );
        assert_eq!(manifest.version.as_deref(), Some("2026.10.11.1"));
        assert_eq!(manifest.rules.rules().len(), 1);
    }

    #[test]
    fn an_unknown_field_region_or_matcher_or_a_regex_is_refused_whole() {
        for (what, extra) in [
            ("unknown field", "colour = \"red\"\n"),
            ("regex", "regex = [\"^x\"]\n"),
            ("line_regex", "line_regex = [\"^x\"]\n"),
            ("unknown matcher", "fuzzy = [\"x\"]\n"),
        ] {
            let text = format!("{MINIMAL}{extra}");
            let manifest = parse_manifest("test", &text);
            assert!(manifest.rules.rules().is_empty(), "{what}");
            assert!(manifest.rules.refusal().is_some(), "{what}");
        }
        for region in [
            "osc_progress",
            "after_last_prompt_marker",
            "bottom_lines(x)",
            "nowhere",
        ] {
            let text = MINIMAL.replace("\"whole_recent\"", &format!("\"{region}\""));
            let manifest = parse_manifest("test", &text);
            assert!(manifest.rules.rules().is_empty(), "{region}");
            assert!(manifest.rules.refusal().is_some(), "{region}");
        }
    }

    #[test]
    fn malformed_toml_or_an_unknown_state_is_refused_and_never_panics() {
        for text in [
            "[[rules]\nid=",
            "",
            &MINIMAL.replace("\"blocked\"", "\"weird\""),
        ] {
            let manifest = parse_manifest("test", text);
            assert!(manifest.rules.rules().is_empty(), "{text}");
            assert!(
                matches!(
                    manifest.rules.refusal(),
                    Some(RuleRefusal::Unparsable { .. } | RuleRefusal::Invalid { .. })
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn an_over_limit_manifest_is_refused_whole() {
        let one = "[[rules]]\nid = \"r\"\nstate = \"idle\"\ncontains = [\"x\"]\n";
        let text = format!("id = \"claude\"\nversion = \"1\"\n{}", one.repeat(129));
        let manifest = parse_manifest("test", &text);
        assert_eq!(manifest.rules.rules(), []);
        assert!(matches!(
            manifest.rules.refusal(),
            Some(RuleRefusal::OverLimit { .. })
        ));
    }
}

/// The `word` field (Arc 17): the cause a screen-rule Waiting is drawn with.
#[cfg(test)]
mod rule_word_tests {
    use agentlemancer_core::domain::Cause;
    use agentlemancer_core::rules::RuleOutcome;

    use super::{compiled_in, parse_manifest};

    const BLOCKED: &str = r#"
id = "claude"
version = "1"

[[rules]]
id = "dialog"
state = "blocked"
contains = ["do you want to proceed?"]
"#;

    #[test]
    fn every_shipped_blocked_rule_names_its_word_and_no_other_rule_names_one() {
        let manifest = compiled_in();
        assert!(
            manifest.rules.refusal().is_none(),
            "{:?}",
            manifest.rules.refusal()
        );
        for rule in manifest.rules.rules() {
            let expected = match rule.id.as_str() {
                "bash_permission_prompt" | "generic_permission_prompt" => Some(Cause::Permission),
                "live_blocked_form" | "mcp_elicitation_prompt" => Some(Cause::Form),
                "dynamic_workflow_prompt" => Some(Cause::Question),
                "legacy_no_prompt_blocker" => Some(Cause::Screen),
                _ => None,
            };
            assert_eq!(rule.word, expected, "{}", rule.id);
            if rule.outcome != RuleOutcome::Blocked {
                assert_eq!(rule.word, None, "{} is not a blocked rule", rule.id);
            }
        }
    }

    #[test]
    fn every_cause_word_parses_into_its_cause() {
        for cause in Cause::ALL {
            let text = format!("{BLOCKED}word = \"{}\"\n", cause.word());
            let manifest = parse_manifest("test", &text);
            assert!(manifest.rules.refusal().is_none(), "{cause:?}");
            assert_eq!(
                manifest.rules.rules().first().and_then(|rule| rule.word),
                Some(cause)
            );
        }
        let manifest = parse_manifest("test", BLOCKED);
        assert_eq!(
            manifest.rules.rules().first().map(|rule| rule.word),
            Some(None),
            "a rule that states no word names none"
        );
    }

    #[test]
    fn an_unknown_or_mistyped_word_refuses_the_manifest_whole() {
        for extra in [
            "word = \"Bash\"\n",
            "word = \"Permission\"\n",
            "word = \"\"\n",
            "word = 3\n",
            "word = [\"form\"]\n",
        ] {
            let manifest = parse_manifest("test", &format!("{BLOCKED}{extra}"));
            assert!(manifest.rules.rules().is_empty(), "{extra}");
            assert!(manifest.rules.refusal().is_some(), "{extra}");
        }
    }
}

/// Today's engine on Claude Code 2.1.303's screens (bugfix-2 D7, `ADR-0040`): pinned whatever Rule
/// Tr does, because Rule Tr adds no screen power — these are what the shipped manifest already
/// picks on the measured dialog, the screen after a refusal, run 9's queued dialog, the question
/// form and the plan approval.
#[cfg(test)]
mod claude_2_1_303_screen_tests {
    use agentlemancer_core::rules::{PaneSurface, RuleOutcome};

    use super::compiled_in;

    /// A capture's screen: everything after its `# -------` header line.
    fn body(capture: &'static str) -> &'static str {
        capture
            .split_once("# -------")
            .and_then(|(_header, rest)| rest.split_once('\n'))
            .map_or(capture, |(_rest, screen)| screen)
    }

    fn pick(screen: &str) -> Option<(String, RuleOutcome)> {
        let manifest = compiled_in();
        let found = manifest.rules.evaluate(&PaneSurface {
            title: Some("✳ Claude Code"),
            screen: Some(screen),
        })?;
        let rule = manifest.rules.rule(found.rule)?;
        Some((rule.id.clone(), found.outcome))
    }

    #[test]
    fn the_2_1_303_screens_classify_as_measured() {
        for (capture, id, outcome) in [
            (
                include_str!(
                    "../../../docs/captures/2026-10-20-claude-2.1.303-permission-dialog.txt"
                ),
                "bash_permission_prompt",
                RuleOutcome::Blocked,
            ),
            (
                include_str!("../../../docs/captures/2026-10-20-claude-2.1.303-after-refusal.txt"),
                "live_prompt_box",
                RuleOutcome::Idle,
            ),
            (
                include_str!(
                    "../../../docs/captures/2026-10-20-claude-2.1.303-queued-subagent-dialog.txt"
                ),
                "bash_permission_prompt",
                RuleOutcome::Blocked,
            ),
            (
                include_str!("../../../docs/captures/2026-10-20-claude-2.1.303-question-form.txt"),
                "live_blocked_form",
                RuleOutcome::Blocked,
            ),
            (
                include_str!("../../../docs/captures/2026-10-20-claude-2.1.303-plan-approval.txt"),
                "legacy_no_prompt_blocker",
                RuleOutcome::Blocked,
            ),
        ] {
            assert_eq!(
                pick(body(capture)),
                Some((id.to_owned(), outcome)),
                "{}",
                capture.lines().next().unwrap_or_default()
            );
        }
    }
}

//! opencode's timing evidence (ADR-0049's slice-2 addendum): what the family read
//! keeps of each Session's message and part rows — role, `time.created`, `completed`, `parentID`
//! and, per message, the little its parts say (text kinds, `subtask`, `compaction`, `step-start`,
//! the latest content end) plus every tool and question interval — and the pure functions that
//! turn it into [`ExecutionSet`]s: Rule Ob (turns), Rule Om (model), Rule Ot (tool) and the
//! question half of Rule Ow (waiting). Never record text beyond a prefix classification.

use std::collections::HashMap;

use agentlemancer_core::ledger::timing::{
    EvidenceSources, Execution, ExecutionId, ExecutionSet, Interval, Proof, TimingEvidence,
};
use agentlemancer_core::ledger::{Decimal, FactSource, Reason, TimingReason};
use serde_json::Value;

use super::fold::MAX_ROW_BYTES;

/// A number read from a row: a non-negative integer, absent, or wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Num {
    Val(u64),
    Missing,
    Bad,
}

fn num(root: &Value, keys: &[&str]) -> Num {
    let mut at = root;
    for key in keys {
        match at.get(key) {
            None | Some(Value::Null) => return Num::Missing,
            Some(next) => at = next,
        }
    }
    match at {
        Value::Number(n) => n.as_u64().map_or(Num::Bad, Num::Val),
        _ => Num::Bad,
    }
}

fn text<'a>(root: &'a Value, keys: &[&str]) -> Option<&'a str> {
    let mut at = root;
    for key in keys {
        at = at.get(key)?;
    }
    at.as_str()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    User,
    Assistant,
}

struct Msg {
    id: String,
    role: Role,
    created: Num,
    completed: Num,
    parent: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextKind {
    /// `The following tool was executed by the user`: a `!cmd`.
    ShellRun,
    /// `<task…`: a background wake.
    Wake,
    Other,
}

/// What one message's parts add up to for timing.
#[derive(Default)]
struct Parts {
    texts: u32,
    synthetic_texts: u32,
    first_text: Option<TextKind>,
    subtask: bool,
    compaction: bool,
    step_start: bool,
    /// The latest of the text and reasoning parts' `time.end` and the tool parts' `state.time.start`.
    content_end: Option<u64>,
}

/// One tool or question part's interval.
struct Span {
    part: String,
    start: Num,
    end: Num,
}

/// One Session's rows, folded for timing.
#[derive(Default)]
pub(super) struct MemberFold {
    session: String,
    messages: Vec<Msg>,
    index: HashMap<String, usize>,
    parts: HashMap<String, Parts>,
    tools: Vec<Span>,
    questions: Vec<Span>,
    /// A row that is not a record of the shape this fold reads.
    malformed: bool,
}

impl MemberFold {
    pub(super) fn new(session: &str) -> Self {
        Self {
            session: session.to_owned(),
            ..Self::default()
        }
    }

    fn object(data: Option<&[u8]>) -> Option<Value> {
        let bytes = data?;
        if bytes.len() as u64 > MAX_ROW_BYTES {
            return None;
        }
        serde_json::from_slice::<Value>(bytes)
            .ok()
            .filter(Value::is_object)
    }

    /// Folds one message row.
    pub(super) fn message(&mut self, id: &str, data: Option<&[u8]>) {
        let Some(info) = Self::object(data) else {
            self.malformed = true;
            return;
        };
        let role = match info.get("role").and_then(Value::as_str) {
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            // Another role is the root fold's `unsupported`; it has no timing meaning here.
            Some(_) => return,
            None => {
                self.malformed = true;
                return;
            }
        };
        self.index.insert(id.to_owned(), self.messages.len());
        self.messages.push(Msg {
            id: id.to_owned(),
            role,
            created: num(&info, &["time", "created"]),
            completed: num(&info, &["time", "completed"]),
            parent: text(&info, &["parentID"]).map(str::to_owned),
        });
    }

    /// Folds one part row.
    pub(super) fn part(&mut self, part_id: &str, message_id: &str, data: Option<&[u8]>) {
        let Some(part) = Self::object(data) else {
            self.malformed = true;
            return;
        };
        let Some(kind) = part.get("type").and_then(Value::as_str) else {
            self.malformed = true;
            return;
        };
        if !self.index.contains_key(message_id) {
            return;
        }
        let parts = self.parts.entry(message_id.to_owned()).or_default();
        let raise = |held: &mut Option<u64>, value: Num| {
            if let Num::Val(v) = value {
                *held = Some(held.map_or(v, |h| h.max(v)));
            }
        };
        match kind {
            "text" => {
                parts.texts += 1;
                let synthetic = part.get("synthetic").and_then(Value::as_bool) == Some(true);
                if synthetic {
                    parts.synthetic_texts += 1;
                }
                if parts.first_text.is_none() {
                    let body = part.get("text").and_then(Value::as_str).unwrap_or_default();
                    parts.first_text = Some(
                        if body.starts_with("The following tool was executed by the user") {
                            TextKind::ShellRun
                        } else if body.starts_with("<task") {
                            TextKind::Wake
                        } else {
                            TextKind::Other
                        },
                    );
                }
                raise(&mut parts.content_end, num(&part, &["time", "end"]));
            }
            "reasoning" => raise(&mut parts.content_end, num(&part, &["time", "end"])),
            "step-start" => parts.step_start = true,
            "subtask" => parts.subtask = true,
            "compaction" => parts.compaction = true,
            "tool" => {
                let start = num(&part, &["state", "time", "start"]);
                let end = num(&part, &["state", "time", "end"]);
                raise(&mut parts.content_end, start);
                let span = Span {
                    part: part_id.to_owned(),
                    start,
                    end,
                };
                match part.get("tool").and_then(Value::as_str) {
                    Some("question") => self.questions.push(span),
                    // The envelope of a child Session: the child's own work counts.
                    Some("task") => {}
                    _ => self.tools.push(span),
                }
            }
            _ => {}
        }
    }
}

fn decimal(value: u64) -> Decimal {
    Decimal::from_u64(value)
}

fn interval(start: u64, end: u64) -> Option<Interval> {
    Interval::new(decimal(start), decimal(end)).ok()
}

fn insert(set: &mut ExecutionSet, id: String, start: u64, end: u64, proof: Proof) {
    match interval(start, end) {
        Some(wall) => set.insert(Execution {
            id: ExecutionId::new(id),
            wall,
            wall_proof: proof,
            busy: wall.length(),
            busy_proof: proof,
        }),
        None => set.malformed(),
    }
}

/// The family's timing rows: the root's fold first, then each descendant's.
#[derive(Default)]
pub(super) struct TimingSet {
    pub(super) members: Vec<MemberFold>,
    /// The family hit `MAX_FAMILY_MEMBERS`: model, tool and waiting time are lower bounds.
    pub(super) truncated: bool,
}

/// How the Session's ownership and rows stand for timing (ADR-0049).
pub(super) enum Standing {
    Observed,
    Unowned(Reason),
    Unobserved(Reason),
}

impl TimingSet {
    /// The evidence of the family read.
    pub(super) fn evidence(&self, standing: &Standing) -> TimingEvidence {
        let sets = || match standing {
            Standing::Observed => ExecutionSet::default(),
            Standing::Unowned(reason) => ExecutionSet::unowned(*reason),
            Standing::Unobserved(reason) => ExecutionSet::unobserved(*reason),
        };
        let mut evidence = TimingEvidence {
            turn: sets(),
            model_wall: sets(),
            tool: sets(),
            waiting: sets(),
            sources: EvidenceSources {
                turn: FactSource::MessageRows,
                model: FactSource::MessageAndPartRows,
                tool: FactSource::ToolParts,
                waiting: FactSource::PartsAndEventLog,
            },
            ..TimingEvidence::default()
        };
        if !matches!(standing, Standing::Observed) {
            return evidence;
        }
        let Some(root) = self.members.first() else {
            return evidence;
        };
        if self.members.iter().any(|m| m.malformed) {
            evidence.turn.malformed();
            evidence.model_wall.malformed();
            evidence.tool.malformed();
            evidence.waiting.malformed();
            return evidence;
        }
        Self::turns(root, &mut evidence);
        for member in &self.members {
            member.requests(&mut evidence.model_wall);
            for tool in &member.tools {
                match (tool.start, tool.end) {
                    (Num::Val(start), Num::Val(end)) => insert(
                        &mut evidence.tool,
                        format!("{}#{}", member.session, tool.part),
                        start,
                        end,
                        Proof::Native,
                    ),
                    (Num::Bad, _) | (_, Num::Bad) => evidence.tool.malformed(),
                    _ => evidence.tool.lose(TimingReason::NativeIntervalIncomplete),
                }
            }
            for question in &member.questions {
                match (question.start, question.end) {
                    (Num::Val(start), Num::Val(end)) => insert(
                        &mut evidence.waiting,
                        format!("{}#{}", member.session, question.part),
                        start,
                        end,
                        Proof::Native,
                    ),
                    (Num::Bad, _) | (_, Num::Bad) => evidence.waiting.malformed(),
                    _ => evidence
                        .waiting
                        .lose(TimingReason::NativeIntervalIncomplete),
                }
            }
        }
        if self.truncated {
            evidence
                .model_wall
                .lose(TimingReason::NativeIntervalIncomplete);
            evidence.tool.lose(TimingReason::NativeIntervalIncomplete);
            evidence
                .waiting
                .lose(TimingReason::NativeIntervalIncomplete);
        }
        evidence
    }

    /// Rule Ob over the root's messages.
    fn turns(root: &MemberFold, evidence: &mut TimingEvidence) {
        // The latest `completed` of the assistants answering each user message, and whether one
        // has none (a crash).
        let mut answers: HashMap<&str, (Option<u64>, bool, bool)> = HashMap::new();
        for message in &root.messages {
            if message.role != Role::Assistant {
                continue;
            }
            let Some(parent) = message.parent.as_deref() else {
                continue;
            };
            let entry = answers.entry(parent).or_insert((None, false, false));
            match message.completed {
                Num::Val(done) => entry.0 = Some(entry.0.map_or(done, |held| held.max(done))),
                Num::Missing => entry.1 = true,
                Num::Bad => entry.2 = true,
            }
        }
        let mut segments: Vec<(u64, u64)> = Vec::new();
        for message in &root.messages {
            if message.role != Role::User {
                continue;
            }
            let parts = root.parts.get(&message.id);
            let (human, segment) = match parts {
                None => (false, false),
                Some(parts) if parts.compaction => (false, false),
                Some(parts) => {
                    let all_synthetic = parts.texts > 0 && parts.synthetic_texts == parts.texts;
                    let human = (parts.texts > parts.synthetic_texts)
                        || parts.subtask
                        || (all_synthetic && parts.first_text == Some(TextKind::ShellRun));
                    (human, !human && all_synthetic)
                }
            };
            if !(human || segment) {
                continue;
            }
            // A start no assistant answers is no turn (`noReply`); a segment nobody answers, no
            // segment.
            let Some((end, missing, bad)) = answers.get(message.id.as_str()).copied() else {
                continue;
            };
            let Num::Val(created) = message.created else {
                if message.created == Num::Bad {
                    evidence.turn.malformed();
                } else {
                    evidence.turn.lose(TimingReason::NativeIntervalIncomplete);
                }
                continue;
            };
            if bad {
                evidence.turn.malformed();
                continue;
            }
            if missing {
                evidence.turn.lose(TimingReason::NativeIntervalIncomplete);
                continue;
            }
            let Some(end) = end else {
                evidence.turn.lose(TimingReason::NativeIntervalIncomplete);
                continue;
            };
            insert(
                &mut evidence.turn,
                format!("{}#turn:{}", root.session, message.id),
                created,
                end,
                Proof::Native,
            );
            segments.push((created, end));
        }
        // The turns an ask edge is clipped to: the union of the segments.
        segments.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::new();
        for (start, end) in segments {
            match merged.last_mut() {
                Some(last) if start <= last.1 => last.1 = last.1.max(end),
                _ => merged.push((start, end)),
            }
        }
        evidence.history_from = merged.first().map(|(start, _)| decimal(*start));
        evidence.turns_for_clipping = merged
            .iter()
            .filter_map(|(start, end)| interval(*start, *end))
            .collect();
    }
}

impl MemberFold {
    /// Rule Om: each assistant with a `step-start` part is one request,
    /// `[time.created, latest content end]`.
    fn requests(&self, set: &mut ExecutionSet) {
        for message in &self.messages {
            if message.role != Role::Assistant {
                continue;
            }
            let Some(parts) = self.parts.get(&message.id).filter(|p| p.step_start) else {
                continue;
            };
            match (message.created, parts.content_end) {
                (Num::Val(start), Some(end)) => insert(
                    set,
                    format!("{}#{}", self.session, message.id),
                    start,
                    end,
                    Proof::Stamps,
                ),
                (Num::Bad, _) => set.malformed(),
                _ => set.lose(TimingReason::NativeIntervalIncomplete),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test's failed `unwrap` is its failure"
    )]

    use agentlemancer_core::ledger::{Fact, Span as Millis};
    use serde_json::json;

    use super::*;

    fn bytes(value: &Value) -> Vec<u8> {
        serde_json::to_vec(value).unwrap()
    }

    /// A root with one assistant message and one tool part whose `state.time` is `(start, end)`.
    fn tooled(start: &Value, end: &Value) -> MemberFold {
        let mut fold = MemberFold::new("ses_a");
        fold.message(
            "m1",
            Some(&bytes(
                &json!({"role": "assistant", "time": {"created": 1}}),
            )),
        );
        fold.part(
            "p1",
            "m1",
            Some(&bytes(&json!({"type": "tool", "tool": "bash",
                "state": {"time": {"start": start, "end": end}}}))),
        );
        fold
    }

    fn tool_wall(fold: MemberFold) -> Fact<Millis> {
        TimingSet {
            members: vec![fold],
            truncated: false,
        }
        .evidence(&Standing::Observed)
        .tool
        .wall(FactSource::ToolParts)
        .fact
    }

    #[test]
    fn a_clock_is_a_whole_number_or_absent_and_nothing_else() {
        assert_eq!(
            tool_wall(tooled(&json!(1), &json!(5))),
            Fact::Exact(Millis::from_millis(4))
        );
        assert_eq!(
            tool_wall(tooled(&Value::Null, &json!(5))),
            Fact::Unknown(Reason::NotRecorded),
            "an absent clock is a lost interval, not a zero"
        );
        for bad in [
            json!(1.5),
            json!(-1),
            json!("1"),
            json!(true),
            json!([1]),
            json!(1.844_674_407_370_955_2e19),
        ] {
            assert_eq!(
                tool_wall(tooled(&bad, &json!(5))),
                Fact::Unknown(Reason::MalformedRecord),
                "{bad}"
            );
        }
        assert_eq!(
            tool_wall(tooled(&json!(9), &json!(5))),
            Fact::Unknown(Reason::MalformedRecord),
            "an end before its start is malformed, never clamped"
        );
    }

    #[test]
    fn a_request_and_a_turn_read_the_same_boundaries() {
        let request = |created: Value| {
            let mut fold = MemberFold::new("ses_a");
            fold.message(
                "m1",
                Some(&bytes(
                    &json!({"role": "assistant", "time": {"created": created}}),
                )),
            );
            fold.part("s1", "m1", Some(&bytes(&json!({"type": "step-start"}))));
            fold.part(
                "t1",
                "m1",
                Some(&bytes(
                    &json!({"type": "text", "text": "x", "time": {"end": 9}}),
                )),
            );
            TimingSet {
                members: vec![fold],
                truncated: false,
            }
            .evidence(&Standing::Observed)
            .model_wall
            .wall(FactSource::MessageAndPartRows)
            .fact
        };
        assert_eq!(request(json!(4)), Fact::Estimated(Millis::from_millis(5)));
        assert_eq!(request(Value::Null), Fact::Unknown(Reason::NotRecorded));
        for bad in [json!(2.5), json!(-4), json!("4"), json!(false)] {
            assert_eq!(
                request(bad.clone()),
                Fact::Unknown(Reason::MalformedRecord),
                "{bad}"
            );
        }
        // A backwards request (created after its content ended) is malformed.
        assert_eq!(request(json!(10)), Fact::Unknown(Reason::MalformedRecord));

        let turn = |completed: Value| {
            let mut fold = MemberFold::new("ses_a");
            fold.message(
                "u1",
                Some(&bytes(&json!({"role": "user", "time": {"created": 10}}))),
            );
            fold.part(
                "x1",
                "u1",
                Some(&bytes(&json!({"type": "text", "text": "hi"}))),
            );
            fold.message(
                "a1",
                Some(&bytes(&json!({"role": "assistant", "parentID": "u1",
                    "time": {"created": 11, "completed": completed}}))),
            );
            TimingSet {
                members: vec![fold],
                truncated: false,
            }
            .evidence(&Standing::Observed)
            .turn
            .wall(FactSource::MessageRows)
            .fact
        };
        assert_eq!(turn(json!(60)), Fact::Exact(Millis::from_millis(50)));
        assert_eq!(turn(Value::Null), Fact::Unknown(Reason::NotRecorded));
        for bad in [json!(60.5), json!("60"), json!(true)] {
            assert_eq!(
                turn(bad.clone()),
                Fact::Unknown(Reason::MalformedRecord),
                "{bad}"
            );
        }
        assert_eq!(turn(json!(5)), Fact::Unknown(Reason::MalformedRecord));
    }

    #[test]
    fn a_family_cut_at_its_cap_loses_waiting_coverage_with_model_and_tool() {
        let evidence = |truncated| {
            let mut fold = MemberFold::new("ses_a");
            fold.message(
                "m1",
                Some(&bytes(
                    &json!({"role": "assistant", "time": {"created": 1}}),
                )),
            );
            fold.part(
                "q1",
                "m1",
                Some(&bytes(&json!({"type": "tool", "tool": "question",
                    "state": {"time": {"start": 100, "end": 200}}}))),
            );
            TimingSet {
                members: vec![fold],
                truncated,
            }
            .evidence(&Standing::Observed)
        };
        let whole = evidence(false).waiting.wall(FactSource::PartsAndEventLog);
        assert_eq!(whole.fact, Fact::Exact(Millis::from_millis(100)));
        let cut = evidence(true).waiting.wall(FactSource::PartsAndEventLog);
        assert_eq!(cut.fact, Fact::Partial(Millis::from_millis(100)));
        assert_eq!(cut.reasons, vec![TimingReason::NativeIntervalIncomplete]);
    }

    /// Rule Ob: an assistant message with no `completed` makes its human start's turn
    /// incomplete even when a sibling assistant under the same `parentID` did complete.
    #[test]
    fn a_continuation_without_completed_leaves_its_turn_incomplete() {
        let mut fold = MemberFold::new("ses_a");
        for (user, created) in [("u1", 10), ("u2", 100)] {
            fold.message(
                user,
                Some(&bytes(
                    &json!({"role": "user", "time": {"created": created}}),
                )),
            );
            fold.part(
                &format!("x{user}"),
                user,
                Some(&bytes(&json!({"type": "text", "text": "hi"}))),
            );
        }
        for (id, parent, created, completed) in [
            ("a1", "u1", 11, Some(20)),
            ("a2", "u1", 25, None),
            ("a3", "u2", 101, Some(150)),
        ] {
            let time = match completed {
                Some(done) => json!({"created": created, "completed": done}),
                None => json!({"created": created}),
            };
            fold.message(
                id,
                Some(&bytes(
                    &json!({"role": "assistant", "parentID": parent, "time": time}),
                )),
            );
        }
        let turn = TimingSet {
            members: vec![fold],
            truncated: false,
        }
        .evidence(&Standing::Observed)
        .turn
        .wall(FactSource::MessageRows);
        assert_eq!(turn.fact, Fact::Partial(Millis::from_millis(50)));
        assert_eq!(turn.reasons, vec![TimingReason::NativeIntervalIncomplete]);
    }
}

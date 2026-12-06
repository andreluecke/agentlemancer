//! Claude Code's timing evidence (ADR-0049's slice-2 addendum): what the folds keep
//! of each transcript for the four stats, and the pure functions that turn it into
//! [`ExecutionSet`]s — Rule Cs (turn starts), Rule Ta (what each `turn_duration` record is), Rule Cw
//! (waiting), Rule Cm (model) and Rule Cu (tool). Nothing here reads a file or a clock; a stamp is
//! epoch nanoseconds (`parse_stamp`), converted to exact milliseconds only at an interval.

use std::collections::{BTreeMap, BTreeSet};

use agentlemancer_core::ledger::timing::{
    Execution, ExecutionId, ExecutionSet, Interval, PendingTool, Proof,
};
use agentlemancer_core::ledger::{Decimal, TimingReason};
use serde_json::Value;

use super::{Markers, Operand, TurnClass};

/// Epoch nanoseconds.
pub(super) type Ns = i128;

/// The measured bound of Rule Ta (D5 O10, amendment A1): 100 ms, in nanoseconds.
const REACH_BACK_NS: Ns = 100_000_000;

/// An epoch-nanosecond stamp as exact milliseconds.
pub(super) fn millis(at: Ns) -> Option<Decimal> {
    Decimal::from_scaled(u128::try_from(at).ok()?, 6)
}

fn interval(start: Ns, end: Ns) -> Option<Interval> {
    Interval::new(millis(start)?, millis(end)?).ok()
}

// ---- what a transcript file keeps -----------------------------------------------------------------

/// One `tool_use` block.
struct ToolUse {
    id: String,
    name: String,
    at: Option<Ns>,
    background: bool,
    uuid: Option<String>,
}

/// One `tool_result` block.
struct ToolResult {
    at: Option<Ns>,
    /// The result is only the launch stub of a background shell or a detached call.
    stub: bool,
}

/// The assistant records of one request.
#[derive(Default)]
pub(super) struct Block {
    latest: Option<Ns>,
    unstamped: bool,
    /// The `message.id`s of its records (their attribution is the request's).
    pub(super) messages: BTreeSet<String>,
}

/// One request (or, before `api-request` records, one message): its id, the `message.id`s of its
/// assistant records (`None`: it has none) and its execution when it could be timed.
pub(super) type RequestEntry = (String, Option<BTreeSet<String>>, Option<Execution>);

/// What one transcript file (the main one or a subagent's) keeps for timing: its requests, tools,
/// results and notifications. Never record text.
#[derive(Default)]
pub(super) struct FileTiming {
    /// `api-request` id → stamp (`None`: no usable stamp).
    requests: BTreeMap<String, Option<Ns>>,
    pub(super) blocks: BTreeMap<String, Block>,
    /// Fallback for a transcript with no `api-request`: `message.id` → (the user record before
    /// its first block, its last block).
    messages: BTreeMap<String, (Option<Ns>, Option<Ns>)>,
    last_user: Option<Ns>,
    tool_uses: Vec<ToolUse>,
    seen_tools: BTreeSet<String>,
    results: BTreeMap<String, ToolResult>,
    /// `tool_use_id` → the stamp of the first `<task-notification>` naming it.
    notes: BTreeMap<String, Option<Ns>>,
}

/// The text of a message's content: a string, or the `text` blocks joined.
fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| {
                (block.get("type").and_then(Value::as_str) == Some("text"))
                    .then(|| block.get("text").and_then(Value::as_str))
                    .flatten()
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The text of one `tool_result` block's content.
fn result_text(content: Option<&Value>) -> String {
    content.map(text_of).unwrap_or_default()
}

impl FileTiming {
    /// Folds one own record (`owned == Some(true)`).
    pub(super) fn record(&mut self, kind: &str, record: &Value, stamp: Option<Ns>) {
        match kind {
            "api-request" => {
                if let Some(id) = record.get("id").and_then(Value::as_str) {
                    self.requests.entry(id.to_owned()).or_insert(stamp);
                }
            }
            "assistant" => self.assistant(record, stamp),
            "user" => self.user(record, stamp),
            // A notification absorbed into a running turn is written as a queued command.
            "attachment" => {
                if let Some(prompt) = record
                    .get("attachment")
                    .and_then(|a| a.get("prompt"))
                    .and_then(Value::as_str)
                {
                    self.notes(prompt, stamp);
                }
            }
            _ => {}
        }
    }

    fn assistant(&mut self, record: &Value, stamp: Option<Ns>) {
        let flag = |key: &str| record.get(key).and_then(Value::as_bool) == Some(true);
        let message = record.get("message");
        let synthetic =
            message.and_then(|m| m.get("model")).and_then(Value::as_str) == Some("<synthetic>");
        if flag("isApiErrorMessage") || synthetic {
            return;
        }
        let message_id = message
            .and_then(|m| m.get("id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(request) = record.get("requestRef").and_then(Value::as_str) {
            let block = self.blocks.entry(request.to_owned()).or_default();
            match stamp {
                Some(at) => block.latest = Some(block.latest.map_or(at, |l| l.max(at))),
                None => block.unstamped = true,
            }
            if let Some(id) = &message_id {
                block.messages.insert(id.clone());
            }
        }
        if let Some(id) = message_id {
            let held = self.messages.entry(id).or_insert((self.last_user, stamp));
            held.1 = match (held.1, stamp) {
                (Some(a), Some(b)) => Some(a.max(b)),
                _ => None,
            };
        }
        let uuid = record
            .get("uuid")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let Some(blocks) = message
            .and_then(|m| m.get("content"))
            .and_then(Value::as_array)
        else {
            return;
        };
        for block in blocks {
            if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                continue;
            }
            let Some(id) = block.get("id").and_then(Value::as_str) else {
                continue;
            };
            if !self.seen_tools.insert(id.to_owned()) {
                continue;
            }
            self.tool_uses.push(ToolUse {
                id: id.to_owned(),
                name: block
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                at: stamp,
                background: block
                    .get("input")
                    .and_then(|input| input.get("run_in_background"))
                    .and_then(Value::as_bool)
                    == Some(true),
                uuid: uuid.clone(),
            });
        }
    }

    fn user(&mut self, record: &Value, stamp: Option<Ns>) {
        self.last_user = stamp;
        let Some(content) = record.get("message").and_then(|m| m.get("content")) else {
            return;
        };
        if let Value::Array(blocks) = content {
            for block in blocks {
                if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                    continue;
                }
                let Some(id) = block.get("tool_use_id").and_then(Value::as_str) else {
                    continue;
                };
                let text = result_text(block.get("content"));
                let stub = text.starts_with("Command running in background with ID:")
                    || text.starts_with("[Still running.");
                self.results
                    .entry(id.to_owned())
                    .or_insert(ToolResult { at: stamp, stub });
            }
        }
        self.notes(&text_of(content), stamp);
    }

    /// Records every tool use a `<task-notification>` in `text` names, at `stamp`.
    fn notes(&mut self, text: &str, stamp: Option<Ns>) {
        if !text.contains("<task-notification>") {
            return;
        }
        let mut rest = text;
        while let Some(open) = rest.find("<tool-use-id>") {
            rest = &rest[open + "<tool-use-id>".len()..];
            let Some(close) = rest.find("</tool-use-id>") else {
                break;
            };
            self.notes.entry(rest[..close].to_owned()).or_insert(stamp);
            rest = &rest[close..];
        }
    }

    /// Rule Cu over this file: launches, foreground executions (pending a hook) and losses.
    /// `file` keys the identities; `agent` is the subagent file's agent id.
    pub(super) fn tools(
        &self,
        file: &str,
        agent: Option<&str>,
        copied: &dyn Fn(Option<&str>) -> bool,
        set: &mut ExecutionSet,
        pending: &mut Vec<PendingTool>,
    ) {
        for tool in &self.tool_uses {
            if matches!(tool.name.as_str(), "AskUserQuestion" | "Agent" | "Task")
                || copied(tool.uuid.as_deref())
            {
                continue;
            }
            let result = self.results.get(&tool.id);
            let launch = tool.background || result.is_some_and(|r| r.stub);
            if launch {
                let end = self.notes.get(&tool.id).copied().flatten();
                match (tool.at, end) {
                    (Some(start), Some(end)) => match interval(start, end) {
                        Some(wall) => set.insert(Execution {
                            id: ExecutionId::new(format!("{file}#{}", tool.id)),
                            wall,
                            wall_proof: Proof::Stamps,
                            busy: wall.length(),
                            busy_proof: Proof::Stamps,
                        }),
                        None => set.malformed(),
                    },
                    _ => set.lose(TimingReason::NativeIntervalIncomplete),
                }
                continue;
            }
            let (Some(start), Some(end)) = (tool.at, result.and_then(|r| r.at)) else {
                set.lose(TimingReason::NativeIntervalIncomplete);
                continue;
            };
            match (interval(start, end), millis(end)) {
                (Some(stamps), Some(result_at)) => pending.push(PendingTool {
                    tool_use_id: tool.id.clone(),
                    agent: agent.map(str::to_owned),
                    stamps,
                    result_at,
                }),
                _ => set.malformed(),
            }
        }
    }

    /// Rule Cm over this file: one execution per request that has a block, a loss per request
    /// that has none; the per-message fallback when the file holds no `api-request`. Returns the
    /// requests (id → the message ids of its blocks) a request-bearing file holds, for the
    /// checkpoint's attribution.
    pub(super) fn models(
        &self,
        file: &str,
        copied_request: &dyn Fn(&Block) -> bool,
        copied_message: &dyn Fn(&str) -> bool,
        set: &mut ExecutionSet,
    ) -> Vec<RequestEntry> {
        let mut requests = Vec::new();
        if self.requests.is_empty() {
            for (id, (before, last)) in &self.messages {
                if copied_message(id) {
                    continue;
                }
                let mut run = None;
                match (before, last) {
                    (Some(start), Some(end)) => match interval(*start, *end) {
                        Some(wall) => {
                            let execution = Execution {
                                id: ExecutionId::new(format!("{file}#msg:{id}")),
                                wall,
                                wall_proof: Proof::Stamps,
                                busy: wall.length(),
                                busy_proof: Proof::Stamps,
                            };
                            set.insert(execution.clone());
                            run = Some(execution);
                        }
                        None => set.malformed(),
                    },
                    _ => set.lose(TimingReason::NativeIntervalIncomplete),
                }
                // Before Claude Code wrote `api-request` records, a message is its own request.
                requests.push((id.clone(), Some(BTreeSet::from([id.clone()])), run));
            }
            return requests;
        }
        for (id, start) in &self.requests {
            let block = self.blocks.get(id);
            if block.is_some_and(copied_request) {
                continue;
            }
            let end = block.filter(|b| !b.unstamped).and_then(|b| b.latest);
            let mut run = None;
            match (start, end) {
                (Some(start), Some(end)) => match interval(*start, end) {
                    Some(wall) => {
                        let execution = Execution {
                            id: ExecutionId::new(format!("req#{id}")),
                            wall,
                            wall_proof: Proof::Stamps,
                            busy: wall.length(),
                            busy_proof: Proof::Stamps,
                        };
                        set.insert(execution.clone());
                        run = Some(execution);
                    }
                    None => set.malformed(),
                },
                _ => set.lose(TimingReason::NativeIntervalIncomplete),
            }
            requests.push((id.clone(), block.map(|b| b.messages.clone()), run));
        }
        requests
    }
}

// ---- the main transcript's turn events -------------------------------------------------------------

/// One record of the main transcript that Rules Cs and Ta read, in file order.
enum Event {
    Start {
        at: Ns,
        uuid: Option<String>,
    },
    Dequeue {
        at: Ns,
    },
    Summary,
    Activity {
        at: Ns,
    },
    Turn {
        at: Option<Ns>,
        duration: Operand,
        uuid: Option<String>,
        /// The record immediately before it (a `file-history-snapshot` skipped) was a
        /// `stop_hook_summary`.
        after_summary: bool,
    },
}

/// The main transcript's turn events.
#[derive(Default)]
pub(super) struct MainTiming {
    events: Vec<Event>,
    prev_summary: bool,
}

fn text_has_teammate(record: &Value) -> bool {
    record
        .get("message")
        .and_then(|m| m.get("content"))
        .is_some_and(|content| text_of(content).contains("<teammate-message"))
}

fn is_tool_result(record: &Value) -> bool {
    record
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
        .is_some_and(|blocks| {
            !blocks.is_empty()
                && blocks
                    .iter()
                    .all(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
        })
}

impl MainTiming {
    /// Folds one own record of the main transcript. `class` is `classify`'s answer for a `user`
    /// record.
    pub(super) fn record(
        &mut self,
        kind: &str,
        record: &Value,
        mk: Markers,
        class: Option<&TurnClass>,
        stamp: Option<Ns>,
        uuid: Option<&str>,
    ) {
        if kind == "file-history-snapshot" {
            return;
        }
        let after_summary = std::mem::take(&mut self.prev_summary);
        let uuid = uuid.map(str::to_owned);
        match kind {
            "queue-operation" => {
                if record.get("operation").and_then(Value::as_str) == Some("dequeue")
                    && let Some(at) = stamp
                {
                    self.events.push(Event::Dequeue { at });
                }
            }
            "user" => {
                let Some(at) = stamp else { return };
                if mk.sidechain {
                    return;
                }
                let origin = record.get("turnOrigin").and_then(Value::as_str);
                let prompt = record
                    .get("promptId")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty());
                let human = matches!(class, Some(TurnClass::Turn)) || origin == Some("human");
                let segment = prompt
                    && match origin {
                        Some(origin) => origin != "human",
                        None => !mk.meta && !is_tool_result(record) && text_has_teammate(record),
                    };
                if human || segment {
                    self.events.push(Event::Start { at, uuid });
                } else if is_tool_result(record) {
                    self.events.push(Event::Activity { at });
                }
            }
            "assistant" => {
                if !mk.sidechain
                    && let Some(at) = stamp
                {
                    self.events.push(Event::Activity { at });
                }
            }
            "system" => match record.get("subtype").and_then(Value::as_str) {
                Some("stop_hook_summary") => {
                    self.prev_summary = true;
                    self.events.push(Event::Summary);
                    if let Some(at) = stamp {
                        self.events.push(Event::Activity { at });
                    }
                }
                Some("turn_duration") => {
                    let duration = match record.get("durationMs") {
                        Some(Value::Number(n)) => {
                            n.as_u64().map_or(Operand::Refused, Operand::Value)
                        }
                        _ => Operand::Absent,
                    };
                    self.events.push(Event::Turn {
                        at: stamp,
                        duration,
                        uuid,
                        after_summary,
                    });
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// One turn: the span between a start record (a dequeue grouped with the user record that follows
/// it) and its end.
struct Turn {
    start: Ns,
    /// The other stamp of a grouped dequeue.
    alt: Option<Ns>,
    /// Index of its first record in the events.
    first: usize,
    copied: bool,
    /// An ordinary `turn_duration` record: (its stamp, the timer's implied start, the duration).
    ordinary: Option<(Ns, Ns, Ns)>,
    /// The stamp of a deferral aggregate that closes it, when no ordinary record does.
    aggregate: Option<Ns>,
}

/// What Rules Ta and Cw make of the main transcript: the turn set and the waiting set.
pub(super) fn turns(
    main: &MainTiming,
    copied: &dyn Fn(Option<&str>) -> bool,
    turn: &mut ExecutionSet,
    waiting: &mut ExecutionSet,
) {
    let events = &main.events;
    // Rule Cs: the turns, a dequeue grouped with the start record that follows it.
    let mut turns: Vec<Turn> = Vec::new();
    let mut pending: Option<(usize, Ns)> = None;
    let lone = |turns: &mut Vec<Turn>, first: usize, at: Ns| {
        turns.push(Turn {
            start: at,
            alt: None,
            first,
            copied: false,
            ordinary: None,
            aggregate: None,
        });
    };
    for (index, event) in events.iter().enumerate() {
        match event {
            Event::Dequeue { at } => {
                if let Some((first, held)) = pending.replace((index, *at)) {
                    lone(&mut turns, first, held);
                }
            }
            Event::Start { at, uuid } => {
                let (first, start, alt) = match pending.take() {
                    Some((first, dequeued)) => (first, dequeued.min(*at), Some(dequeued.max(*at))),
                    None => (index, *at, None),
                };
                turns.push(Turn {
                    start,
                    alt,
                    first,
                    copied: copied(uuid.as_deref()),
                    ordinary: None,
                    aggregate: None,
                });
            }
            _ => {}
        }
    }
    if let Some((first, held)) = pending {
        lone(&mut turns, first, held);
    }
    // Rule Ta, over every own `turn_duration` record.
    let near = |stamp: Ns, implied: Ns| (stamp - implied).abs() <= REACH_BACK_NS;
    for (index, event) in events.iter().enumerate() {
        let Event::Turn {
            at,
            duration,
            uuid,
            after_summary,
        } = event
        else {
            continue;
        };
        if copied(uuid.as_deref()) {
            continue;
        }
        let d = match duration {
            Operand::Value(d) => Ns::from(*d) * 1_000_000,
            Operand::Refused => {
                turn.malformed();
                continue;
            }
            Operand::Absent => {
                turn.lose(TimingReason::NativeIntervalIncomplete);
                continue;
            }
        };
        let Some(s) = *at else {
            turn.lose(TimingReason::NativeIntervalIncomplete);
            continue;
        };
        let implied = s - d;
        let k = turns.iter().rposition(|t| t.first < index && t.start <= s);
        let outside = k.is_some_and(|k| {
            events[turns[k].first..index]
                .iter()
                .any(|e| matches!(e, Event::Summary))
                && !after_summary
        });
        if let Some(k) = k
            && !outside
            && implied >= turns[k].start - REACH_BACK_NS
        {
            turns[k].ordinary = Some((s, implied, d));
            continue;
        }
        let pool = match k {
            Some(k) if !outside => &turns[..k],
            _ => &turns[..],
        };
        let candidates: Vec<usize> = pool
            .iter()
            .enumerate()
            .filter(|(_, t)| near(t.start, implied) || t.alt.is_some_and(|alt| near(alt, implied)))
            .map(|(at, _)| at)
            .collect();
        if candidates.len() != 1 {
            turn.lose(TimingReason::NativeIntervalIncomplete);
            continue;
        }
        if let Some(k) = k
            && !outside
            && turns[k].ordinary.is_none()
        {
            turns[k].aggregate = Some(s);
        }
    }
    // Ends: an ordinary record, a closing aggregate, or the last record of the turn (Rule Ta 5).
    for index in 0..turns.len() {
        if turns[index].copied {
            continue;
        }
        let t = &turns[index];
        let (start, end, proof, wait) = if let Some((s, implied, d)) = t.ordinary {
            let start = t.start.min(implied);
            (start, s, Proof::Native, Some(s - start - d))
        } else if let Some(s) = t.aggregate {
            (t.start, s, Proof::Native, None)
        } else {
            // `start <= stamp < next start`: by stamp, not by file position (a result written after
            // the next turn's dequeue still ends the turn that was waiting for it).
            let next = turns.get(index + 1).map(|n| n.start);
            let last = events[t.first..]
                .iter()
                .filter_map(|e| match e {
                    Event::Activity { at } if *at >= t.start && next.is_none_or(|n| *at < n) => {
                        Some(*at)
                    }
                    _ => None,
                })
                .max();
            let Some(end) = last else {
                turn.lose(TimingReason::NativeIntervalIncomplete);
                waiting.lose(TimingReason::NativeIntervalIncomplete);
                continue;
            };
            (t.start, end, Proof::Stamps, None)
        };
        let Some(wall) = interval(start, end) else {
            turn.malformed();
            waiting.malformed();
            continue;
        };
        turn.insert(Execution {
            id: ExecutionId::new(format!("turn#{}#{}", t.start, t.first)),
            wall,
            wall_proof: proof,
            busy: wall.length(),
            busy_proof: proof,
        });
        match wait {
            Some(wait) => {
                let span = millis(wait)
                    .and_then(|ms| agentlemancer_core::ledger::Span::from_decimal(ms).ok());
                let at = millis(start);
                match span
                    .zip(at)
                    .and_then(|(span, at)| Interval::from_start(at, span).ok())
                {
                    Some(wall) => waiting.insert(Execution {
                        id: ExecutionId::new(format!("wait#{}#{}", t.start, t.first)),
                        wall,
                        wall_proof: Proof::Native,
                        busy: wall.length(),
                        busy_proof: Proof::Native,
                    }),
                    None => waiting.malformed(),
                }
            }
            None => waiting.lose(TimingReason::NativeIntervalIncomplete),
        }
    }
}

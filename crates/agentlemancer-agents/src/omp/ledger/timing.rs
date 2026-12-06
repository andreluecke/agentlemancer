//! omp's timing evidence (ADR-0049's slice-2 addendum): what each session file keeps
//! for the four stats — requests with their native `duration`, tool starts and results, background
//! jobs and their deliveries, the prompts, wakes and exits that bound a turn — and the pure
//! functions that turn it into [`ExecutionSet`]s: Rule Mm (model), Rule Mu (tool), Rule Mw
//! (waiting) and Rule Mt (turns). Every native number is an exact [`Decimal`] read from its token.

use std::collections::BTreeMap;

use agentlemancer_core::domain::Timestamp;
use agentlemancer_core::ledger::timing::{
    EvidenceSources, Execution, ExecutionId, ExecutionSet, Interval, Proof, TimingEvidence,
};
use agentlemancer_core::ledger::{Decimal, FactSource, Reason, Span, TimingReason};
use serde_json::Value;

use super::{Seg, raw_token};

/// A number or instant read from a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dec {
    Val(Decimal),
    Missing,
    Bad,
}

impl Dec {
    fn value(self) -> Option<Decimal> {
        match self {
            Self::Val(value) => Some(value),
            Self::Missing | Self::Bad => None,
        }
    }
}

/// A non-negative JSON number as an exact decimal, from its own token's digits at `path` in the
/// record's line: nothing passes through a binary float, and a token the exact decimal cannot hold
/// is [`Dec::Bad`], never rounded.
fn number(value: Option<&Value>, bytes: &[u8], path: &[Seg<'_>]) -> Dec {
    match value {
        None | Some(Value::Null) => Dec::Missing,
        Some(Value::Number(n)) => match raw_token(bytes, path) {
            Some(text) => Decimal::from_token(text).map_or(Dec::Bad, Dec::Val),
            // The line's own text is always there for a number serde_json read from it; a whole
            // number needs no text.
            None => n
                .as_u64()
                .map_or(Dec::Bad, |whole| Dec::Val(Decimal::from_u64(whole))),
        },
        Some(_) => Dec::Bad,
    }
}

/// An ISO instant (`startedAt`, `recordedAt`, a record's outer `timestamp`) as epoch milliseconds.
fn instant(value: Option<&Value>) -> Dec {
    match value {
        None | Some(Value::Null) => Dec::Missing,
        Some(Value::String(text)) => Timestamp::parse_utc(text)
            .and_then(|at| u64::try_from(at.as_millis()).ok())
            .map_or(Dec::Bad, |ms| Dec::Val(Decimal::from_u64(ms))),
        Some(_) => Dec::Bad,
    }
}

/// One job a delivery or a `wait` result names: its id and `durationMs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Delivery {
    id: String,
    duration: Dec,
    completed: bool,
}

/// One record a timing rule reads, in file order.
pub(super) enum Rec {
    /// An assistant message.
    Request {
        key: Option<String>,
        id: String,
        at: Dec,
        duration: Dec,
        completed_at: Dec,
        aborted: bool,
    },
    /// A `tool_execution_start` record.
    Start {
        key: Option<String>,
        call: String,
        name: String,
        at: Dec,
        /// A `write` to `agent://<id>`.
        target: Option<String>,
    },
    /// A `toolResult` message.
    Result {
        key: Option<String>,
        call: String,
        name: String,
        at: Dec,
        /// `details.async`: the job id and whether it is a task.
        job: Option<(String, bool)>,
        /// `details.jobs[]` of a `wait` result.
        jobs: Vec<Delivery>,
    },
    /// A user message.
    Prompt {
        key: Option<String>,
        at: Dec,
        human: bool,
    },
    /// An `async-result` or `irc:incoming` message: its outer stamp and the jobs it delivers.
    Wake {
        key: Option<String>,
        at: Dec,
        jobs: Vec<Delivery>,
    },
    /// A `session_exit` record: whether it carried `pendingToolCalls`, and its `recordedAt`.
    Exit {
        key: Option<String>,
        pending: bool,
        at: Dec,
    },
}

impl Rec {
    #[expect(
        clippy::ref_option,
        reason = "the key is lent as the ownership test takes it (`&Option<String>`)"
    )]
    fn key(&self) -> &Option<String> {
        match self {
            Self::Request { key, .. }
            | Self::Start { key, .. }
            | Self::Result { key, .. }
            | Self::Prompt { key, .. }
            | Self::Wake { key, .. }
            | Self::Exit { key, .. } => key,
        }
    }
}

fn deliveries(record: &Value, base: &[Seg<'_>], id_key: &str, bytes: &[u8]) -> Vec<Delivery> {
    record
        .get("details")
        .and_then(|d| d.get("jobs"))
        .and_then(Value::as_array)
        .map(|jobs| {
            jobs.iter()
                .enumerate()
                .filter_map(|(index, job)| {
                    Some(Delivery {
                        id: job.get(id_key)?.as_str()?.to_owned(),
                        duration: number(job.get("durationMs"), bytes, &{
                            let mut path = base.to_vec();
                            path.extend([
                                Seg::Key("details"),
                                Seg::Key("jobs"),
                                Seg::Index(index),
                                Seg::Key("durationMs"),
                            ]);
                            path
                        }),
                        completed: job
                            .get("status")
                            .and_then(Value::as_str)
                            .is_some_and(|status| !matches!(status, "running" | "pending")),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The timing records of one file.
#[derive(Default)]
pub(super) struct FileTiming {
    pub(super) recs: Vec<Rec>,
}

impl FileTiming {
    /// Folds one record of a main or subagent file.
    pub(super) fn record(&mut self, kind: &str, key: Option<String>, record: &Value, bytes: &[u8]) {
        match kind {
            "message" => self.message(key, record, bytes),
            "custom" => {
                let data = record.get("data");
                match record.get("customType").and_then(Value::as_str) {
                    Some("tool_execution_start") => {
                        let Some(data) = data else { return };
                        let (Some(call), Some(name)) = (
                            data.get("toolCallId").and_then(Value::as_str),
                            data.get("toolName").and_then(Value::as_str),
                        ) else {
                            return;
                        };
                        let target = data
                            .get("args")
                            .and_then(|args| args.get("path"))
                            .and_then(Value::as_str)
                            .and_then(|path| path.strip_prefix("agent://"))
                            .map(str::to_owned);
                        self.recs.push(Rec::Start {
                            key,
                            call: call.to_owned(),
                            name: name.to_owned(),
                            at: instant(data.get("startedAt")),
                            target,
                        });
                    }
                    Some("session_exit") => {
                        let pending = data.is_some_and(|d| {
                            !matches!(d.get("pendingToolCalls"), None | Some(Value::Null))
                        });
                        self.recs.push(Rec::Exit {
                            key,
                            pending,
                            at: instant(data.and_then(|d| d.get("recordedAt"))),
                        });
                    }
                    _ => {}
                }
            }
            "custom_message" => {
                let wake = record.get("customType").and_then(Value::as_str);
                if matches!(wake, Some("async-result" | "irc:incoming")) {
                    self.recs.push(Rec::Wake {
                        key,
                        at: instant(record.get("timestamp")),
                        jobs: deliveries(record, &[], "jobId", bytes),
                    });
                }
            }
            _ => {}
        }
    }

    fn message(&mut self, key: Option<String>, record: &Value, bytes: &[u8]) {
        let Some(message) = record.get("message") else {
            return;
        };
        match message.get("role").and_then(Value::as_str) {
            Some("assistant") => self.recs.push(Rec::Request {
                key,
                id: record
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                at: number(
                    message.get("timestamp"),
                    bytes,
                    &[Seg::Key("message"), Seg::Key("timestamp")],
                ),
                duration: number(
                    message.get("duration"),
                    bytes,
                    &[Seg::Key("message"), Seg::Key("duration")],
                ),
                completed_at: number(
                    message.get("completedAt"),
                    bytes,
                    &[Seg::Key("message"), Seg::Key("completedAt")],
                ),
                aborted: message.get("stopReason").and_then(Value::as_str) == Some("aborted"),
            }),
            Some("toolResult") => {
                let Some(call) = message.get("toolCallId").and_then(Value::as_str) else {
                    return;
                };
                let job = message
                    .get("details")
                    .and_then(|d| d.get("async"))
                    .and_then(|a| {
                        Some((
                            a.get("jobId")?.as_str()?.to_owned(),
                            a.get("type").and_then(Value::as_str) == Some("task"),
                        ))
                    });
                self.recs.push(Rec::Result {
                    key,
                    call: call.to_owned(),
                    name: message
                        .get("toolName")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    at: number(
                        message.get("timestamp"),
                        bytes,
                        &[Seg::Key("message"), Seg::Key("timestamp")],
                    ),
                    job,
                    jobs: deliveries(message, &[Seg::Key("message")], "id", bytes),
                });
            }
            Some("user") => {
                let flag = |name: &str| {
                    !matches!(
                        message.get(name),
                        None | Some(Value::Null | Value::Bool(false))
                    )
                };
                let human = message.get("attribution").and_then(Value::as_str) == Some("user")
                    && !flag("steering")
                    && !flag("synthetic");
                self.recs.push(Rec::Prompt {
                    key,
                    at: number(
                        message.get("timestamp"),
                        bytes,
                        &[Seg::Key("message"), Seg::Key("timestamp")],
                    ),
                    human,
                });
            }
            _ => {}
        }
    }
}

fn span(from: Decimal, to: Decimal) -> Option<Interval> {
    Interval::new(from, to).ok()
}

fn put(set: &mut ExecutionSet, id: String, wall: Option<Interval>, proof: Proof) {
    match wall {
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

/// The files of one Session: the main file and every other file, each with its label.
pub(super) struct Files<'a> {
    pub(super) main: (&'a str, &'a FileTiming),
    pub(super) others: Vec<(&'a str, &'a FileTiming)>,
}

/// Rule Mm, Mu, Mw and Mt over a Session's files; `own` is Rule Mo's test of a record's identity.
pub(super) fn evidence(
    files: &Files<'_>,
    own: &dyn Fn(&Option<String>) -> bool,
    standing: Option<Reason>,
) -> TimingEvidence {
    let sets = || standing.map_or_else(ExecutionSet::default, ExecutionSet::unowned);
    let mut evidence = TimingEvidence {
        turn: sets(),
        model_wall: sets(),
        tool: sets(),
        waiting: sets(),
        sources: EvidenceSources {
            turn: FactSource::Transcript,
            model: FactSource::TranscriptAndSubagents,
            tool: FactSource::TranscriptAndSubagents,
            waiting: FactSource::TranscriptAndSubagents,
        },
        ..TimingEvidence::default()
    };
    if standing.is_some() {
        return evidence;
    }
    evidence
        .waiting
        .bound(TimingReason::PermissionWaitsUnobserved);
    let all = std::iter::once(&files.main).chain(files.others.iter());
    for (label, file) in all {
        let advisor = label.ends_with("__advisor.jsonl");
        requests(label, file, own, &mut evidence.model_wall);
        tools(
            label,
            advisor,
            file,
            own,
            &mut evidence.tool,
            &mut evidence.waiting,
        );
    }
    turns(files.main.1, own, &mut evidence.turn);
    evidence
}

/// Rule Mm.
fn requests(
    label: &str,
    file: &FileTiming,
    own: &dyn Fn(&Option<String>) -> bool,
    set: &mut ExecutionSet,
) {
    for rec in &file.recs {
        let Rec::Request {
            key,
            id,
            at,
            duration,
            completed_at,
            aborted,
        } = rec
        else {
            continue;
        };
        if !own(key) {
            continue;
        }
        let name = format!("{label}#{id}");
        match (at, duration) {
            (Dec::Bad, _) | (_, Dec::Bad) => set.malformed(),
            (Dec::Val(start), Dec::Val(length)) => {
                let wall = Span::from_decimal(*length)
                    .ok()
                    .and_then(|length| Interval::from_start(*start, length).ok());
                put(set, name, wall, Proof::Native);
            }
            (Dec::Val(start), Dec::Missing) if *aborted => match completed_at {
                Dec::Val(end) if end > start => put(set, name, span(*start, *end), Proof::Stamps),
                _ => set.lose(TimingReason::NativeIntervalIncomplete),
            },
            _ => set.lose(TimingReason::NativeIntervalIncomplete),
        }
    }
}

/// Rule Mu (tools, jobs) and the `ask` half of Rule Mw (waiting): one pass over a file's records,
/// registrations and deliveries in file order, so the function is one long match by design.
#[expect(
    clippy::too_many_lines,
    reason = "one pass over a file's records in file order: one long match by design"
)]
fn tools(
    label: &str,
    advisor: bool,
    file: &FileTiming,
    own: &dyn Fn(&Option<String>) -> bool,
    tool: &mut ExecutionSet,
    waiting: &mut ExecutionSet,
) {
    struct Open {
        job: String,
        task: bool,
        at: Decimal,
        stub: String,
        delivered: bool,
    }
    let mut starts: BTreeMap<&str, (&str, Dec, Option<&str>)> = BTreeMap::new();
    let mut registrations: Vec<Open> = Vec::new();
    // The executions by identity: a delivered bash job replaces its stub.
    let mut executions: BTreeMap<String, Option<Interval>> = BTreeMap::new();
    let mut malformed = false;
    let deliver = |registrations: &mut Vec<Open>,
                   executions: &mut BTreeMap<String, Option<Interval>>,
                   delivery: &Delivery,
                   malformed: &mut bool| {
        if !delivery.completed {
            return;
        }
        let Some(open) = registrations
            .iter_mut()
            .find(|open| !open.delivered && open.job == delivery.id)
        else {
            return;
        };
        match delivery.duration {
            Dec::Bad => *malformed = true,
            Dec::Missing => {}
            Dec::Val(length) => {
                open.delivered = true;
                if !open.task {
                    let wall = Span::from_decimal(length)
                        .ok()
                        .and_then(|length| Interval::from_start(open.at, length).ok());
                    executions.insert(open.stub.clone(), wall);
                }
            }
        }
    };
    for rec in &file.recs {
        if !own(rec.key()) {
            continue;
        }
        match rec {
            Rec::Start {
                call,
                name,
                at,
                target,
                ..
            } => {
                starts.insert(call, (name, *at, target.as_deref()));
            }
            Rec::Result {
                call,
                name,
                at,
                job,
                jobs,
                ..
            } => {
                let started = starts.get(call.as_str()).copied();
                for delivery in jobs {
                    deliver(
                        &mut registrations,
                        &mut executions,
                        delivery,
                        &mut malformed,
                    );
                }
                match started {
                    None => {
                        // A result with no start: nothing to time. The advisor writes none.
                        if matches!(name.as_str(), "wait" | "task") {
                            continue;
                        }
                        if name == "ask" && !advisor {
                            waiting.lose(TimingReason::NativeIntervalIncomplete);
                            continue;
                        }
                        tool.lose(if advisor {
                            TimingReason::AdvisorIntervalUnavailable
                        } else {
                            TimingReason::NativeIntervalIncomplete
                        });
                    }
                    Some((_, start, target)) => {
                        let id = format!("{label}#{call}");
                        let wall = match (start, at) {
                            (Dec::Val(start), Dec::Val(end)) => Some(span(start, *end)),
                            (Dec::Bad, _) | (_, Dec::Bad) => Some(None),
                            _ => None,
                        };
                        if let (Some(job), Dec::Val(start)) = (job, start) {
                            registrations.push(Open {
                                job: job.0.clone(),
                                task: job.1,
                                at: start,
                                stub: id.clone(),
                                delivered: false,
                            });
                        }
                        if name == "write"
                            && let (Some(target), Dec::Val(start)) = (target, start)
                            && registrations
                                .iter()
                                .any(|open| open.task && open.job == target)
                        {
                            registrations.push(Open {
                                job: target.to_owned(),
                                task: true,
                                at: start,
                                stub: id.clone(),
                                delivered: false,
                            });
                        }
                        match name.as_str() {
                            "ask" => match wall {
                                Some(Some(wall)) => put(waiting, id, Some(wall), Proof::Native),
                                Some(None) => waiting.malformed(),
                                None => waiting.lose(TimingReason::NativeIntervalIncomplete),
                            },
                            "wait" | "task" => {}
                            _ => match wall {
                                Some(wall) => {
                                    executions.insert(id, wall);
                                }
                                None => tool.lose(TimingReason::NativeIntervalIncomplete),
                            },
                        }
                    }
                }
                starts.remove(call.as_str());
            }
            Rec::Wake { jobs, .. } => {
                for delivery in jobs {
                    deliver(
                        &mut registrations,
                        &mut executions,
                        delivery,
                        &mut malformed,
                    );
                }
            }
            _ => {}
        }
    }
    // A start with no result: the execution may still be running.
    for (name, _, _) in starts.values() {
        if *name == "ask" {
            waiting.lose(TimingReason::NativeIntervalIncomplete);
        } else if !matches!(*name, "wait" | "task") {
            tool.lose(TimingReason::NativeIntervalIncomplete);
        }
    }
    // A bash job registered and never delivered keeps its stub and makes the total partial.
    if registrations
        .iter()
        .any(|open| !open.task && !open.delivered)
    {
        tool.lose(TimingReason::NativeIntervalIncomplete);
    }
    if malformed {
        tool.malformed();
    }
    for (id, wall) in executions {
        put(tool, id, wall, Proof::Native);
    }
}

/// Rule Mt: a turn's segments in the main file.
fn turns(file: &FileTiming, own: &dyn Fn(&Option<String>) -> bool, set: &mut ExecutionSet) {
    let mut current: Option<(Decimal, Decimal)> = None;
    let mut count = 0_usize;
    let mut close = |current: &mut Option<(Decimal, Decimal)>, set: &mut ExecutionSet| {
        if let Some((start, end)) = current.take() {
            count += 1;
            put(
                set,
                format!("turn#{count}"),
                span(start, end),
                Proof::Stamps,
            );
        }
    };
    let extend = |current: &mut Option<(Decimal, Decimal)>, at: Decimal| {
        if let Some((_, end)) = current
            && at > *end
        {
            *end = at;
        }
    };
    for rec in &file.recs {
        if !own(rec.key()) {
            continue;
        }
        match rec {
            Rec::Prompt {
                at, human: true, ..
            } => {
                close(&mut current, set);
                match at {
                    Dec::Val(at) => current = Some((*at, *at)),
                    Dec::Bad => set.malformed(),
                    Dec::Missing => set.lose(TimingReason::NativeIntervalIncomplete),
                }
            }
            Rec::Request {
                at,
                duration,
                completed_at,
                ..
            } => {
                let end = match (completed_at, at, duration) {
                    (Dec::Val(done), _, _) => Some(*done),
                    (_, Dec::Val(at), Dec::Val(length)) => Span::from_decimal(*length)
                        .ok()
                        .and_then(|length| at.checked_add(length.decimal())),
                    _ => None,
                };
                if let Some(end) = end {
                    extend(&mut current, end);
                }
            }
            Rec::Result { at, .. }
            | Rec::Exit {
                pending: true, at, ..
            } => {
                if let Some(at) = at.value() {
                    extend(&mut current, at);
                }
            }
            Rec::Wake { at, .. } => {
                if let Some(at) = at.value() {
                    match current {
                        Some((_, end)) if at < end => {}
                        _ => {
                            close(&mut current, set);
                            current = Some((at, at));
                        }
                    }
                }
            }
            Rec::Prompt { .. } | Rec::Start { .. } | Rec::Exit { .. } => {}
        }
    }
    close(&mut current, set);
}

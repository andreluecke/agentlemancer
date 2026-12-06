//! The opencode ledger's fold: Rules Oo, Ov, Ot, Oc, Oa, Ou and Oi (ADR-0049) over one
//! Session's rows. Every row is parsed when it is handed over and its text dropped; what is kept
//! is O(messages) small structs and a few accumulators.

use std::collections::HashMap;

use agentlemancer_core::ledger::{
    BusyTime, Fact, FactSource, LedgerFacts, ModelName, OwnershipMiss, Reason, Sourced, Tokens,
    Usd, WallTime, WindowMiss,
};
use rusqlite::types::ValueRef;
use serde_json::Value;

use super::window::WindowOutcome;

/// The longest `data` of one message, event or part row the reader will parse; a longer one is a
/// malformed row (the same bound as slice 1's one JSONL line).
pub const MAX_ROW_BYTES: u64 = crate::ledger_jsonl::MAX_LINE_BYTES as u64;

// ---- Rule Oo: operands -----------------------------------------------------------------------

/// One integer operand as Rule Oo reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Num {
    /// Missing or `null`: not recorded.
    Missing,
    /// Any other type, a fraction or a negative number: malformed.
    Bad,
    /// An integer `>= 0` fitting `u64`.
    Val(u64),
}

/// One string operand as Rule Oo reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Text {
    Missing,
    Bad,
    Val(String),
}

/// A value found at a path: missing (an absent key or `null`), a path through a non-object, or a
/// value.
#[derive(Clone, Copy)]
enum Found<'a> {
    Missing,
    Bad,
    Val(&'a Value),
}

fn at<'a>(root: &'a Value, keys: &[&str]) -> Found<'a> {
    let mut current = root;
    for key in keys {
        let Some(object) = current.as_object() else {
            return Found::Bad;
        };
        match object.get(*key) {
            None | Some(Value::Null) => return Found::Missing,
            Some(next) => current = next,
        }
    }
    Found::Val(current)
}

fn num(found: Found<'_>) -> Num {
    match found {
        Found::Missing => Num::Missing,
        Found::Val(Value::Number(n)) => n.as_u64().map_or(Num::Bad, Num::Val),
        Found::Bad | Found::Val(_) => Num::Bad,
    }
}

fn text(found: Found<'_>) -> Text {
    match found {
        Found::Missing => Text::Missing,
        Found::Val(Value::String(s)) => Text::Val(s.clone()),
        Found::Bad | Found::Val(_) => Text::Bad,
    }
}

/// The more telling of two absences: malformed beats unsupported beats not recorded.
fn worse(a: Option<Reason>, b: Option<Reason>) -> Option<Reason> {
    fn rank(r: Reason) -> u8 {
        match r {
            Reason::MalformedRecord => 3,
            Reason::UnsupportedFormat => 2,
            Reason::NotRecorded => 1,
            Reason::UnreadableSource | Reason::PriceUnavailable | Reason::WindowUnavailable => 0,
        }
    }
    match (a, b) {
        (Some(x), Some(y)) => Some(if rank(y) > rank(x) { y } else { x }),
        (x, None) => x,
        (None, y) => y,
    }
}

fn parse_object(bytes: &[u8]) -> Option<Value> {
    if bytes.len() as u64 > MAX_ROW_BYTES {
        return None;
    }
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .filter(Value::is_object)
}

/// The bytes of a row's `data` column: text, or a blob read as text. Any other storage class is
/// not a record.
pub fn data_bytes(value: ValueRef<'_>) -> Option<&[u8]> {
    match value {
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => Some(bytes),
        ValueRef::Null | ValueRef::Integer(_) | ValueRef::Real(_) => None,
    }
}

// ---- the session row ---------------------------------------------------------------------------

/// How `session.revert` reads (Rule Ov).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Revert {
    /// `NULL`: every message is active.
    None,
    /// Active messages are those with `id < message`; `partial` when a `partID` is named.
    Message { message: String, partial: bool },
    /// Not JSON.
    Malformed,
    /// JSON of another shape.
    Unsupported,
}

fn parse_revert(value: ValueRef<'_>) -> Revert {
    let bytes = match value {
        ValueRef::Null => return Revert::None,
        ValueRef::Text(b) | ValueRef::Blob(b) => b,
        ValueRef::Integer(_) | ValueRef::Real(_) => return Revert::Malformed,
    };
    let Ok(json) = serde_json::from_slice::<Value>(bytes) else {
        return Revert::Malformed;
    };
    let Some(object) = json.as_object() else {
        return Revert::Unsupported;
    };
    let Some(Value::String(message)) = object.get("messageID") else {
        return Revert::Unsupported;
    };
    let partial = object.get("partID").is_some_and(|v| !v.is_null());
    Revert::Message {
        message: message.clone(),
        partial,
    }
}

fn token_fact(value: ValueRef<'_>) -> Fact<Tokens> {
    match value {
        ValueRef::Integer(n) => u64::try_from(n)
            .map_or(Fact::Unknown(Reason::MalformedRecord), |n| {
                Fact::Exact(Tokens::new(n))
            }),
        ValueRef::Null => Fact::Unknown(Reason::NotRecorded),
        ValueRef::Real(_) | ValueRef::Text(_) | ValueRef::Blob(_) => {
            Fact::Unknown(Reason::MalformedRecord)
        }
    }
}

fn cost_fact(value: ValueRef<'_>) -> Fact<Usd> {
    match value {
        #[expect(
            clippy::cast_precision_loss,
            reason = "A recorded integer cost is a small whole number."
        )]
        ValueRef::Integer(n) => Fact::exact_from(Usd::from_native(n as f64)),
        ValueRef::Real(x) => Fact::exact_from(Usd::from_native(x)),
        ValueRef::Null => Fact::Unknown(Reason::NotRecorded),
        ValueRef::Text(_) | ValueRef::Blob(_) => Fact::Unknown(Reason::MalformedRecord),
    }
}

/// The Session row's columns, read per storage class (Rule Os).
#[derive(Debug, Clone)]
struct SessionRow {
    cost: Fact<Usd>,
    /// input, output, reasoning, cache read, cache write.
    tokens: [Fact<Tokens>; 5],
    revert: Revert,
    compacting: bool,
    children: u64,
}

// ---- messages ----------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Summary {
    Absent,
    Yes,
    No,
}

/// What a user message's parts add up to (Rule Ot).
#[derive(Debug, Clone, Copy, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Four independent observations of one message's parts."
)]
struct PromptParts {
    /// A part whose `synthetic` is present and not a boolean.
    bad_synthetic: bool,
    /// A part whose type is none of `text`, `file`, `agent`, `compaction`.
    other_type: bool,
    compaction: bool,
    /// A `text`, `file` or `agent` part with `synthetic` absent or `false`.
    prompt: bool,
}

#[derive(Debug, Clone)]
struct Message {
    role: Role,
    active: bool,
    provider: Text,
    model: Text,
    summary: Summary,
    /// A user message's selected model, when both halves are strings.
    selected: Option<(String, String)>,
    parts: PromptParts,
    /// `message.updated.1` events seen, capped at 2.
    events: u8,
    /// The first event's `time.completed` is present.
    first_event_complete: bool,
}

/// The latest `step-finish` among active non-summary assistant messages.
#[derive(Debug, Clone)]
struct StepBest {
    part_id: String,
    message: usize,
    /// `tokens.input + cache.read + cache.write`, or why not.
    context: Result<Tokens, Reason>,
}

/// The Session's fold: every accumulator of one build.
#[derive(Debug, Clone, Default)]
pub struct Fold {
    session: Option<SessionRow>,
    messages: Vec<Message>,
    index: HashMap<String, usize>,
    /// A message, event or part row that is not a JSON object, over the bound, or lacks its
    /// role or type: every turn, tool-call, model and context fact is malformed.
    malformed: bool,
    /// A message with a role other than `user` and `assistant`.
    unsupported: bool,
    events_malformed: bool,
    last_request: Option<usize>,
    last_user: Option<usize>,
    step: Option<StepBest>,
    tool_calls: u64,
    /// Σ `data` bytes of the rows read.
    pub bytes: u64,
    /// Rows read, the session row included.
    pub lines: u64,
}

impl Fold {
    /// Folds the session row.
    pub fn session_row(
        &mut self,
        cost: ValueRef<'_>,
        tokens: [ValueRef<'_>; 5],
        revert: ValueRef<'_>,
        compacting: ValueRef<'_>,
    ) {
        self.lines += 1;
        self.session = Some(SessionRow {
            cost: cost_fact(cost),
            tokens: tokens.map(token_fact),
            revert: parse_revert(revert),
            compacting: !matches!(compacting, ValueRef::Null),
            children: 0,
        });
    }

    /// Folds the count of child sessions (`parent_id` = this Session).
    pub fn children(&mut self, count: u64) {
        if let Some(row) = &mut self.session {
            row.children = count;
        }
    }

    fn revert(&self) -> &Revert {
        self.session.as_ref().map_or(&Revert::None, |s| &s.revert)
    }

    /// Folds one message row (Rule Oo, Ov, Oc, Oi).
    pub fn message(&mut self, id: &str, data: Option<&[u8]>) {
        self.lines += 1;
        let Some(bytes) = data else {
            self.malformed = true;
            return;
        };
        self.bytes += bytes.len() as u64;
        let Some(info) = parse_object(bytes) else {
            self.malformed = true;
            return;
        };
        let role = match info.get("role") {
            Some(Value::String(r)) if r == "user" => Role::User,
            Some(Value::String(r)) if r == "assistant" => Role::Assistant,
            Some(Value::String(_)) => {
                self.unsupported = true;
                return;
            }
            _ => {
                self.malformed = true;
                return;
            }
        };
        let active = match self.revert() {
            Revert::Message { message, .. } => id < message.as_str(),
            Revert::None | Revert::Malformed | Revert::Unsupported => true,
        };
        // A user message's `summary` is an object (its diffs); only an assistant's is a flag.
        let summary = match info.get("summary") {
            _ if role == Role::User => Summary::Absent,
            None | Some(Value::Null) => Summary::Absent,
            Some(Value::Bool(true)) => Summary::Yes,
            Some(Value::Bool(false)) => Summary::No,
            Some(_) => {
                self.malformed = true;
                Summary::Absent
            }
        };
        let selected = match (
            text(at(&info, &["model", "providerID"])),
            text(at(&info, &["model", "modelID"])),
        ) {
            (Text::Val(p), Text::Val(m)) if role == Role::User => Some((p, m)),
            _ => None,
        };
        let position = self.messages.len();
        if role == Role::Assistant {
            if active && summary != Summary::Yes {
                self.last_request = Some(position);
            }
        } else if active {
            self.last_user = Some(position);
        }
        self.index.insert(id.to_owned(), position);
        self.messages.push(Message {
            role,
            active,
            provider: text(at(&info, &["providerID"])),
            model: text(at(&info, &["modelID"])),
            summary,
            selected,
            parts: PromptParts::default(),
            events: 0,
            first_event_complete: false,
        });
    }

    /// How many assistant messages the Session has.
    pub fn assistants(&self) -> u64 {
        self.messages
            .iter()
            .filter(|m| m.role == Role::Assistant)
            .count() as u64
    }

    /// Folds one `message.updated.1` event (Rule Oa).
    pub fn event(&mut self, data: Option<&[u8]>) {
        self.lines += 1;
        let Some(bytes) = data else {
            self.events_malformed = true;
            return;
        };
        self.bytes += bytes.len() as u64;
        let Some(event) = parse_object(bytes) else {
            self.events_malformed = true;
            return;
        };
        let id = text(at(&event, &["info", "id"]));
        let role = text(at(&event, &["info", "role"]));
        let completed = num(at(&event, &["info", "time", "completed"]));
        let (Text::Val(id), Text::Val(_), true) = (id, role, !matches!(completed, Num::Bad)) else {
            self.events_malformed = true;
            return;
        };
        let Some(&position) = self.index.get(&id) else {
            return;
        };
        let message = &mut self.messages[position];
        if message.role != Role::Assistant {
            return;
        }
        if message.events == 0 {
            message.first_event_complete = matches!(completed, Num::Val(_));
        }
        message.events = (message.events + 1).min(2);
    }

    /// Folds one part row (Rule Oo, Ot, Oc, Oi).
    pub fn part(&mut self, part_id: &str, message_id: &str, data: Option<&[u8]>) {
        self.lines += 1;
        let Some(bytes) = data else {
            self.malformed = true;
            return;
        };
        self.bytes += bytes.len() as u64;
        let Some(part) = parse_object(bytes) else {
            self.malformed = true;
            return;
        };
        let Some(Value::String(kind)) = part.get("type") else {
            self.malformed = true;
            return;
        };
        let Some(&position) = self.index.get(message_id) else {
            return;
        };
        match self.messages[position].role {
            Role::User => {
                let synthetic = match part.get("synthetic") {
                    None => Some(false),
                    Some(Value::Bool(b)) => Some(*b),
                    Some(_) => None,
                };
                let parts = &mut self.messages[position].parts;
                if synthetic.is_none() {
                    parts.bad_synthetic = true;
                }
                match kind.as_str() {
                    "compaction" => parts.compaction = true,
                    "text" | "file" | "agent" => parts.prompt |= synthetic == Some(false),
                    _ => parts.other_type = true,
                }
            }
            Role::Assistant => match kind.as_str() {
                "tool" => self.tool(),
                "step-finish" => self.step_finish(part_id, position, &part),
                _ => {}
            },
        }
    }

    fn tool(&mut self) {
        self.tool_calls += 1;
    }

    fn step_finish(&mut self, part_id: &str, position: usize, part: &Value) {
        let message = &self.messages[position];
        if !message.active || message.summary == Summary::Yes {
            return;
        }
        if self
            .step
            .as_ref()
            .is_some_and(|best| best.part_id.as_str() >= part_id)
        {
            return;
        }
        let operand = |keys: &[&str]| num(at(part, keys));
        let operands = [
            operand(&["tokens", "input"]),
            operand(&["tokens", "cache", "read"]),
            operand(&["tokens", "cache", "write"]),
        ];
        let context = if operands.contains(&Num::Bad) {
            Err(Reason::MalformedRecord)
        } else if operands.contains(&Num::Missing) {
            Err(Reason::NotRecorded)
        } else {
            operands
                .iter()
                .try_fold(0_u64, |sum, n| match n {
                    Num::Val(v) => sum.checked_add(*v),
                    Num::Missing | Num::Bad => None,
                })
                .map(Tokens::new)
                .ok_or(Reason::MalformedRecord)
        };
        self.step = Some(StepBest {
            part_id: part_id.to_owned(),
            message: position,
            context,
        });
    }

    // ---- verdicts -------------------------------------------------------------------------------

    /// Rule Ou: `None` when every assistant message is proved own (or there is none).
    pub fn ownership_miss(&self) -> Option<OwnershipMiss> {
        if self.events_malformed {
            return Some(OwnershipMiss::EventsMalformed);
        }
        let assistants = self.assistants();
        let unproved = self
            .messages
            .iter()
            .filter(|m| m.role == Role::Assistant && (m.events < 2 || m.first_event_complete))
            .count() as u64;
        (unproved > 0).then_some(OwnershipMiss::NotProved {
            unproved,
            assistants,
        })
    }

    pub fn row_reason(&self) -> Option<Reason> {
        if self.malformed {
            Some(Reason::MalformedRecord)
        } else if self.unsupported {
            Some(Reason::UnsupportedFormat)
        } else {
            None
        }
    }

    fn revert_reason(&self) -> Option<Reason> {
        match self.revert() {
            Revert::Malformed => Some(Reason::MalformedRecord),
            Revert::Unsupported => Some(Reason::UnsupportedFormat),
            Revert::None | Revert::Message { .. } => None,
        }
    }

    /// The latest request's model (Rule Oc): `(provider, model)` when `Exact`.
    pub fn model_pair(&self) -> Option<(String, String)> {
        match self.model().fact {
            Fact::Exact(ModelName {
                provider: Some(provider),
                model,
            }) => Some((provider, model)),
            _ => None,
        }
    }

    fn model(&self) -> Sourced<ModelName> {
        let fact = if let Some(reason) = worse(self.row_reason(), self.revert_reason()) {
            Fact::Unknown(reason)
        } else if matches!(self.revert(), Revert::Message { partial: true, .. }) {
            Fact::Unknown(Reason::UnsupportedFormat)
        } else {
            match self.last_request.map(|i| &self.messages[i]) {
                Some(Message {
                    provider: Text::Val(provider),
                    model: Text::Val(model),
                    ..
                }) => Fact::Exact(ModelName {
                    provider: Some(provider.clone()),
                    model: model.clone(),
                }),
                Some(
                    Message {
                        provider: Text::Bad,
                        ..
                    }
                    | Message {
                        model: Text::Bad, ..
                    },
                ) => Fact::Unknown(Reason::MalformedRecord),
                _ => Fact::Unknown(Reason::NotRecorded),
            }
        };
        Sourced::new(fact, FactSource::LatestRequest)
    }

    fn context_used(&self, model: &Fact<ModelName>) -> Sourced<Tokens> {
        let fact = self.context_fact(model);
        Sourced::new(fact, FactSource::LatestRequest)
    }

    fn context_fact(&self, model: &Fact<ModelName>) -> Fact<Tokens> {
        if let Some(reason) = worse(self.row_reason(), self.revert_reason()) {
            return Fact::Unknown(reason);
        }
        if matches!(self.revert(), Revert::Message { partial: true, .. }) {
            return Fact::Unknown(Reason::UnsupportedFormat);
        }
        let Fact::Exact(model) = model else {
            return Fact::Unknown(Reason::NotRecorded);
        };
        let Some(step) = &self.step else {
            return Fact::Unknown(Reason::NotRecorded);
        };
        let owner = &self.messages[step.message];
        let same_model = matches!(
            (&owner.provider, &owner.model),
            (Text::Val(p), Text::Val(m)) if Some(p) == model.provider.as_ref() && *m == model.model
        );
        if !same_model {
            return Fact::Unknown(Reason::NotRecorded);
        }
        if let Some(user) = self.last_user.map(|i| &self.messages[i])
            && let Some((p, m)) = &user.selected
            && (Some(p) != model.provider.as_ref() || *m != model.model)
        {
            return Fact::Unknown(Reason::NotRecorded);
        }
        if self.session.as_ref().is_some_and(|s| s.compacting) {
            return Fact::Unknown(Reason::NotRecorded);
        }
        let later = self.messages[step.message + 1..].iter().any(|m| {
            m.active
                && match m.role {
                    Role::User => m.parts.compaction,
                    Role::Assistant => m.summary == Summary::Yes,
                }
        });
        if later {
            return Fact::Unknown(Reason::NotRecorded);
        }
        match step.context {
            Ok(tokens) => Fact::Exact(tokens),
            Err(reason) => Fact::Unknown(reason),
        }
    }

    /// Rule Ot.
    fn turns(&self) -> Sourced<u64> {
        let fact = if let Some(reason) = worse(self.row_reason(), self.revert_reason()) {
            Fact::Unknown(reason)
        } else {
            let mut reason = None;
            let mut count = 0_u64;
            for m in self
                .messages
                .iter()
                .filter(|m| m.role == Role::User && m.active)
            {
                if m.parts.bad_synthetic {
                    reason = worse(reason, Some(Reason::MalformedRecord));
                } else if m.parts.other_type {
                    reason = worse(reason, Some(Reason::UnsupportedFormat));
                } else if !m.parts.compaction && m.parts.prompt {
                    count += 1;
                }
            }
            reason.map_or(Fact::Exact(count), Fact::Unknown)
        };
        Sourced::new(fact, FactSource::MessageRows)
    }

    /// The facts of the reading (ADR-0049). `window` is Rule Ow's outcome.
    pub fn facts(&self, window: WindowOutcome) -> LedgerFacts {
        let row = self.session.as_ref();
        let miss = self.ownership_miss();
        let children = row.is_some_and(|s| s.children > 0);
        let owned_reason = miss.as_ref().map(|m| match m {
            OwnershipMiss::NotProved { .. } => Reason::UnsupportedFormat,
            OwnershipMiss::EventsMalformed => Reason::MalformedRecord,
            // opencode names no ancestor file: Rule Fk and Rule Mo are Claude Code's and omp's.
            OwnershipMiss::Ancestor(_) => Reason::NotRecorded,
        });
        let tokens = |index: usize| {
            let fact = row.map_or(Fact::Unknown(Reason::NotRecorded), |s| {
                s.tokens[index].clone()
            });
            Sourced::new(
                owned_or(owned_reason, partial_if(children, fact)),
                FactSource::SessionRow,
            )
        };
        let cost = Sourced::new(
            owned_or(
                owned_reason,
                partial_if(
                    children,
                    row.map_or(Fact::Unknown(Reason::NotRecorded), |s| s.cost.clone()),
                ),
            ),
            FactSource::SessionRow,
        );
        let rows = self.row_reason();
        let tool_calls = Sourced::new(
            owned_or(
                owned_reason,
                rows.map_or_else(
                    || partial_if(children, Fact::Exact(self.tool_calls)),
                    Fact::Unknown,
                ),
            ),
            FactSource::ToolParts,
        );
        let model = self.model();
        let context_used = self.context_used(&model.fact);
        let WindowOutcome {
            window,
            miss: window_miss,
            ..
        } = window;
        LedgerFacts {
            turns: self.turns(),
            tool_calls,
            input: tokens(0),
            output: tokens(1),
            cache_read: tokens(3),
            cache_write: tokens(4),
            reasoning: tokens(2),
            context_used,
            window,
            cost,
            checkpoint: None,
            model,
            model_time: BusyTime::pending(),
            tool_time: BusyTime::pending(),
            turn_time: WallTime::pending(),
            waiting_time: WallTime::pending(),
            window_miss: window_miss.map(|m: WindowMiss| m),
            window_note: None,
            ownership_miss: miss,
        }
    }
}

/// An exact value over only part of the work done under it, when `children` ran.
fn partial_if<T>(children: bool, fact: Fact<T>) -> Fact<T> {
    match fact {
        Fact::Exact(v) if children => Fact::Partial(v),
        other => other,
    }
}

/// Rule Ou: a Session-owned fact is unknown when ownership is not proved.
fn owned_or<T>(reason: Option<Reason>, fact: Fact<T>) -> Fact<T> {
    reason.map_or(fact, Fact::Unknown)
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test's failed `unwrap` is its failure"
    )]

    use serde_json::json;

    use super::*;

    fn folded(revert: ValueRef<'_>, compacting: ValueRef<'_>) -> Fold {
        let mut fold = Fold::default();
        fold.session_row(
            ValueRef::Real(0.5),
            [ValueRef::Integer(10); 5],
            revert,
            compacting,
        );
        fold
    }

    fn fresh() -> Fold {
        folded(ValueRef::Null, ValueRef::Null)
    }

    fn message(fold: &mut Fold, id: &str, info: &Value) {
        fold.message(id, Some(info.to_string().as_bytes()));
    }

    fn part(fold: &mut Fold, id: &str, message_id: &str, data: &Value) {
        fold.part(id, message_id, Some(data.to_string().as_bytes()));
    }

    fn event(fold: &mut Fold, id: &str, completed: Option<Value>) {
        let mut info = json!({"id": id, "role": "assistant", "time": {"created": 1}});
        if let Some(completed) = completed {
            info["time"]["completed"] = completed;
        }
        fold.event(Some(
            json!({"sessionID": "s", "info": info})
                .to_string()
                .as_bytes(),
        ));
    }

    fn assistant(created: u64, completed: Option<u64>) -> Value {
        let mut info = json!({"role": "assistant", "providerID": "p", "modelID": "m",
                              "time": {"created": created}});
        if let Some(completed) = completed {
            info["time"]["completed"] = json!(completed);
        }
        info
    }

    fn facts(fold: &Fold) -> LedgerFacts {
        fold.facts(WindowOutcome::no_model())
    }

    /// The history a message created by a process in the Session leaves.
    fn own(fold: &mut Fold, id: &str) {
        event(fold, id, None);
        event(fold, id, Some(json!(2)));
    }

    #[test]
    fn operands_follow_their_storage_class_never_a_guess() {
        let mut fold = Fold::default();
        fold.session_row(
            ValueRef::Integer(0),
            [
                ValueRef::Integer(-1),
                ValueRef::Real(1.0),
                ValueRef::Text(b"3"),
                ValueRef::Null,
                ValueRef::Integer(7),
            ],
            ValueRef::Null,
            ValueRef::Null,
        );
        let f = facts(&fold);
        assert_eq!(f.cost.fact, Fact::Exact(Usd::from_native(0.0).unwrap()));
        assert_eq!(f.input.fact, Fact::Unknown(Reason::MalformedRecord));
        assert_eq!(f.output.fact, Fact::Unknown(Reason::MalformedRecord));
        assert_eq!(f.reasoning.fact, Fact::Unknown(Reason::MalformedRecord));
        assert_eq!(f.cache_read.fact, Fact::Unknown(Reason::NotRecorded));
        assert_eq!(f.cache_write.fact, Fact::Exact(Tokens::new(7)));
        let mut text_cost = Fold::default();
        text_cost.session_row(
            ValueRef::Text(b"0.5"),
            [ValueRef::Integer(0); 5],
            ValueRef::Null,
            ValueRef::Null,
        );
        assert_eq!(
            facts(&text_cost).cost.fact,
            Fact::Unknown(Reason::MalformedRecord)
        );
    }

    #[test]
    fn rows_that_are_not_records_make_the_conversation_facts_unknown_but_not_the_totals() {
        let mut fold = fresh();
        fold.message("m1", Some(b"not json"));
        let f = facts(&fold);
        assert_eq!(f.turns.fact, Fact::Unknown(Reason::MalformedRecord));
        assert_eq!(f.model.fact, Fact::Unknown(Reason::MalformedRecord));
        assert_eq!(f.tool_calls.fact, Fact::Unknown(Reason::MalformedRecord));
        assert_eq!(
            f.input.fact,
            Fact::Exact(Tokens::new(10)),
            "the totals are the row's"
        );

        let mut role = fresh();
        message(&mut role, "m1", &json!({"role": "system"}));
        assert_eq!(
            facts(&role).turns.fact,
            Fact::Unknown(Reason::UnsupportedFormat)
        );
        let mut missing = fresh();
        message(&mut missing, "m1", &json!({"time": {}}));
        assert_eq!(
            facts(&missing).turns.fact,
            Fact::Unknown(Reason::MalformedRecord)
        );
        let mut overlong = fresh();
        let big = vec![b' '; usize::try_from(MAX_ROW_BYTES).unwrap() + 1];
        overlong.message("m1", Some(&big));
        assert_eq!(
            facts(&overlong).turns.fact,
            Fact::Unknown(Reason::MalformedRecord)
        );
    }

    #[test]
    fn rule_oa_proves_a_message_by_two_events_the_first_in_progress() {
        let verdict = |events: &[Option<Value>]| {
            let mut fold = fresh();
            message(&mut fold, "m1", &assistant(1, Some(2)));
            for completed in events {
                event(&mut fold, "m1", completed.clone());
            }
            fold.ownership_miss()
        };
        let not_proved = Some(OwnershipMiss::NotProved {
            unproved: 1,
            assistants: 1,
        });
        assert_eq!(verdict(&[]), not_proved, "no history");
        assert_eq!(verdict(&[None]), not_proved, "one in-progress event");
        assert_eq!(
            verdict(&[Some(json!(2))]),
            not_proved,
            "a copy: one complete event"
        );
        assert_eq!(
            verdict(&[Some(json!(2)), Some(json!(2))]),
            not_proved,
            "a first event that is already complete"
        );
        assert_eq!(verdict(&[None, Some(json!(2))]), None);
        assert_eq!(
            verdict(&[Some(json!(null)), Some(json!(2))]),
            None,
            "null is absent"
        );
        assert_eq!(
            verdict(&[None, None, None]),
            None,
            "a message that repeats itself"
        );
    }

    #[test]
    fn rule_oa_malformed_events_and_events_that_are_not_the_messages() {
        let mut fold = fresh();
        message(&mut fold, "m1", &assistant(1, Some(2)));
        event(&mut fold, "m1", None);
        event(&mut fold, "m1", Some(json!(2)));
        // Events of another message, of a user message and of an id with no row prove nothing and
        // break nothing.
        message(&mut fold, "u1", &json!({"role": "user"}));
        event(&mut fold, "u1", None);
        event(&mut fold, "ghost", None);
        assert_eq!(fold.ownership_miss(), None);
        for bad in [
            json!("x").to_string(),
            json!({"info": {"id": 4, "role": "assistant"}}).to_string(),
            json!({"info": {"id": "m1", "role": "assistant", "time": {"completed": "2"}}})
                .to_string(),
            json!({"info": {"id": "m1", "role": "assistant", "time": {"completed": -2}}})
                .to_string(),
        ] {
            let mut broken = fold.clone();
            broken.event(Some(bad.as_bytes()));
            assert_eq!(
                broken.ownership_miss(),
                Some(OwnershipMiss::EventsMalformed),
                "{bad}"
            );
            let f = facts(&broken);
            assert_eq!(f.cost.fact, Fact::Unknown(Reason::MalformedRecord));
        }
    }

    #[test]
    fn rule_ou_counts_and_a_session_without_assistants_is_proved() {
        let mut fold = fresh();
        message(&mut fold, "u1", &json!({"role": "user"}));
        assert_eq!(fold.ownership_miss(), None);
        for id in ["a1", "a2", "a3"] {
            message(&mut fold, id, &assistant(1, Some(2)));
        }
        event(&mut fold, "a1", None);
        event(&mut fold, "a1", Some(json!(2)));
        assert_eq!(
            fold.ownership_miss(),
            Some(OwnershipMiss::NotProved {
                unproved: 2,
                assistants: 3
            })
        );
        let f = facts(&fold);
        for unknown in [f.input.fact.clone(), f.cache_write.fact.clone()] {
            assert_eq!(unknown, Fact::Unknown(Reason::UnsupportedFormat));
        }
        assert_eq!(f.turns.fact, Fact::Exact(0), "the conversation reads");
    }

    #[test]
    fn rule_ot_one_accepted_prompt_is_one_turn_whatever_its_parts() {
        let turns = |parts: &[Value]| {
            let mut fold = fresh();
            message(&mut fold, "u1", &json!({"role": "user"}));
            for (i, data) in parts.iter().enumerate() {
                part(&mut fold, &format!("p{i}"), "u1", data);
            }
            facts(&fold).turns.fact
        };
        let text = json!({"type": "text", "text": "x"});
        let file = json!({"type": "file"});
        let agent = json!({"type": "agent"});
        let generated = json!({"type": "text", "synthetic": true});
        assert_eq!(turns(std::slice::from_ref(&text)), Fact::Exact(1));
        assert_eq!(turns(std::slice::from_ref(&file)), Fact::Exact(1));
        assert_eq!(turns(std::slice::from_ref(&agent)), Fact::Exact(1));
        assert_eq!(turns(&[text.clone(), file.clone(), agent]), Fact::Exact(1));
        assert_eq!(turns(&[file, generated.clone()]), Fact::Exact(1));
        assert_eq!(turns(std::slice::from_ref(&generated)), Fact::Exact(0));
        assert_eq!(turns(&[]), Fact::Exact(0), "no part yet");
        assert_eq!(
            turns(&[json!({"type": "compaction"}), text.clone()]),
            Fact::Exact(0)
        );
        assert_eq!(
            turns(&[json!({"type": "subtask"})]),
            Fact::Unknown(Reason::UnsupportedFormat)
        );
        assert_eq!(
            turns(&[json!({"type": "tool"}), text.clone()]),
            Fact::Unknown(Reason::UnsupportedFormat)
        );
        assert_eq!(
            turns(&[json!({"type": "text", "synthetic": "yes"})]),
            Fact::Unknown(Reason::MalformedRecord)
        );
        for bad in [
            json!(null),
            json!(0),
            json!(1),
            json!("true"),
            json!([]),
            json!({}),
        ] {
            for kind in ["text", "file", "agent", "compaction", "novel"] {
                assert_eq!(
                    turns(&[json!({"type": kind, "synthetic": bad})]),
                    Fact::Unknown(Reason::MalformedRecord),
                    "{kind} with synthetic {bad}"
                );
            }
            assert_eq!(
                turns(&[json!({"type": "subtask", "synthetic": bad})]),
                Fact::Unknown(Reason::MalformedRecord),
                "malformed provenance outranks an unsupported type"
            );
        }
        assert_eq!(
            turns(&[json!({"type": "text", "synthetic": false})]),
            Fact::Exact(1)
        );
    }

    #[test]
    fn rule_ov_a_revert_moves_turns_by_id_and_a_partial_one_hides_context() {
        let build = |revert: ValueRef<'_>| {
            let mut fold = folded(revert, ValueRef::Null);
            for id in ["m1", "m2", "m3"] {
                message(&mut fold, id, &json!({"role": "user"}));
                part(&mut fold, &format!("p{id}"), id, &json!({"type": "text"}));
            }
            message(&mut fold, "m4", &assistant(1, Some(2)));
            part(
                &mut fold,
                "s1",
                "m4",
                &json!({"type": "step-finish", "tokens": {"input": 3, "cache": {"read": 4, "write": 5}}}),
            );
            facts(&fold)
        };
        assert_eq!(build(ValueRef::Null).turns.fact, Fact::Exact(3));
        let reverted = br#"{"messageID": "m3"}"#;
        assert_eq!(build(ValueRef::Text(reverted)).turns.fact, Fact::Exact(2));
        let partial = br#"{"messageID": "m3", "partID": "x"}"#;
        let f = build(ValueRef::Text(partial));
        assert_eq!(f.turns.fact, Fact::Exact(2));
        assert_eq!(
            f.context_used.fact,
            Fact::Unknown(Reason::UnsupportedFormat)
        );
        assert_eq!(f.model.fact, Fact::Unknown(Reason::UnsupportedFormat));
        assert_eq!(
            build(ValueRef::Text(b"{")).turns.fact,
            Fact::Unknown(Reason::MalformedRecord)
        );
        assert_eq!(
            build(ValueRef::Text(b"[1]")).turns.fact,
            Fact::Unknown(Reason::UnsupportedFormat)
        );
        assert_eq!(
            build(ValueRef::Text(br#"{"x": 1}"#)).context_used.fact,
            Fact::Unknown(Reason::UnsupportedFormat)
        );
    }

    #[test]
    fn rule_oc_the_context_waits_for_a_completed_request_of_the_current_model() {
        let step = json!({"type": "step-finish",
            "tokens": {"input": 100, "output": 9, "reasoning": 9, "cache": {"read": 20, "write": 3}}});
        let build = |compacting: ValueRef<'_>, between: &dyn Fn(&mut Fold)| {
            let mut fold = folded(ValueRef::Null, compacting);
            message(
                &mut fold,
                "m1",
                &json!({"role": "user", "model": {"providerID": "p", "modelID": "m"}}),
            );
            message(&mut fold, "m2", &assistant(1, Some(2)));
            part(&mut fold, "s1", "m2", &step);
            between(&mut fold);
            facts(&fold)
        };
        let nothing = |_: &mut Fold| {};
        let f = build(ValueRef::Null, &nothing);
        assert_eq!(
            f.context_used.fact,
            Fact::Exact(Tokens::new(123)),
            "input + cache, never output"
        );
        assert_eq!(
            f.model.fact,
            Fact::Exact(ModelName {
                provider: Some("p".into()),
                model: "m".into()
            })
        );
        // A selected model change before its request completed.
        let changed = |fold: &mut Fold| {
            message(
                fold,
                "m3",
                &json!({"role": "user", "model": {"providerID": "q", "modelID": "n"}}),
            );
        };
        let f = build(ValueRef::Null, &changed);
        assert_eq!(f.context_used.fact, Fact::Unknown(Reason::NotRecorded));
        assert_eq!(
            f.model.fact,
            Fact::Exact(ModelName {
                provider: Some("p".into()),
                model: "m".into()
            }),
            "the latest request is still p/m's"
        );
        // A newer request on another model has no completed step yet.
        let other = |fold: &mut Fold| {
            let mut info = assistant(3, None);
            info["providerID"] = json!("q");
            message(fold, "m3", &info);
        };
        assert_eq!(
            build(ValueRef::Null, &other).context_used.fact,
            Fact::Unknown(Reason::NotRecorded)
        );
        // Compaction: `time_compacting`, a compaction prompt, a summary answer.
        assert_eq!(
            build(ValueRef::Integer(5), &nothing).context_used.fact,
            Fact::Unknown(Reason::NotRecorded)
        );
        let compaction = |fold: &mut Fold| {
            message(fold, "m3", &json!({"role": "user"}));
            part(fold, "pc", "m3", &json!({"type": "compaction"}));
        };
        assert_eq!(
            build(ValueRef::Null, &compaction).context_used.fact,
            Fact::Unknown(Reason::NotRecorded)
        );
        let summary = |fold: &mut Fold| {
            let mut info = assistant(3, Some(4));
            info["summary"] = json!(true);
            message(fold, "m3", &info);
        };
        let f = build(ValueRef::Null, &summary);
        assert_eq!(f.context_used.fact, Fact::Unknown(Reason::NotRecorded));
        assert_eq!(
            f.model.fact,
            Fact::Exact(ModelName {
                provider: Some("p".into()),
                model: "m".into()
            }),
            "a summary is never the latest request"
        );
    }

    #[test]
    fn rule_oc_missing_and_malformed_step_operands() {
        let ctx = |tokens: Value| {
            let mut fold = fresh();
            message(&mut fold, "m1", &assistant(1, Some(2)));
            part(
                &mut fold,
                "s1",
                "m1",
                &json!({"type": "step-finish", "tokens": tokens}),
            );
            facts(&fold).context_used.fact
        };
        assert_eq!(ctx(json!({"input": 1})), Fact::Unknown(Reason::NotRecorded));
        assert_eq!(
            ctx(json!({"input": 1, "cache": {"read": "x", "write": 1}})),
            Fact::Unknown(Reason::MalformedRecord)
        );
        assert_eq!(
            ctx(json!({"input": u64::MAX, "cache": {"read": 1, "write": 0}})),
            Fact::Unknown(Reason::MalformedRecord),
            "an overflowing sum is malformed"
        );
    }

    #[test]
    fn rule_oi_tools_count_by_part_and_the_clock_is_the_timing_folds() {
        let mut fold = fresh();
        message(&mut fold, "m1", &assistant(100, Some(2765)));
        message(&mut fold, "m2", &assistant(3000, None));
        own(&mut fold, "m1");
        own(&mut fold, "m2");
        let tool = |status: &str, start: u64, end: u64| json!({"type": "tool", "state": {"status": status, "time": {"start": start, "end": end}}});
        part(&mut fold, "t1", "m1", &tool("completed", 10, 14));
        part(&mut fold, "t2", "m1", &tool("error", 20, 21));
        part(
            &mut fold,
            "t3",
            "m2",
            &json!({"type": "tool", "state": {"status": "running"}}),
        );
        let f = facts(&fold);
        assert_eq!(f.tool_calls.fact, Fact::Exact(3));
        // The four timing stats are the composition's: the fold hands over none.
        assert_eq!(f.tool_time, BusyTime::pending());
        assert_eq!(f.model_time, BusyTime::pending());
        assert_eq!(f.turn_time, WallTime::pending());
        assert_eq!(f.waiting_time, WallTime::pending());
        let mut none = fresh();
        message(&mut none, "m1", &assistant(1, Some(2)));
        own(&mut none, "m1");
        assert_eq!(facts(&none).tool_calls.fact, Fact::Exact(0));
    }

    #[test]
    fn a_childs_work_is_never_added_and_the_parents_totals_read_partial() {
        let mut fold = fresh();
        fold.children(2);
        let f = facts(&fold);
        assert_eq!(f.input.fact, Fact::Partial(Tokens::new(10)));
        assert_eq!(f.tool_calls.fact, Fact::Partial(0));
        assert_eq!(f.cost.fact, Fact::Partial(Usd::from_native(0.5).unwrap()));
    }
}

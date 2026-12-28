//! In-memory Codex qualification only. No export or disk adapter.
//! The owner must serialize admission and finish, supply current authority from
//! trusted state, cancel on detach and tick while idle. Never infer a position
//! from arrival order. Missing producer coverage invalidates the entire run.
use serde::Serialize;
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

const CAPTURE: Duration = Duration::from_secs(900);
const PREVIEW: Duration = Duration::from_secs(600);
const LIMIT: usize = 16;
const MAX_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Owner {
    pub account: Uuid,
    pub workspace: Uuid,
    pub writer: Uuid,
    pub desktop: Uuid,
}

#[derive(Clone, Copy)]
pub(crate) struct Clock {
    wall: SystemTime,
    monotonic: Instant,
}

impl Clock {
    pub fn now() -> Self {
        Self {
            wall: SystemTime::now(),
            monotonic: Instant::now(),
        }
    }

    fn elapsed(self, start: Self) -> Option<Duration> {
        Some(
            self.wall
                .duration_since(start.wall)
                .ok()?
                .max(self.monotonic.checked_duration_since(start.monotonic)?),
        )
    }
}

#[derive(serde::Deserialize, Serialize)]
pub(crate) enum Kind {
    PreToolUse,
    PermissionRequest,
    PostToolUse,
}

#[derive(serde::Deserialize, Serialize)]
pub(crate) enum Delivery {
    Posted,
    Enqueued,
    Skipped,
    Failed,
}

#[derive(Default, serde::Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Fields {
    pub hook_event_name: bool,
    pub model: bool,
    pub permission_mode: bool,
    pub tool_name: bool,
    pub tool_response: bool,
}

// Borrow correlation values only during admission. Neither Event nor Run
// implements Debug or Serialize. Only the closed, typed row can be encoded.
pub(crate) struct Event<'a> {
    pub position: usize,
    pub kind: Kind,
    pub fields: Fields,
    pub turn: Option<&'a str>,
    pub tool_use: Option<&'a str>,
    pub delivery: Delivery,
}

#[derive(Serialize)]
struct Row {
    position: usize,
    kind: Kind,
    fields: Fields,
    turn: Option<usize>,
    tool_use: Option<usize>,
    delivery: Delivery,
}

#[derive(Default)]
struct Buffer {
    rows: Vec<Row>,
    turns: Vec<String>,
    tools: Vec<String>,
}

fn ordinal(values: &mut Vec<String>, value: &str) -> Result<usize, ()> {
    if value.is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
        return Err(());
    }
    if let Some(index) = values.iter().position(|v| v == value) {
        return Ok(index + 1);
    }
    values.push(value.to_owned());
    Ok(values.len())
}

impl Buffer {
    fn append(&mut self, event: Event<'_>) -> Result<(), ()> {
        if event.position != self.rows.len() + 1 || event.position > LIMIT {
            return Err(());
        }
        self.rows.push(Row {
            position: event.position,
            kind: event.kind,
            fields: event.fields,
            turn: event
                .turn
                .map(|v| ordinal(&mut self.turns, v))
                .transpose()?,
            tool_use: event
                .tool_use
                .map(|v| ordinal(&mut self.tools, v))
                .transpose()?,
            delivery: event.delivery,
        });
        Ok(())
    }
}

enum State {
    Collecting(Buffer),
    Preview {
        json: String,
        count: usize,
        verified: bool,
        finished: Clock,
        lifetime: Duration,
    },
    Incomplete,
    Closed,
}

pub(crate) struct Run {
    id: Uuid,
    owner: Owner,
    started: Clock,
    last: Clock,
    state: State,
}

impl Run {
    pub const FORMAT: u8 = 1;

    pub fn start(owner: Owner, now: Clock) -> Self {
        Self {
            id: Uuid::new_v4(),
            owner,
            started: now,
            last: now,
            state: State::Collecting(Buffer::default()),
        }
    }

    pub fn id(&self) -> Uuid {
        self.id
    }

    pub fn cancel(&mut self) {
        self.state = State::Closed;
    }

    pub fn closed(&self) -> bool {
        matches!(self.state, State::Closed)
    }
    pub fn admission_closed(&self) -> bool {
        matches!(self.state, State::Preview { .. })
    }
    pub fn incomplete(&self) -> bool {
        matches!(self.state, State::Incomplete)
    }

    pub fn lost_event(&mut self) {
        if matches!(self.state, State::Collecting(_) | State::Preview { .. }) {
            self.state = State::Incomplete;
        }
    }

    pub fn tick(&mut self, current: Owner, now: Clock) {
        if self.owner != current || now.elapsed(self.last).is_none() {
            self.cancel();
            return;
        }
        self.last = now;
        match &self.state {
            State::Collecting(_) => match now.elapsed(self.started) {
                Some(age) if age < CAPTURE => (),
                Some(age) if age < CAPTURE + PREVIEW => self.close(now, CAPTURE + PREVIEW - age),
                _ => self.cancel(),
            },
            State::Preview {
                finished, lifetime, ..
            } if !now.elapsed(*finished).is_some_and(|age| age < *lifetime) => self.cancel(),
            _ => (),
        }
    }

    fn close(&mut self, now: Clock, lifetime: Duration) {
        let State::Collecting(buffer) = &self.state else {
            return;
        };
        self.state = match serde_json::to_string(&buffer.rows) {
            Ok(json) if json.len() <= MAX_BYTES && !buffer.rows.is_empty() => State::Preview {
                json,
                count: buffer.rows.len(),
                verified: false,
                finished: now,
                lifetime,
            },
            _ => State::Incomplete,
        };
    }

    pub fn record(&mut self, current: Owner, id: Uuid, now: Clock, event: Event<'_>) -> bool {
        self.tick(current, now);
        if self.id != id {
            return false;
        }
        let State::Collecting(buffer) = &mut self.state else {
            return false;
        };
        if buffer.append(event).is_err() {
            self.lost_event();
            return false;
        }
        if buffer.rows.len() == LIMIT {
            self.close(now, PREVIEW);
        }
        true
    }

    pub fn finish(&mut self, current: Owner, id: Uuid, now: Clock, expected: usize) -> bool {
        self.tick(current, now);
        if self.id != id {
            return false;
        }
        // Final producer accounting still applies if a timer closed admission.
        let count = match &self.state {
            State::Collecting(buffer) => buffer.rows.len(),
            State::Preview { count, .. } => *count,
            _ => return false,
        };
        if expected != count {
            self.lost_event();
            return false;
        }
        self.close(now, PREVIEW);
        let State::Preview { verified, .. } = &mut self.state else {
            return false;
        };
        *verified = true;
        true
    }

    pub fn remaining_ms(&self, now: Clock) -> Option<u64> {
        let State::Preview {
            finished,
            lifetime,
            verified: true,
            ..
        } = &self.state
        else {
            return None;
        };
        Some(lifetime.checked_sub(now.elapsed(*finished)?)?.as_millis() as u64)
    }

    pub fn preview(&mut self, current: Owner, id: Uuid, now: Clock) -> Option<&str> {
        self.tick(current, now);
        match &self.state {
            State::Preview {
                json,
                verified: true,
                ..
            } if self.id == id => Some(json),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner() -> Owner {
        Owner {
            account: Uuid::new_v4(),
            workspace: Uuid::new_v4(),
            writer: Uuid::new_v4(),
            desktop: Uuid::new_v4(),
        }
    }

    fn sample(position: usize) -> Event<'static> {
        Event {
            position,
            kind: Kind::PermissionRequest,
            turn: Some("private-turn"),
            tool_use: Some("private-call"),
            fields: Fields {
                model: true,
                ..Default::default()
            },
            delivery: Delivery::Posted,
        }
    }

    #[test]
    fn only_ordinals_survive_finish_and_dismissal_drops_preview() {
        let now = Clock::now();
        let owner = owner();
        let mut run = Run::start(owner, now);
        let id = run.id;
        assert_ne!(id, Run::start(owner, now).id);
        assert!(run.record(
            owner,
            id,
            now,
            Event {
                kind: Kind::PreToolUse,
                delivery: Delivery::Skipped,
                ..sample(1)
            }
        ));
        assert!(run.record(owner, id, now, sample(2)));
        assert!(run.record(
            owner,
            id,
            now,
            Event {
                kind: Kind::PostToolUse,
                turn: Some("other"),
                ..sample(3)
            }
        ));
        assert!(run.preview(owner, id, now).is_none());
        assert!(run.finish(owner, id, now, 3));
        assert!(!run.record(owner, id, now, sample(4)));
        let preview = run.preview(owner, id, now).unwrap();
        assert!(!preview.contains("private"));
        assert!(!preview.contains("other"));
        let rows: serde_json::Value = serde_json::from_str(preview).unwrap();
        assert_eq!(rows[0]["turn"], 1);
        assert_eq!(rows[1]["tool_use"], rows[2]["tool_use"]);
        assert_eq!(rows[2]["turn"], 2);
        assert_eq!(rows[1]["fields"]["model"], true);
        run.cancel();
        assert!(run.preview(owner, id, now).is_none());
    }

    #[test]
    fn foreign_runs_cannot_append_and_lost_authority_is_terminal() {
        let now = Clock::now();
        let scope = owner();
        for changed in [
            Owner {
                writer: owner().writer,
                ..scope
            },
            Owner {
                workspace: owner().workspace,
                ..scope
            },
            Owner {
                account: owner().account,
                ..scope
            },
            Owner {
                desktop: owner().desktop,
                ..scope
            },
        ] {
            let mut run = Run::start(scope, now);
            let id = run.id;
            assert!(!run.record(scope, Uuid::new_v4(), now, sample(1)));
            assert!(run.record(scope, id, now, sample(1)));
            assert!(run.finish(scope, id, now, 1));
            assert!(run.preview(scope, Uuid::new_v4(), now).is_none());
            assert!(run.preview(changed, id, now).is_none());
            assert!(run.preview(scope, id, now).is_none());
        }
    }

    #[test]
    fn invalid_or_missing_events_leave_no_partial_result() {
        let now = Clock::now();
        let owner = owner();
        for bad in [
            sample(3),
            sample(1),
            Event {
                turn: Some(""),
                ..sample(2)
            },
            Event {
                tool_use: Some(&"x".repeat(129)),
                ..sample(2)
            },
        ] {
            let mut run = Run::start(owner, now);
            let id = run.id;
            assert!(run.record(owner, id, now, sample(1)));
            assert!(!run.record(owner, id, now, bad));
            assert!(matches!(run.state, State::Incomplete));
            assert!(!run.finish(owner, id, now, 1));
            assert!(run.preview(owner, id, now).is_none());
        }
        let mut run = Run::start(owner, now);
        run.record(owner, run.id, now, sample(1));
        assert!(!run.finish(owner, run.id, now, 2));
        assert!(matches!(run.state, State::Incomplete));
    }

    #[test]
    fn event_limit_closes_once_and_reads_never_extend_lifetime() {
        let now = Clock::now();
        let owner = owner();
        let mut run = Run::start(owner, now);
        let id = run.id;
        for n in 1..=16 {
            assert!(run.record(owner, id, now, sample(n)));
        }
        assert!(!run.record(owner, id, now, sample(17)));
        assert!(run.preview(owner, id, now).is_none());
        assert!(run.finish(owner, id, now, 16));
        assert!(run.preview(owner, id, now).unwrap().len() <= 16384);
        let later = Clock {
            wall: now.wall + Duration::from_secs(600),
            ..now
        };
        assert!(run.preview(owner, id, later).is_none());
        assert!(matches!(run.state, State::Closed));
    }

    #[test]
    fn sleeping_past_both_deadlines_never_restarts_the_preview_clock() {
        let now = Clock::now();
        let owner = owner();
        let mut run = Run::start(owner, now);
        let id = run.id;
        run.record(owner, id, now, sample(1));
        let later = Clock {
            wall: now.wall + Duration::from_secs(900),
            ..now
        };
        assert!(!run.record(owner, id, later, sample(2)));
        assert!(run.preview(owner, id, later).is_none());
        assert!(run.finish(owner, id, later, 1));
        assert!(run.preview(owner, id, later).is_some());
        let slept = Clock {
            wall: now.wall + Duration::from_secs(1500),
            ..now
        };
        assert!(run.preview(owner, id, slept).is_none());
        let mut run = Run::start(owner, now);
        run.record(owner, run.id, now, sample(1));
        assert!(run.preview(owner, run.id, slept).is_none());
    }

    #[test]
    fn missing_tail_at_deadline_cannot_publish_a_partial_run() {
        let now = Clock::now();
        let owner = owner();
        let mut run = Run::start(owner, now);
        let id = run.id();
        assert_eq!(Run::FORMAT, 1);
        run.record(
            owner,
            id,
            now,
            Event {
                delivery: Delivery::Enqueued,
                ..sample(1)
            },
        );
        let later = Clock {
            wall: now.wall + CAPTURE,
            ..now
        };
        assert!(run.preview(owner, id, later).is_none());
        assert!(!run.finish(owner, id, later, 2));
        assert!(run.incomplete());
        assert!(run.preview(owner, id, later).is_none());
    }

    #[test]
    fn loss_or_clock_regression_discards_data() {
        let now = Clock::now();
        let owner = owner();
        let mut run = Run::start(owner, now);
        let id = run.id();
        run.record(
            owner,
            id,
            now,
            Event {
                delivery: Delivery::Failed,
                ..sample(1)
            },
        );
        run.lost_event();
        assert!(run.incomplete());
        assert!(run.preview(owner, id, now).is_none());
        let mut run = Run::start(owner, now);
        let id = run.id();
        run.record(owner, id, now, sample(1));
        let later = Clock {
            wall: now.wall + Duration::from_secs(500),
            ..now
        };
        run.tick(owner, later);
        assert!(!run.finish(owner, id, now, 1));
        assert!(run.preview(owner, id, now).is_none());
    }
}

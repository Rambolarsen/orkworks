use super::*;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};

pub(super) const FRAME: usize = 1024 * 1024;
pub(super) const TOTAL: usize = 4 * FRAME;
pub(super) const COUNT: usize = 64;

pub(super) struct Trace<'a> {
    thread: &'a str,
    turn: Option<String>,
    reply: bool,
    thread_seen: bool,
    started: bool,
    user: Option<String>,
    agent_started: bool,
    answer: bool,
    done: bool,
    delta: String,
}

fn id(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .ok_or("turn-id")
}

fn allowed_status(status: &Value) -> bool {
    status == &json!({"type":"idle"}) || status == &json!({"type":"active","activeFlags":[]})
}

fn answer(item: &Value) -> bool {
    item["type"] == "agentMessage"
        && item["id"] == ITEM
        && item["text"] == ANSWER
        && (item["phase"].is_null() || item["phase"] == "final_answer")
}

impl<'a> Trace<'a> {
    pub(super) fn new(thread: &'a str) -> Self {
        Self {
            thread,
            turn: None,
            reply: false,
            thread_seen: false,
            started: false,
            user: None,
            agent_started: false,
            answer: false,
            done: false,
            delta: String::new(),
        }
    }

    fn bind(&mut self, turn: &Value, status: &str) -> Result<()> {
        let key = id(&turn["id"])?;
        if self.turn.as_deref().is_some_and(|old| old != key)
            || turn["status"] != status
            || !turn["error"].is_null()
            || (!turn["rootTurnId"].is_null() && turn["rootTurnId"] != key)
        {
            return Err("turn-mismatch");
        }
        let items = turn["items"].as_array().ok_or("turn-items")?;
        match items.as_slice() {
            [] => {}
            [item] if status == "completed" && answer(item) => {}
            _ => return Err("turn-items"),
        }
        self.turn = Some(key.to_owned());
        Ok(())
    }

    pub(super) fn observe(&mut self, frame: Value) -> Result<()> {
        let fields = frame.as_object().ok_or("turn-envelope")?;
        if self.done {
            return Err("turn-trailing");
        }
        if fields.contains_key("id") {
            if fields.len() != 2
                || frame["id"] != 3
                || self.reply
                || frame["result"].as_object().map(|v| v.len()) != Some(1)
            {
                return Err("turn-reply");
            }
            self.bind(&frame["result"]["turn"], "inProgress")?;
            self.reply = true;
            return Ok(());
        }
        if fields
            .keys()
            .any(|k| !matches!(k.as_str(), "method" | "params" | "emittedAtMs"))
        {
            return Err("turn-envelope");
        }
        let p = &frame["params"];
        let method = id(&frame["method"])?;
        if method == "thread/started"
            && !self.thread_seen
            && !self.started
            && !self.reply
            && allowed_status(&p["thread"]["status"])
            && p["thread"]["id"] == self.thread
            && p["thread"]["turns"] == json!([])
            && p["thread"]["modelProvider"] == "ork610-local"
        {
            self.thread_seen = true;
            return Ok(());
        }
        if p["threadId"] != self.thread {
            return Err("turn-thread");
        }
        match method {
            "thread/status/changed" if allowed_status(&p["status"]) => Ok(()),
            "turn/started" if !self.started => {
                self.bind(&p["turn"], "inProgress")?;
                self.started = true;
                Ok(())
            }
            "turn/completed" if self.answer && self.reply => {
                self.bind(&p["turn"], "completed")?;
                self.done = true;
                Ok(())
            }
            _ if !self.started || self.turn.as_deref() != p["turnId"].as_str() => {
                Err("turn-correlation")
            }
            "thread/tokenUsage/updated" if p["tokenUsage"].is_object() => Ok(()),
            "item/started" | "item/completed" if !self.answer => {
                self.item(&p["item"], method == "item/completed")
            }
            "item/agentMessage/delta"
                if self.agent_started && !self.answer && p["itemId"] == ITEM =>
            {
                self.delta
                    .push_str(p["delta"].as_str().ok_or("turn-delta")?);
                if !ANSWER.starts_with(&self.delta) {
                    return Err("turn-delta");
                }
                Ok(())
            }
            _ => Err("turn-event"),
        }
    }

    fn item(&mut self, item: &Value, completed: bool) -> Result<()> {
        match item["type"].as_str() {
            Some("userMessage") if !self.agent_started => {
                let key = id(&item["id"])?;
                if item["content"].as_array().map(Vec::len) != Some(1)
                    || item["content"][0]["type"] != "text"
                    || item["content"][0]["text"] != PROMPT
                    || key == ITEM
                {
                    return Err("turn-user");
                }
                if completed {
                    if self.user.as_deref() != Some(key) {
                        return Err("turn-user");
                    }
                    self.user = Some(String::new());
                } else if self.user.replace(key.to_owned()).is_some() {
                    return Err("turn-user");
                }
            }
            Some("agentMessage")
                if item["id"] == ITEM && self.user.as_deref().is_none_or(str::is_empty) =>
            {
                if completed && answer(item) && (self.delta.is_empty() || self.delta == ANSWER) {
                    self.answer = true;
                } else if !completed
                    && !self.agent_started
                    && (item["text"] == "" || item["text"] == ANSWER)
                {
                    self.agent_started = true;
                } else {
                    return Err("turn-answer");
                }
            }
            _ => return Err("turn-item"),
        }
        Ok(())
    }

    pub(super) fn finish(&self) -> Result<()> {
        if self.done {
            Ok(())
        } else {
            Err("turn-incomplete")
        }
    }
}

pub(super) async fn read_trace(
    mut output: impl AsyncBufRead + Unpin,
    thread: &str,
    written: &std::cell::Cell<bool>,
) -> Result<()> {
    let mut trace = Trace::new(thread);
    let mut remaining = TOTAL;
    for _ in 0..COUNT {
        let mut bytes = Vec::new();
        (&mut output)
            .take(remaining.min(FRAME) as u64)
            .read_until(b'\n', &mut bytes)
            .await
            .map_err(|_| "turn-read")?;
        if bytes.last() != Some(&b'\n') {
            return Err("turn-frame");
        }
        remaining -= bytes.len();
        trace.observe(parse_strict_json(&bytes, FRAME).map_err(|_| "turn-json")?)?;
        if (trace.agent_started || trace.answer) && !written.get() {
            return Err("turn-before-response");
        }
        if trace.done {
            return trace.finish();
        }
    }
    Err("turn-count")
}

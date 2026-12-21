//! ADR 0153 comparison only. One ordered synthetic stream per bound
//! launch. Claude does not supply the replay sequence or a readiness bit.
use serde::Deserialize;
use std::collections::HashSet;

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Candidate {
    Working,
    Idle,
    NeedsYou,
}

// Select structural fields only. Never retain descriptions, messages,
// transcripts, commands or scheduled wakeups.
#[derive(Deserialize)]
struct Hook {
    session_id: String,
    hook_event_name: String,
    agent_id: Option<String>,
    agent_type: Option<String>,
    stop_hook_active: Option<bool>,
    background_tasks: Option<Vec<Task>>,
}

#[derive(Deserialize)]
struct Task {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    status: String,
}

const MAX_JOBS: usize = 256;

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

// The parent registry is a snapshot, never a delta. Its task IDs do
// not have to equal lifecycle agent IDs. Only retain whether it was busy.
fn busy(tasks: Option<Vec<Task>>) -> Option<bool> {
    let tasks = tasks?;
    if tasks.len() > MAX_JOBS {
        return None;
    }
    let mut ids = HashSet::new();
    for task in tasks {
        if !valid_id(&task.id)
            || !ids.insert(task.id)
            || task.status != "running"
            || !matches!(task.kind.as_str(), "shell" | "subagent")
        {
            return None;
        }
    }
    Some(!ids.is_empty())
}

pub(super) struct Jobs {
    session: String,
    agents: HashSet<String>,
    finished: HashSet<String>,
    tasks: Option<bool>,
    parent_stopped: bool,
    sequence: u64,
    lost: bool,
    #[cfg(test)]
    instance: uuid::Uuid,
}

#[cfg(test)]
impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Jobs")
            .field("active_agents", &self.agents.len())
            .finish_non_exhaustive()
    }
}

impl Jobs {
    pub(super) fn new(session: &str) -> Self {
        Self {
            session: session.into(),
            agents: HashSet::new(),
            finished: HashSet::new(),
            tasks: None,
            parent_stopped: false,
            sequence: 0,
            lost: false,
            #[cfg(test)]
            instance: uuid::Uuid::new_v4(),
        }
    }

    #[cfg(test)]
    pub(super) fn stamp(&self, session: &str) -> Option<(uuid::Uuid, u64)> {
        (session == self.session).then_some((self.instance, self.sequence))
    }

    // Only an admitted frame can contribute its paired foreground sample.
    pub(super) fn observe(&mut self, sequence: u64, bytes: &[u8]) -> bool {
        if sequence <= self.sequence {
            return false;
        }
        let event = (bytes.len() <= 256 * 1024)
            .then(|| serde_json::from_slice::<Hook>(bytes).ok())
            .flatten();
        if event
            .as_ref()
            .is_some_and(|hook| hook.session_id != self.session)
        {
            return false;
        }
        if sequence != self.sequence + 1 {
            self.lost = true;
        }
        self.sequence = sequence;
        let Some(event) = event else {
            self.lost = true;
            return false;
        };
        match event.hook_event_name.as_str() {
            "SubagentStart" | "SubagentStop" => {
                let Some(id) = event.agent_id.filter(|id| valid_id(id)) else {
                    self.lost = true;
                    return false;
                };
                if event
                    .agent_type
                    .as_deref()
                    .is_none_or(|ty| ty.trim().is_empty())
                {
                    self.lost = true;
                    return false;
                }
                // A repeated completion cannot replace a newer parent snapshot.
                if event.hook_event_name == "SubagentStop" && self.finished.contains(&id) {
                    return true;
                }
                self.parent_stopped = false;
                if event.hook_event_name == "SubagentStart" {
                    // Reuse after completion is ambiguous without an execution ID.
                    if self.finished.contains(&id)
                        || (self.agents.len() + self.finished.len() >= MAX_JOBS
                            && !self.agents.contains(&id))
                    {
                        self.lost = true;
                        return false;
                    }
                    self.agents.insert(id);
                } else if event.stop_hook_active == Some(false) && self.agents.remove(&id) {
                    self.finished.insert(id);
                    self.tasks = busy(event.background_tasks);
                }
            }
            "Stop"
                if event.agent_id.is_none()
                    && event.agent_type.is_none()
                    && event.stop_hook_active == Some(false) =>
            {
                self.tasks = busy(event.background_tasks);
                self.parent_stopped = true;
            }
            _ => self.parent_stopped = false,
        }
        true
    }

    // The caller supplies a *later* independent foreground sample.
    // Neither a stop callback nor an empty task list authorizes Idle.
    pub(super) fn project(&self, foreground: Option<Candidate>) -> Option<Candidate> {
        use Candidate::*;
        match foreground {
            Some(NeedsYou) => Some(NeedsYou),
            Some(Working) => Some(Working),
            _ if !self.agents.is_empty() || self.tasks == Some(true) => Some(Working),
            Some(Idle) if !self.lost && self.parent_stopped && self.tasks == Some(false) => {
                Some(Idle)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "bca03a1b-a9b2-4441-b03e-14a78803b1d4";

    fn hook(jobs: &mut Jobs, seq: u64, mut body: serde_json::Value) {
        body["session_id"] = json!(ID);
        jobs.observe(seq, &serde_json::to_vec(&body).unwrap());
    }

    fn stop(tasks: serde_json::Value) -> serde_json::Value {
        json!({"hook_event_name":"Stop","stop_hook_active":false,"background_tasks":tasks})
    }

    #[test]
    fn parent_snapshot_replaces_membership_without_counting_shells_as_agents() {
        use Candidate::*;
        let mut jobs = Jobs::new(ID);
        assert_eq!(jobs.project(Some(Idle)), None);
        let shell = json!({"id":"b","type":"shell","status":"running","command":"sensitive"});
        let agent = json!({"id":"a","type":"subagent","status":"running","description":"private"});
        hook(&mut jobs, 1, stop(json!([shell, agent])));
        assert_eq!(jobs.project(Some(Idle)), Some(Working));
        assert_eq!(jobs.project(Some(NeedsYou)), Some(NeedsYou));
        hook(&mut jobs, 2, stop(json!([shell])));
        hook(&mut jobs, 1, stop(json!([])));
        assert_eq!(jobs.project(None), Some(Working));
        hook(&mut jobs, 3, stop(json!([])));
        assert_eq!(jobs.project(None), None);
        assert_eq!(jobs.project(Some(Working)), Some(Working));
        assert_eq!(jobs.project(Some(Idle)), Some(Idle));
    }

    #[test]
    fn unknown_or_blocked_stops_and_lost_order_never_prove_idle() {
        let task = json!({"id":"a","type":"shell","status":"running"});
        for body in [
            json!({"hook_event_name":"Stop","stop_hook_active":false}),
            json!({"hook_event_name":"Stop","stop_hook_active":true,"background_tasks":[]}),
            json!({"hook_event_name":"Stop","background_tasks":[]}),
            json!({"hook_event_name":"Stop","agent_id":"nested","stop_hook_active":false,"background_tasks":[]}),
            stop(json!([task, task])),
            stop(json!([{"id":"a","type":"other","status":"running"}])),
            stop(json!([{"id":"a","type":"shell","status":"completed"}])),
        ] {
            let mut jobs = Jobs::new(ID);
            hook(&mut jobs, 1, stop(json!([])));
            hook(&mut jobs, 2, body);
            assert_eq!(jobs.project(Some(Candidate::Idle)), None);
        }
        let mut jobs = Jobs::new(ID);
        hook(&mut jobs, 2, stop(json!([])));
        hook(&mut jobs, 3, stop(json!([])));
        assert_eq!(jobs.project(Some(Candidate::Idle)), None);
    }

    #[test]
    fn agent_lifetime_is_independent_of_the_parent_task_snapshot() {
        let mut jobs = Jobs::new(ID);
        let start =
            json!({"hook_event_name":"SubagentStart","agent_id":"a","agent_type":"Explore"});
        let end = json!({"hook_event_name":"SubagentStop","agent_id":"a","agent_type":"Explore","stop_hook_active":false,"background_tasks":[]});
        hook(&mut jobs, 1, start.clone());
        hook(&mut jobs, 2, start);
        hook(&mut jobs, 3, stop(json!([])));
        let mut foreign = end.clone();
        foreign["session_id"] = json!("39dc905e-92db-4173-ac87-60ac5bfa3d39");
        let stamp = jobs.stamp(ID).unwrap();
        assert!(!jobs.observe(4, &serde_json::to_vec(&foreign).unwrap()));
        assert_eq!(jobs.stamp(ID), Some(stamp));
        assert_eq!(
            jobs.project(Some(Candidate::Idle)),
            Some(Candidate::Working)
        );
        let mut blocked = end.clone();
        blocked["stop_hook_active"] = json!(true);
        hook(&mut jobs, 4, blocked);
        assert_eq!(
            jobs.project(Some(Candidate::Idle)),
            Some(Candidate::Working)
        );
        hook(&mut jobs, 5, end.clone());
        assert_eq!(jobs.project(Some(Candidate::Idle)), None);
        hook(&mut jobs, 6, stop(json!([])));
        assert_eq!(jobs.project(Some(Candidate::Idle)), Some(Candidate::Idle));
        hook(&mut jobs, 7, end);
        assert_eq!(jobs.project(Some(Candidate::Idle)), Some(Candidate::Idle));
    }

    #[test]
    fn incomplete_start_can_hide_a_child_even_after_a_parent_stop() {
        for bad in [
            json!({"hook_event_name":"SubagentStart","agent_id":"a"}),
            json!({"hook_event_name":"SubagentStart","agent_id":"b","agent_type":" "}),
        ] {
            let mut jobs = Jobs::new(ID);
            hook(&mut jobs, 1, bad);
            hook(&mut jobs, 2, stop(json!([])));
            assert_eq!(jobs.project(Some(Candidate::Idle)), None);
        }
    }
}

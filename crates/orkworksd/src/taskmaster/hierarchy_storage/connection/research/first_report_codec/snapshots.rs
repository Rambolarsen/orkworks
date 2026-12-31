//! Offline checks at a single publication position. The projection owner
//! supplies complete, ordered observations on both sides of invalidation.
//! This module neither allocates tracking slots nor serves current reads.
use super::super::discovery::{traverse, Budget, Page, View};
use super::{Binding, Value};
use crate::taskmaster::root_bootstrap::wire::id;
use std::collections::HashMap;

const MAX_VERSION: u32 = i32::MAX as u32;

// Serialize only to charge the private observation to the discovery budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(in super::super) enum Slot {
    Untracked,
    Version(u32),
    Exhausted,
}

impl Slot {
    fn invalidate(self) -> Self {
        match self {
            Self::Version(MAX_VERSION) => Self::Exhausted,
            Self::Version(n) => Self::Version(n + 1),
            Self::Untracked | Self::Exhausted => self,
        }
    }
}

pub(in super::super) struct Frame {
    pub(in super::super) generation: Value,
    // Exact owner-validated visible inputs per run, including detail,
    // navigation and availability. Exclude counters and polling metadata.
    pub(in super::super) visible: Vec<Page<(Value, Vec<u8>)>>,
    // Independent complete lookup, including explicit untracked results.
    pub(in super::super) tracking: Vec<Page<(Value, Slot)>>,
}

impl Frame {
    fn runs(
        &self,
        view: &View,
        generation: &Value,
        budget: &mut Budget,
    ) -> Option<HashMap<&str, (&[u8], Slot)>> {
        budget.observe()?;
        budget.json(&self.generation)?;
        if &self.generation != generation {
            return None;
        }
        let mut slots = HashMap::new();
        traverse(&self.tracking, view, budget, |entry, b| {
            b.json(entry)?;
            if let Slot::Version(n) = entry.1 {
                if !(1..=MAX_VERSION).contains(&n) {
                    return None;
                }
            }
            slots
                .insert(id(&entry.0).ok()?, entry.1)
                .is_none()
                .then_some(())
        })?;
        let mut runs = HashMap::new();
        traverse(&self.visible, view, budget, |(run, bytes), b| {
            b.json(run)?;
            b.charge(bytes.len())?;
            let key = id(run).ok()?;
            let slot = slots.remove(key)?;
            if bytes.is_empty() || runs.insert(key, (bytes.as_slice(), slot)).is_some() {
                return None;
            }
            Some(())
        })?;
        slots.is_empty().then_some(runs)
    }
}

pub(in super::super) enum Position {
    Publication,
    Retry,
}

impl Binding {
    pub(in super::super) fn check_snapshots(
        &self,
        position: Position,
        before: &Frame,
        after: &Frame,
        budget: &mut Budget,
    ) -> Option<()> {
        // Both ranges describe the same committed report C. Their values
        // bracket only this publication (or one exact same-lifetime retry).
        let identity = &self.source["reportIdentity"];
        let view = View {
            workspace: id(&identity["workspaceId"]).ok()?.into(),
            predecessor: self.origin.clone(),
        };
        let generation = &identity["sidecarGeneration"];
        let producer = id(&identity["runId"]).ok()?;
        let prior = before.runs(&view, generation, budget)?;
        let mut final_runs = after.runs(&view, generation, budget)?;
        if !prior.contains_key(producer) {
            return None;
        }
        for (run, (old, slot)) in prior {
            let (new, actual) = final_runs.remove(run)?;
            let changed = old != new;
            match position {
                Position::Publication if run == producer && !changed => return None,
                Position::Retry if changed => return None,
                _ => (),
            }
            let expected = if changed { slot.invalidate() } else { slot };
            if actual != expected {
                return None;
            }
        }
        final_runs.is_empty().then_some(())
    }
}

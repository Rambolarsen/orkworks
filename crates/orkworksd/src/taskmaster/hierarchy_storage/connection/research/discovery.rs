//! Captured quota projections at the original predecessor. The qualified
//! reader must establish complete physical ranges in one transaction, including
//! the terminal probe. No request may supply pages or an absence assertion.
//! Physical visits, SQL deadlines, source validation and all work outside
//! these projections remain the reader's responsibility.
use super::recount::{Occurrence, Source};
use crate::taskmaster::root_bootstrap::wire::canonical;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{self, Write},
};

pub(super) const FAMILIES: [&str; 5] = [
    "objects",
    "payloads",
    "receipt_slots",
    "evaluation_artifact_streams",
    "artifact_read_debits",
];

#[derive(Clone, PartialEq)]
pub(super) struct View {
    pub(super) workspace: String,
    pub(super) predecessor: Value,
}

pub(super) struct Inventory {
    pub(super) view: View,
    pub(super) retained: super::retained::Retained,
    pub(super) ranges: BTreeMap<&'static str, Ranges>,
    // Remainder after other work in this admission. One allowance across
    // all families, both directions and all pages.
    pub(super) budget: Budget,
}

pub(super) struct Ranges {
    pub(super) owners: Vec<Page<IndexEntry>>,
    pub(super) sources: Vec<Page<Occurrence>>,
}

pub(super) struct IndexEntry {
    pub(super) key: Vec<u8>,
    pub(super) owner: Value,
}

// A separate empty probe ends a range. A short page never establishes EOF.
pub(super) struct Page<T> {
    pub(super) view: View,
    // Number of entries already returned by this private cursor when
    // the page was read. Never infer this from the surviving pages.
    pub(super) offset: usize,
    pub(super) entries: Vec<T>,
}

#[derive(Clone, Copy)]
pub(super) struct Budget {
    observations: usize,
    bytes: usize,
}

impl Budget {
    pub(super) fn new() -> Self {
        Self {
            observations: 4096,
            bytes: 16 * 1024 * 1024,
        }
    }

    pub(super) fn observe(&mut self) -> Option<()> {
        self.observations = self.observations.checked_sub(1)?;
        Some(())
    }

    pub(super) fn charge(&mut self, n: usize) -> Option<()> {
        self.bytes = self.bytes.checked_sub(n)?;
        Some(())
    }

    #[cfg(test)]
    pub(super) fn remaining_bytes(&self) -> usize {
        self.bytes
    }

    // Compact JSON has the same byte length in any key order. Stream into
    // the limit instead of allocating another canonical body to measure it.
    pub(super) fn json(&mut self, value: &impl serde::Serialize) -> Option<()> {
        serde_json::to_writer(self, value).ok()
    }
}

impl Write for Budget {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.charge(buf.len())
            .ok_or_else(|| io::Error::other("discovery byte limit"))?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Inventory {
    pub(super) fn paired(&self, mut budget: Budget) -> Option<Vec<(&Occurrence, &Value)>> {
        if self.ranges.len() != FAMILIES.len() {
            return None;
        }
        let mut pairs = Vec::new();
        for family in FAMILIES {
            let ranges = self.ranges.get(family)?;
            let mut owners = BTreeMap::new();
            traverse(&ranges.owners, &self.view, &mut budget, |entry, budget| {
                budget.charge(entry.key.len())?;
                budget.json(&entry.owner)?;
                owners
                    .insert(entry.key.as_slice(), &entry.owner)
                    .is_none()
                    .then_some(())
            })?;
            traverse(&ranges.sources, &self.view, &mut budget, |row, budget| {
                if row.source.table() != family {
                    return None;
                }
                budget.json(&row.key)?;
                // Account for the owned canonical lookup copy before allocating it.
                budget.json(&row.key)?;
                let key = canonical(&row.key).ok()?;
                let owner = owners.remove(key.as_slice())?;
                match &row.source {
                    Source::Object { body, digest } => {
                        #[derive(serde::Serialize)]
                        struct Envelope<'a> {
                            body: &'a Value,
                            digest: &'a Value,
                        }
                        budget.json(&Envelope { body, digest })?;
                    }
                    Source::Payload(bytes) => budget.charge(bytes.len())?,
                    Source::Receipt { consumed } => budget.json(consumed)?,
                    Source::Mapping(value) | Source::Debit(value) => budget.json(value)?,
                }
                pairs.push((row, owner));
                Some(())
            })?;
            if !owners.is_empty() {
                return None;
            }
        }
        Some(pairs)
    }
}

pub(super) fn traverse<'a, T>(
    pages: &'a [Page<T>],
    view: &View,
    budget: &mut Budget,
    mut visit: impl FnMut(&'a T, &mut Budget) -> Option<()>,
) -> Option<()> {
    let (end, data) = pages.split_last()?;
    let mut offset = 0;
    for page in data {
        budget.observe()?;
        if &page.view != view || page.offset != offset || page.entries.is_empty() {
            return None;
        }
        for entry in &page.entries {
            budget.observe()?;
            visit(entry, budget)?;
            offset += 1;
        }
    }
    budget.observe()?;
    (&end.view == view && end.offset == offset && end.entries.is_empty()).then_some(())
}

//! Only a fresh assessment by the same parent is understood after C.
//! The history check already verified the input, decision, report source,
//! runtime and direct proof for each revision. Rebuild the mutable effects
//! here before comparing the complete physical difference from H.
use super::super::super::ledger::sequence;
use super::super::input::advance_run;
use super::{
    charged_pool, check_with_control, control_charges::body, decode, insertion, replace, Budget,
    Charge, ControlInputs, RegistryProof, Value, CONTROL,
};
use std::collections::BTreeMap;

impl RegistryProof<'_> {
    pub(in super::super) fn extend_reassessments<'a>(
        &'a self,
        local: &'a ControlInputs<'_>,
        changes: &mut Vec<(&'a Value, Value)>,
        budget: &mut Budget,
    ) -> Option<()> {
        let evidence = &local.evidence;
        let mut previous = &self.after.predecessor;
        let publication = sequence(previous)?;
        let mut later = BTreeMap::new();
        for input in evidence.history.inputs.iter().flat_map(|p| &p.entries) {
            let seq = sequence(&input["value"]["lastCommit"])?;
            if seq > publication && later.insert(seq, input).is_some() {
                return None;
            }
        }

        let key = &local.selection.run["key"];
        let mut run = body(local.selection.run)?;
        let mut control = None;
        for (seq, input) in later {
            let link = &input["value"]["lastCommit"];
            let bytes = evidence.manifests.get(&seq)?;
            budget.observe()?;
            budget.charge(bytes.len())?;
            let manifest = decode(bytes, 2 * 1024 * 1024).ok()?;
            super::check_step(&manifest, previous)?;
            if manifest["commandKind"] == "report-publication"
                || input["value"]["producer"] != run["body"]["parentRuntime"]
            {
                return None;
            }
            let input_key = &input["key"];
            let value = body(input)?;
            let mut next = run.clone();
            next["body"] = advance_run(&run["body"], input_key, &value)?;
            for part in [input_key, &value, key, &run, key, &next] {
                budget.json(part)?;
            }
            let mut charge = Charge::default();
            charge.record(input_key, None, &value)?;
            charge.record(key, Some(&run), &next)?;
            let mut expected = vec![
                insertion("research_control_inputs", input_key, value)?,
                replace("research_run_controls", key, run, next.clone())?,
            ];
            let pool = charged_pool(
                key,
                CONTROL,
                control.as_ref().unwrap_or(&self.after.control),
                charge,
                &mut expected,
            )?;
            check_with_control(self.after, &pool)?;
            let actual = manifest["changes"].as_array()?;
            if actual.len() != expected.len()
                || !expected.iter().all(|change| actual.contains(change))
            {
                return None;
            }
            extend(changes, previous, link, expected)?;
            run = next;
            previous = link;
            control = Some(pool);
        }
        (previous == &evidence.view.predecessor).then_some(())
    }
}

// Preserve each immutable insertion. For replacements, the comparison
// still starts at H, but the new last write must start where the prior
// proof ended. Never substitute today's digest for an intermediate proof.
fn extend<'a>(
    changes: &mut Vec<(&'a Value, Value)>,
    previous: &Value,
    link: &'a Value,
    expected: Vec<Value>,
) -> Option<()> {
    for mut change in expected {
        if change["beforeDigest"].is_null() {
            changes.push((link, change));
            continue;
        }
        let (origin, prior) = changes.iter_mut().find(|(_, prior)| {
            prior["table"] == change["table"] && prior["key"] == change["key"]
        })?;
        if *origin != previous || prior["afterDigest"] != change["beforeDigest"] {
            return None;
        }
        prior["afterDigest"] = change["afterDigest"].take();
        *origin = link;
    }
    Some(())
}

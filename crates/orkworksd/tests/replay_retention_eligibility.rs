//! Synthetic qualification only (#3285). No production callers, authority or file effects.
use chrono::{DateTime, TimeDelta, Utc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fact {
    Qualified,
    Protected,
    Unavailable,
}

#[derive(Clone, Copy)]
struct OwnerFacts {
    workspace_authority: Fact,
    // Exact, nondeleted creation in the selected leased authority.
    current_creation: Fact,
    finalized: Fact,
    closed_organization: Fact,
    unfavorited: Fact,
    unpinned: Fact,
    all_relevant_owners_readable: Fact,
    no_pending_operation: Fact,
    no_unresolved_recovery: Fact,
    writers_drained: Fact,
    // Contained, unaliased regular raw replay with an exact owner binding.
    owned_raw_file: Fact,
}

#[derive(Clone, Copy)]
enum OptionalOutput<'a> {
    Absent, // Owner-proved absence, not an unreadable field.
    Present(&'a str),
    Unavailable,
}

#[derive(Clone, Copy)]
struct AgeFacts<'a> {
    created: Option<&'a str>,
    activity: Option<&'a str>,
    output: OptionalOutput<'a>,
    file_modified: Option<&'a str>,
    organization_changes: Option<&'a [&'a str]>,
    finalized_upper: Option<&'a str>,
    mutated_upper: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
enum Observation {
    Disabled,
    Protected,
    Unavailable,
    TooRecent(DateTime<Utc>),
    ObservedEligible(DateTime<Utc>),
}

// All inputs are synthetic owner assertions. This is deliberately not a proof
// of ownership, clock continuity, or a permit that any runtime can consume.
fn classify(
    days: Option<i64>,
    clock: Option<DateTime<Utc>>,
    owners: OwnerFacts,
    age: AgeFacts<'_>,
) -> Observation {
    let Some(days) = days.filter(|days| (1..=3650).contains(days)) else {
        return Observation::Disabled;
    };
    let required = [
        owners.workspace_authority,
        owners.current_creation,
        owners.finalized,
        owners.closed_organization,
        owners.unfavorited,
        owners.unpinned,
        owners.all_relevant_owners_readable,
        owners.no_pending_operation,
        owners.no_unresolved_recovery,
        owners.writers_drained,
        owners.owned_raw_file,
    ];
    if required.contains(&Fact::Protected) {
        return Observation::Protected;
    }
    if required.contains(&Fact::Unavailable) {
        return Observation::Unavailable;
    }
    let Some(now) = clock.filter(|now| now.timestamp_subsec_nanos() < 1_000_000_000) else {
        return Observation::Unavailable;
    };
    let Some(cutoff) = now.checked_sub_signed(TimeDelta::days(days)) else {
        return Observation::Unavailable;
    };
    let Some(anchor) = age_anchor(now, age) else {
        return Observation::Unavailable;
    };
    if anchor <= cutoff {
        Observation::ObservedEligible(anchor)
    } else {
        Observation::TooRecent(anchor)
    }
}

fn timestamp(raw: &str) -> Option<DateTime<Utc>> {
    // Do not let an over-precise fractional second round down across the cutoff.
    if raw
        .split_once('.')
        .is_some_and(|(_, fraction)| fraction.bytes().take_while(u8::is_ascii_digit).count() > 9)
    {
        return None;
    }
    let parsed = DateTime::parse_from_rfc3339(raw).ok()?;
    // The fixed elapsed-day rule has not qualified leap-second representation.
    (parsed.timestamp_subsec_nanos() < 1_000_000_000).then(|| parsed.with_timezone(&Utc))
}

fn age_anchor(now: DateTime<Utc>, age: AgeFacts<'_>) -> Option<DateTime<Utc>> {
    let created = timestamp(age.created?)?;
    if created > now {
        return None;
    }
    let valid = |raw: &str| timestamp(raw).filter(|time| (created..=now).contains(time));
    let activity = valid(age.activity?)?;
    let file_modified = valid(age.file_modified?)?;
    let finalized_upper = valid(age.finalized_upper?)?;
    let mutated_upper = valid(age.mutated_upper?)?;
    let mut anchor = created
        .max(activity)
        .max(file_modified)
        .max(finalized_upper)
        .max(mutated_upper);
    if file_modified > mutated_upper {
        return None;
    }
    match age.output {
        OptionalOutput::Absent => {}
        OptionalOutput::Present(raw) => {
            let output = valid(raw)?;
            if output > finalized_upper {
                return None;
            }
            anchor = anchor.max(output);
        }
        OptionalOutput::Unavailable => return None,
    }
    for change in age.organization_changes? {
        anchor = anchor.max(valid(change)?);
    }
    Some(anchor)
}

const NOW: &str = "2026-12-11T12:00:00Z";
const CREATED: &str = "2026-11-01T00:00:00Z";
const OLD: &str = "2026-11-02T12:00:00Z";
const CUTOFF: &str = "2026-12-10T12:00:00Z";
const RECENT: &str = "2026-12-10T12:00:00.000000001Z";
const FUTURE: &str = "2026-12-11T12:00:00.000000001Z";

fn utc(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .unwrap()
        .with_timezone(&Utc)
}

fn qualified() -> OwnerFacts {
    OwnerFacts {
        workspace_authority: Fact::Qualified,
        current_creation: Fact::Qualified,
        finalized: Fact::Qualified,
        closed_organization: Fact::Qualified,
        unfavorited: Fact::Qualified,
        unpinned: Fact::Qualified,
        all_relevant_owners_readable: Fact::Qualified,
        no_pending_operation: Fact::Qualified,
        no_unresolved_recovery: Fact::Qualified,
        writers_drained: Fact::Qualified,
        owned_raw_file: Fact::Qualified,
    }
}

fn old_age() -> AgeFacts<'static> {
    AgeFacts {
        created: Some(CREATED),
        activity: Some(OLD),
        output: OptionalOutput::Present(OLD),
        file_modified: Some(OLD),
        organization_changes: Some(&[]),
        finalized_upper: Some(OLD),
        mutated_upper: Some(OLD),
    }
}

fn at_one_day(owners: OwnerFacts, age: AgeFacts<'_>) -> Observation {
    classify(Some(1), Some(utc(NOW)), owners, age)
}

#[test]
fn affirmative_old_candidate_and_exact_elapsed_day_cutoff() {
    assert_eq!(
        at_one_day(qualified(), old_age()),
        Observation::ObservedEligible(utc(OLD))
    );
    let mut age = old_age();
    age.finalized_upper = Some("2026-12-10T13:00:00+01:00");
    assert_eq!(
        at_one_day(qualified(), age),
        Observation::ObservedEligible(utc(CUTOFF))
    );
    age.finalized_upper = Some(RECENT);
    assert_eq!(
        at_one_day(qualified(), age),
        Observation::TooRecent(utc(RECENT))
    );
}

#[test]
fn missing_invalid_or_off_policy_never_admits() {
    for days in [None, Some(0), Some(-1), Some(3651), Some(i64::MAX)] {
        assert_eq!(
            classify(days, Some(utc(NOW)), qualified(), old_age()),
            Observation::Disabled
        );
    }
    assert_eq!(
        classify(Some(3650), Some(utc(NOW)), qualified(), old_age()),
        Observation::TooRecent(utc(OLD))
    );
}

#[test]
fn each_protection_and_unknown_fact_independently_excludes() {
    // A changed snapshot is not a concurrency or owner-admission proof.
    let change: [fn(&mut OwnerFacts, Fact); 11] = [
        |f, v| f.workspace_authority = v,
        |f, v| f.current_creation = v,
        |f, v| f.finalized = v,
        |f, v| f.closed_organization = v,
        |f, v| f.unfavorited = v,
        |f, v| f.unpinned = v,
        |f, v| f.all_relevant_owners_readable = v,
        |f, v| f.no_pending_operation = v,
        |f, v| f.no_unresolved_recovery = v,
        |f, v| f.writers_drained = v,
        |f, v| f.owned_raw_file = v,
    ];
    for set in change {
        let mut facts = qualified();
        set(&mut facts, Fact::Protected);
        assert_eq!(at_one_day(facts, old_age()), Observation::Protected);
        set(&mut facts, Fact::Unavailable);
        assert_eq!(at_one_day(facts, old_age()), Observation::Unavailable);
    }
}

#[test]
fn each_required_timestamp_refuses_absence_malformed_future_and_precreation() {
    let change: [fn(&mut AgeFacts<'static>, Option<&'static str>); 5] = [
        |f, v| f.created = v,
        |f, v| f.activity = v,
        |f, v| f.file_modified = v,
        |f, v| f.finalized_upper = v,
        |f, v| f.mutated_upper = v,
    ];
    for set in change {
        for invalid in [None, Some("not a timestamp"), Some(FUTURE)] {
            let mut age = old_age();
            set(&mut age, invalid);
            assert_eq!(at_one_day(qualified(), age), Observation::Unavailable);
        }
    }
    // Creation itself cannot be used to discard contradictory earlier facts.
    let mut age = old_age();
    age.created = Some(CUTOFF);
    assert_eq!(at_one_day(qualified(), age), Observation::Unavailable);
    for set in change.into_iter().skip(1) {
        let mut age = old_age();
        set(&mut age, Some("2026-10-31T23:59:59Z"));
        assert_eq!(at_one_day(qualified(), age), Observation::Unavailable);
    }
}

#[test]
fn optional_output_and_proven_empty_organization_differ_from_unknown() {
    let mut age = old_age();
    age.output = OptionalOutput::Absent;
    assert_eq!(
        at_one_day(qualified(), age),
        Observation::ObservedEligible(utc(OLD))
    );
    for invalid in ["", "not a timestamp", FUTURE, "2026-10-31T23:59:59Z"] {
        age.output = OptionalOutput::Present(invalid);
        assert_eq!(at_one_day(qualified(), age), Observation::Unavailable);
    }
    age.output = OptionalOutput::Unavailable;
    assert_eq!(at_one_day(qualified(), age), Observation::Unavailable);
    age.output = OptionalOutput::Absent;
    age.organization_changes = None;
    assert_eq!(at_one_day(qualified(), age), Observation::Unavailable);
    for invalid in ["not a timestamp", FUTURE, "2026-10-31T23:59:59Z"] {
        let transitions = [OLD, invalid];
        let age = AgeFacts {
            organization_changes: Some(&transitions),
            ..old_age()
        };
        assert_eq!(at_one_day(qualified(), age), Observation::Unavailable);
    }
}

#[test]
fn upper_bounds_must_cover_relevant_observed_facts() {
    let mut age = old_age();
    age.output = OptionalOutput::Present(CUTOFF);
    assert_eq!(at_one_day(qualified(), age), Observation::Unavailable);
    let mut age = old_age();
    age.file_modified = Some(CUTOFF);
    assert_eq!(at_one_day(qualified(), age), Observation::Unavailable);
}

#[test]
fn all_maximum_inputs_including_restore_and_unfavorite_are_age_anchors() {
    let mut age = old_age();
    age.activity = Some(RECENT);
    assert_eq!(
        at_one_day(qualified(), age),
        Observation::TooRecent(utc(RECENT))
    );
    let mut age = old_age();
    age.finalized_upper = Some(RECENT);
    assert_eq!(
        at_one_day(qualified(), age),
        Observation::TooRecent(utc(RECENT))
    );
    let mut age = old_age();
    age.mutated_upper = Some(RECENT);
    assert_eq!(
        at_one_day(qualified(), age),
        Observation::TooRecent(utc(RECENT))
    );
    // Later mutation and finalization bounds must actually participate in the max.
    let mut age = old_age();
    age.file_modified = Some(RECENT);
    age.mutated_upper = Some(RECENT);
    assert_eq!(
        at_one_day(qualified(), age),
        Observation::TooRecent(utc(RECENT))
    );
    let mut age = old_age();
    age.output = OptionalOutput::Present(RECENT);
    age.finalized_upper = Some(RECENT);
    assert_eq!(
        at_one_day(qualified(), age),
        Observation::TooRecent(utc(RECENT))
    );
    for transitions in [[OLD, RECENT], [RECENT, OLD]] {
        let age = AgeFacts {
            organization_changes: Some(&transitions),
            ..old_age()
        };
        assert_eq!(
            at_one_day(qualified(), age),
            Observation::TooRecent(utc(RECENT))
        );
    }
}

#[test]
fn unqualified_clock_and_unrepresentable_cutoff_never_admit() {
    // None represents already-unqualified time evidence, not a detector for clock jumps.
    assert_eq!(
        classify(Some(1), None, qualified(), old_age()),
        Observation::Unavailable
    );
    assert_eq!(
        classify(
            Some(1),
            Some(DateTime::<Utc>::MIN_UTC),
            qualified(),
            old_age()
        ),
        Observation::Unavailable
    );
    // Do not silently admit a leap-second representation under the fixed 86400s rule.
    let mut age = old_age();
    age.activity = Some("2026-11-02T12:00:60Z");
    assert_eq!(at_one_day(qualified(), age), Observation::Unavailable);
    age.activity = Some("2026-12-10T12:00:00.0000000001Z");
    assert_eq!(at_one_day(qualified(), age), Observation::Unavailable);
    assert_eq!(
        classify(
            Some(1),
            Some(utc("2026-12-11T12:00:60Z")),
            qualified(),
            old_age()
        ),
        Observation::Unavailable
    );
    assert_eq!(
        utc(CUTOFF).checked_add_signed(TimeDelta::days(1)),
        Some(utc(NOW))
    );
}

#[test]
fn maximum_policy_has_the_same_inclusive_precision() {
    let now = utc(NOW);
    let cutoff = now.checked_sub_signed(TimeDelta::days(3650)).unwrap();
    let exact = cutoff.to_rfc3339();
    let newer = (cutoff + TimeDelta::nanoseconds(1)).to_rfc3339();
    let age = AgeFacts {
        created: Some(&exact),
        activity: Some(&exact),
        output: OptionalOutput::Absent,
        file_modified: Some(&exact),
        organization_changes: Some(&[]),
        finalized_upper: Some(&exact),
        mutated_upper: Some(&exact),
    };
    assert_eq!(
        classify(Some(3650), Some(now), qualified(), age),
        Observation::ObservedEligible(cutoff)
    );
    let age = AgeFacts {
        mutated_upper: Some(&newer),
        ..age
    };
    assert_eq!(
        classify(Some(3650), Some(now), qualified(), age),
        Observation::TooRecent(cutoff + TimeDelta::nanoseconds(1))
    );
}

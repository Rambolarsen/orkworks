# OrkLore offline exercise

From the repository root, run the [worked example](../../specs/orklore-local.md#worked-synthetic-case)
and tests with Python 3.9 or newer.

```sh
python3 -B scripts/orklore/simulation.py
python3 -B -m unittest discover -s scripts/orklore
```

The script prints a synthetic preview to standard output. It takes no data
arguments, reads no project history and never submits a report. It runs
independently of OrkWorks. The fictional participant confirms one repository,
adopts scoped instructions on day 35 and previews the comparison on day 70.

The example has 24 first passes among 40 known baseline outcomes and 30
among 40 known follow-up outcomes. Coverage falls from 40/42 to 40/44.
The difference of 15 percentage points illustrates the calculation only.

## How to read the evidence

The adapter in `evidence.py` joins four invented records in producer order.
An admission identifies a logical task across resumes. Its end or active
state is supplied by the fixture. A submission pins the first candidate.
A check reservation references a submission by position. A terminal result
references its reservation the same way. Another run cannot reset attempts.

Each producer supplies its expected record separately from local deliveries.
The adapter reconciles both freezes. A task that never submitted work stays
in the denominator with an unknown outcome. If a recorded failure went
missing in transit, the whole comparison is suppressed. See the
[qualification cases](../../specs/orklore-evidence.md#synthetic-qualification-before-a-live-adapter)
and run them with `python3 -B -m unittest discover -s scripts/orklore -p test_evidence.py`.

## Limits

- The clock advances in simulated hours. Tests interleave single-threaded
  actions to exercise stale work. They do not establish crash safety.
- The fixture supplies the authoritative sequences, task identity and
  adoption boundary. Object identity simulates one grant. These assumptions
  cannot authenticate a real runner or establish live workflow coverage.
- All state disappears on exit, including the simulated prompt decision.
  Revocation invalidates in-memory work. There is no database, retry queue,
  export service or server to erase.
- Before a live pilot, the [research proposal](../../specs/orklore-research.md#conditions-for-a-pilot)
  requires separate approval and evidence for eligibility, capture authority,
  durable consent, recovery, retention and rights handling.

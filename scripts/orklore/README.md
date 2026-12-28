# OrkLore offline exercise

From the repository root, run the [worked example](../../specs/orklore-local.md#worked-synthetic-case)
and tests with Python 3.9 or newer.

```sh
python3 -B scripts/orklore/simulation.py
python3 -B -S -m unittest discover -s scripts/orklore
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
and run them with `python3 -B -S -m unittest discover -s scripts/orklore -p test_evidence.py`.

## Disposable runner and recovery tests

The test suite exercises the [producer proposal](../../specs/orklore-producer.md)
on fixed Python examples. It creates temporary directories, copies an invented
candidate into a read-only snapshot and launches a child interpreter. Only
the fixed test manifest runs. A printed pass earns no credit. If the first
snapshot fails, its accepted submission stays unknown even after a passing retry.

A temporary SQLite database holds a simulated consent decision and one
synthetic count. The tests stop a child process after each enrollment commit
and between withdrawal and deletion. Reopening clears the count and requires
fresh enrollment. Other cases exercise a locked database, restored copies
and two clients sharing one authority. The script above remains in memory.

## Limits

- The runner trusts the fixed code and exit codes. It cannot isolate hostile
  code, authenticate a real runner or establish coverage of ordinary work.
- The tests use serialized actions, simulated hours and an invented owner.
  They exercise logical deletion and process exits. Power loss, native access
  controls, independent app instances and secure erasure remain unverified.
- The driver reconciles both windows together in memory. It does not implement
  per-window deletion, background expiry or a participant rights service.
- No OrkWorks integration or upload is enabled. Before a live pilot, the
  [research proposal](../../specs/orklore-research.md#conditions-for-a-pilot)
  requires separate approval and evidence for eligibility, capture authority,
  durable consent, recovery, retention and rights handling.

## Offline host assertion

Build and test the standalone Rust addition case from the repository root.
These commands use a fresh temporary output directory on macOS. The
OrkLore fixture workflow also runs the tests on Windows.

```sh
out=$(mktemp -d)
rustc --edition 2021 -Dwarnings --test scripts/orklore/test_host_assertion.rs -o "$out/host-tests"
"$out/host-tests"
rustc --edition 2021 --crate-type rlib -Dwarnings --remap-path-prefix="$PWD"=/orklore scripts/orklore/host_assertion.rs -o "$out/libhost_assertion.rlib"
shasum -a 256 scripts/orklore/host_assertion.rs "$out/libhost_assertion.rlib"
```

Run from the physical repository root and keep the output filename as shown.
The path remapping keeps the local checkout name out of the library.

The assertion is a pure function on invented responses. It has no transport,
clock, guest execution or permission to record results. Its tests require
neither guest images nor access to the network. The
[component inventory](../../specs/orklore-qualification.md#offline-component-evidence)
records the byte format, host build and guest sources.

The file `inputs/SHA256SUMS` lists the eight original Ubuntu artifacts.
To check a local copy, keep the upstream filenames and the `unpacked/`
subdirectory. From the directory containing the downloaded artifacts run
`shasum -a 256 -c /absolute/path/to/scripts/orklore/inputs/SHA256SUMS`.
Verify the publisher's two original signed lists separately. This combined
subset does not carry Canonical's signature.

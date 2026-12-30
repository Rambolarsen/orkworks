# OrkLore offline exercise

## Compare reported workflow outcomes

From the repository root with Python 3.9 or newer, run

```sh
python3 -B -S scripts/orklore/observer.py --synthetic
```

This development command compares invented recommendations before and after
a change to repository instructions. It accepts only the flag shown. It
uses the result and review vocabulary from Taskmaster without reading real
packets, starting checks, saving data or contacting a service.

Both groups have three reported passes among six recommendations. The pass
rate among known results rises from 3/5 to 3/3 as coverage drops from 5/6
to 3/6. This illustrates why the rate alone can mislead. A later clean
review follows findings on a different revision of the work. It cannot
prove that a fix occurred. See the [counting rules](../../specs/orklore-research.md#reported-workflow-outcomes).

### Check the desktop example

With the repository's Node version on PATH and Python 3.9 or newer, run

```sh
python3 -B -S scripts/orklore/taskmaster_demo.py --synthetic
```

The development script starts Node to project fixed examples of the desktop
`CompletionPacket` type into the observer's five fields. It assumes upstream
packet validation. The examples have invented fingerprints and no real
session or workspace source. Independent reviews apply only to their own
snapshot. Missing or conflicting evidence prevents credit for a pass.

In a development build open **Settings → Sharing demo → Compare sample
Taskmaster reports**. The page embeds counts checked against this command.
Opening the comparison leaves sharing off and starts no process. The
offline Python test suite also needs Node for this comparison.

## Historical first-attempt experiments

The exercises below remain for reproducibility. Keep their results separate
from the current comparison.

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

## Test task ownership in development

```sh
python3 -B -S scripts/orklore/track.py --synthetic
```

Only this exact flag is accepted. The command repeats the exercise below
with a same-session resume and a handoff to a new synthetic session before
each retry. Each transfer invalidates the previous handle. A dispatched
check stays linked to its original submission. A new task in the same
session gets a separate start, even if it is abandoned before submission.

The aggregate counts should match the uninterrupted exercise. Task handles
stay in memory. This command has no connection to the desktop app, real
workspaces or sharing preferences.

## Measure executed checks locally

Run the fixed [Python verification exercise](../../specs/orklore-producer.md#pilot-decision)
from the repository root.

```sh
python3 -B -S scripts/orklore/measure.py
```

This command takes no arguments. It runs a fixed addition test in disposable
Python processes for 46 invented tasks, including retries, missing submissions
and interrupted checks. Only the first accepted submission counts. The
fixture simulates enrollment, adoption on day 35 and final review on day 70.
It reads no user choices, repository content or session history. It never
sends a report. Temporary files are removed on normal exit.

A successful exercise measures 12 first passes out of 20 known results before
and 15 out of 20 after. Coverage drops from 20/22 to 20/24 starts. The report
also shows what happens if every unknown is a failure or a pass. For the
lowest possible change, give the missing baseline tasks passes and the
missing follow-up tasks failures. Reverse those assignments for the highest.
The resulting range of −1.1 to +24.6 percentage points includes a decline.
These bounds describe missing outcomes only. They do not estimate sampling uncertainty.
The fixture deliberately varies the examples. It cannot measure the effect
of real instructions.

Both windows need at least 20 known results. A missing comparison or refused
admission exits unsuccessfully without printing partial results. The existing
fixture holds invented task details in memory through the final comparison.
Per-window deletion and genuine runner isolation remain unqualified.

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

## One confirmation across clean restarts

Run this separate [ADR 0169](../../docs/adr/0169-orklore-workspace-consent.md)
experiment in a disposable directory from the repository root.

```sh
python3 -B -S scripts/orklore/handoff.py
python3 -B -S -m unittest discover -s scripts/orklore -p 'test_handoff*.py' -v
```

The demo creates its own temporary files. One fictional checkout can recover
one count after a clean close without extending its 24 simulated hours. A
second process must consume the single ready record and check the snapshot,
workspace, study scope, eligibility, coverage and time before using the count.
An interrupted transition without a matching ready record blocks recovery.
A separate SQLite lock orders stop requests against the final decision to
record or reveal a count. Withdrawal sets a stop marker, records denial
and then removes local counts.
If cleanup fails, retry withdrawal before confirming again.

The backup scenario restores only the JSON profile. The tests assume the SQLite record
and stop marker stay current outside that backup. Restoring all files together
can revive an old decision. The experiment cannot provide independent rollback
protection, establish real clock or workspace continuity, or test power loss.
It leaves the existing restart demo and OrkWorks settings unchanged.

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

## Offline controller and guest preparation

The controller exercises the fixed request, a bounded reply and one
monotonic ten-second deadline through completion. It accepts no arguments
and uses in-process synthetic channels. No VM, project or study store is
opened. Build and test it from the repository root.

```sh
out=$(mktemp -d)
rustc --edition 2021 -Dwarnings --test scripts/orklore/offline_controller.rs -o "$out/controller-tests"
"$out/controller-tests"
rustc --edition 2021 -Dwarnings -C opt-level=2 --remap-path-prefix="$PWD"=/orklore scripts/orklore/offline_controller.rs -o "$out/controller"
"$out/controller"
```

A local ad hoc signature can check the integrity of a macOS test build.
It provides no reviewed signer identity. Do not substitute a local build
for the independently signed runner.

### Prepare the two Linux images

Use the eight original files and layout described above. Verify the two
publisher signatures before assembly. The builder checks the corresponding
four digests for each architecture and reads partition 1 of the verified
disk in memory. It never mounts a filesystem or executes a guest binary.
Use a separate Python 3.12 environment with the pinned build dependencies.
The following example uses a fresh directory and leaves the originals alone.

```sh
out=$(mktemp -d)
uv venv --python 3.12 "$out/tools"
uv pip install --python "$out/tools/bin/python" -r scripts/orklore/guest/requirements.txt
for arch in arm64 amd64; do
  "$out/tools/bin/python" -B scripts/orklore/guest/prepare.py "$arch" "$inputs" "$out/$arch"
  cat "$out/$arch/inventory.json"
done
```

Set `inputs` to the local release directory before running these commands.
Each output directory must be new. Treat a failed or incomplete output as
unusable. Each inventory records the architecture, kernel and uncompressed
initramfs digests. Build a second time in fresh directories and compare both
files before review. These are unbooted inputs. The x64 pair still needs a
reviewed Hyper-V boot path. See the [qualification record](../../specs/orklore-qualification.md#offline-controller-and-guest-builds).

## Verify the archived offline build

Use the checker from an independently trusted checkout on the original
`orklore-4162-v2.zip`. It reads one local file, never extracts or runs its
contents and makes no network requests. It rejects repacked ZIPs, including
the earlier build with incorrect loader permissions.

```sh
python3 -I -B -S scripts/orklore/build_inventory.py /path/to/orklore-4162-v2.zip
```

The JSON report distinguishes two outcomes.

- Exit **3** means the ZIP and all 16 pinned components match. Execution
  remains blocked on both targets. The report lists the missing prerequisites
  for each prototype separately from the results a later native run must supply.
- Exit **1** means the file is unavailable, changed or inconsistent. Discard
  the comparison. No target record is returned.

The checker compares the entire ZIP before opening its directory. It ignores
the bundle’s own checksum claims and reads identified components from the
same bounded snapshot. A matching report describes the historical build
and its recorded signing limitations. It cannot verify a current signing
identity or authorize a VM, enrollment or upload. Treat a different build
as new evidence requiring independent review.

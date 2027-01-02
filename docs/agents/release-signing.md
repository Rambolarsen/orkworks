---
type: "Process Guide"
title: "Signed release operations"
description: "Agent guidance for signed release operations."
tags: ["orkworks", "agents"]
---

# Signed release operations

This runbook covers the stable and nightly release workflow in
[`.github/workflows/release.yml](../../.github/workflows/release.yml). It
documents the credentials and native checks required for a credential-backed
release; it does not claim that those external prerequisites are currently
available.

The one-off unsigned `v0.3.0-alpha.1` does not use this workflow, environment or
credentials. See its [approved exception](../../specs/release-pipeline.md#approved-exception-one-off-unsigned-alpha-2026-12-23).

## Processing review deadlines

Preflight and publication jobs check the pinned register. Before manually
publishing a stable draft, run `python3 -B scripts/privacy_review.py --quarterly`
from the exact tagged source. Stop on failure. Follow the
[reassessment procedure](../../privacy/README.md#processing-review-deadlines)
and build from the reviewed commit with a new immutable tag. A passing check
on a newer branch does not clear a stale draft.

## Release contract

The protected `release` environment is used by every signing or release-write
job. A canonical `vMAJOR.MINOR.PATCH` tag starts the stable path; its desktop
package version must match before credentials are exposed. A daily 03:23 UTC
schedule and manual dispatch from `main` start the nightly path. Both paths
freeze the event's source SHA and run Main CI against that commit before
packaging.

The source wiring produces and verifies:

- macOS Apple Silicon Developer ID output: DMG for manual installation and
  ZIP for the updater payload;
- Windows x64 Authenticode-signed NSIS output;
- electron-builder `latest-mac.yml`/`latest.yml` metadata for stable builds or
  isolated `nightly-mac.yml`/`nightly.yml` metadata for nightly builds, plus
  blockmaps;
- packaged app, bundled `orkworksd` sidecar, hook scripts, and knowledge
  resources; and
- `SHA256SUMS.txt` for the distributable files.

The DMG target has update-info generation disabled. It remains a manual
installer and is included in checksums, while `latest-mac.yml` and its blockmap
describe only the ZIP updater payload.

Nightly identity is `<stable-base>-nightly.<UTC-date>.<run-id>.<run-attempt>`.
Each successful nightly uses a unique immutable tag and published prerelease;
the workflow never moves a rolling tag or replaces assets. A complete published
release with the exact source marker, tag target, asset set, GitHub digests,
checksums, and updater metadata is the only successful duplicate. For a release
claiming the current source, duplicate detection downloads the two updater
payloads and verifies their metadata SHA-512 values directly; it does not
download payloads for unrelated historical sources. Drafts and damaged releases
remain diagnostic history. A publication-job rerun resumes one exact matching
draft and uploads only missing assets; a new run attempt can retry under a new
immutable tag.

The platform jobs run packaging, pre-checksum artifact verification, native
signature checks, and the Windows installer smoke test before checksum
generation. They then run the full artifact verifier, which requires the
checksum manifest, before upload. The stable publisher creates a draft release;
the nightly publisher creates or resumes an exact matching draft, validates the
uploaded asset set, and then publishes it. It never replaces a retained asset;
a size or digest mismatch fails closed. Credentialed API and pagination URLs
are repository-scoped; an asset redirect is followed without authorization only
to an HTTPS GitHub-content host. A successful source-only test or packaging run is not
evidence that a release is trusted: the real credential-backed run on the
native runners is still required.

## Provision external signing material

Before adding any value to GitHub, the release operator must have:

1. An active Apple Developer Program membership, the Apple Developer Team ID,
   a Developer ID Application certificate exported as a password-protected
   `.p12`, and an App Store Connect Team Key downloaded as `.p8`. The Team Key
   must have App Manager access, and its key ID and issuer ID must be available
   to the operator.
2. A trusted Authenticode certificate exported as a password-protected
   `.pfx` (or the supported `.p12` form).
3. A Windows publisher value equal to the certificate's exact X.509
   `SimpleName` (the certificate common name used by the workflow's native
   check). Do not use a guessed value or the complete distinguished subject.

Self-signed Windows certificates are local-testing-only. They do not satisfy
the trusted Authenticode or SmartScreen release gate and must not be used for
the protected release environment.

The current workflow supports file-backed signing through base64 `.p12`/`.pfx`
secrets. Managed Windows signing is not wired by this workflow; adopting a
managed-signing service requires separate workflow integration and native
release validation.

## GitHub Environment setup

Create an environment named exactly `release` and configure it before storing
credentials:

- require approval from the release maintainers as environment reviewers;
- restrict deployments to the `main` branch and protected canonical stable
  tags; and
- add a repository ruleset or equivalent tag protection so only authorized
  release actors can create or update matching `v*` tags.

The workflow exposes signing values only to trusted release platform jobs for
canonical stable tags or `main` nightlies. Pull request workflows do not receive
them. Do not put certificates, passwords, API keys, or decoded files in the
repository, workflow source, artifacts, or diagnostic output.

Create these exact environment secrets and variable:

| Name | Type | Value or purpose |
| --- | --- | --- |
| `MAC_CSC_LINK` | Secret | Base64-encoded Developer ID Application `.p12`; mapped to electron-builder `CSC_LINK` on macOS. |
| `MAC_CSC_KEY_PASSWORD` | Secret | Password for the macOS `.p12`. |
| `APPLE_API_KEY` | Secret | Base64-encoded App Store Connect `.p8` content. |
| `APPLE_API_KEY_ID` | Secret | App Store Connect API key ID. |
| `APPLE_API_ISSUER` | Secret | App Store Connect issuer ID. |
| `APPLE_TEAM_ID` | Secret | Apple Developer Team ID. |
| `WIN_CSC_LINK` | Secret | Base64-encoded trusted Authenticode `.pfx`/`.p12`. |
| `WIN_CSC_KEY_PASSWORD` | Secret | Password for the Windows certificate. |
| `WIN_EXPECTED_PUBLISHER` | Environment variable | Exact Windows certificate `SimpleName`; it is verifier input, not a secret. |
| `RELEASE_APP_CLIENT_ID` | Environment variable | Client ID of the private nightly release GitHub App. |
| `RELEASE_APP_PRIVATE_KEY` | Secret | The complete GitHub App private key PEM, including its header and footer. |

Register a private GitHub App owned by `Rambolarsen` with webhooks disabled
and repository permissions **Contents** and **Workflows** set to **Read
and write**. Install it only on `Rambolarsen/orkworks`. Use the app's client
ID and generate a private key for the protected `release` environment above.
Tagging a commit that changes workflow files can require Workflows write access.

Nightly preparation and publication mint their own installation token in the
protected environment and use it only for the release script in that job. The
default workflow token remains read-only on nightly jobs. Missing app credentials
or insufficient installation permissions fail before packaging.
If preparation finds its exact immutable candidate tag already present, it
proves write capability without changing the ref by repeating the create-ref
request: GitHub authorizes the endpoint and returns 422 for the duplicate;
read-only credentials return 403 and fail before native builds begin.
Preparation also reads the complete `tags/v` matching-ref snapshot so a tag
left by a failed pre-publication run still constrains later nightly ordering.

The workflow maps the macOS certificate names to `CSC_LINK` and
`CSC_KEY_PASSWORD` only in the macOS packaging step. Before that step, it maps
the `APPLE_API_KEY` secret to a differently named, non-logged environment
value, decodes the `.p8` under `RUNNER_TEMP`, restricts the file to mode 600,
and exports `APPLE_API_KEY` as the temporary path through `GITHUB_ENV`.
Packaging and an always-run fallback cleanup remove the temporary file. The
workflow maps the Windows certificate names to the corresponding
electron-builder `CSC_*` inputs only in the Windows step, then uses
`WIN_EXPECTED_PUBLISHER` for native and updater-metadata verification.

## Base64 export without printing values

Export each file directly to the clipboard, then paste it into the matching
GitHub Environment secret field. These commands do not write the encoded value
to the terminal or to a repository file:

macOS or another system with the `base64` and `pbcopy` commands:

```bash
base64 < DeveloperIDApplication.p12 | tr -d '\n' | pbcopy
```

Windows PowerShell:

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes((Resolve-Path .\code-signing.pfx))) | Set-Clipboard
```

Repeat the same process for the App Store Connect `.p8`, macOS `.p12`, and
Windows `.pfx`/`.p12`, using the corresponding secret name. Do not use a
command that echoes the value, redirect it into a tracked file, include it in
a report, or print it in CI. Clear the clipboard after saving the secret.

## Rotation

Rotate credentials as one controlled release change:

1. Create and test the replacement certificate or API key while the current
   credential remains valid.
2. Update the relevant protected environment secret without changing the
   secret names. For a Windows certificate rotation, update
   `WIN_EXPECTED_PUBLISHER` in the same change to the replacement certificate's
   exact `SimpleName`.
3. Confirm the `release` environment reviewers and deployment restrictions for
   `main` and stable tags still apply, then run a new release through every
   native gate. Rotate the release app private key on the same controlled
   schedule. Replace `RELEASE_APP_PRIVATE_KEY`, verify a release with the new
   key, then retire the previous key.
4. Revoke or retire the old certificate/API key only after the replacement
   release has passed its native checks. Never record either credential in
   source, logs, screenshots, or reports.

## Verification evidence

The checked-in workflow is the authoritative command sequence. From
`apps/desktop`, the source-level and metadata gates are:

```bash
pnpm verify:release:pre-checksum
pnpm smoke:windows-installer       # Windows release runner only
pnpm checksum:release
pnpm verify:release
```

The workflow runs the pre-checksum command before native verification; that
mode skips only the not-yet-generated `SHA256SUMS.txt`. It runs the Windows
smoke test before checksum generation, then runs the default verifier after
checksum generation and before artifact upload. The default gate requires the
manifest. Its platform-native checks are the evidence that must be present in
a real signed run.

The macOS packaging command builds the sidecar with vendored libgit2 and
OpenSSL so the installed app can run on a Mac without Homebrew libraries.
Check the staged sidecar with `otool -L` when validating a linkage change.

On macOS, for the staged app and the app extracted from the DMG and ZIP, the
workflow runs commands equivalent to:

```bash
codesign --verify --deep --strict --verbose=2 "$APP_PATH"
codesign --verify --deep --strict --verbose=2 "$APP_PATH/Contents/Resources/orkworksd"
spctl --assess --type execute --verbose=4 "$APP_PATH"
xcrun stapler validate "$APP_PATH"
```

It mounts the DMG read-only with `hdiutil attach`, extracts the ZIP with
`ditto -x -k`, checks the contained apps, and detaches the DMG during cleanup.
The expected evidence is a successful check for the staged app, nested
sidecar, mounted-DMG app, and extracted-ZIP app. electron-builder notarizes and
staples the app bundle; the workflow does not claim or validate a staple on the
DMG container.

The Windows x64 packaging script links the MSVC runtime into the Rust
sidecar. Before staging it, the script locates MSVC's `dumpbin` with
`vswhere` and rejects direct imports of Visual C++ Redistributable DLLs.
To repeat the build and import check from the repository root without
creating an installer, run
`node apps/desktop/scripts/package-release.mjs --sidecar-only` on Windows.

For a linkage change, test the staged
`crates/orkworksd/target/release/orkworksd.exe` in a fresh Windows 11 x64
guest without `VCRUNTIME140.dll`. Copy just the executable to an empty
directory and confirm it announces `ORKWORKSD_PORT`. For the installed
app, open an empty workspace and start and close a shell session. The
workspace picker can appear before the sidecar starts. Record the OS
build, executable hash and outcomes separately from signature checks.

On Windows, for the NSIS installer, unpacked app, and bundled sidecar, the
workflow runs:

```powershell
signtool verify /pa /all /v $Path
Get-AuthenticodeSignature -LiteralPath $Path
```

Each `Get-AuthenticodeSignature` result must have status `Valid`. The workflow
reads the signer's X.509 `SimpleName` and requires an exact match with
`WIN_EXPECTED_PUBLISHER`; it also requires `resources/app-update.yml` to have
a one-item `publisherName` array containing that same value. The signed NSIS
installer is then installed and the installed `orkwork.exe`,
`resources/orkworksd.exe`, and hook scripts are checked by the existing smoke
test.

These native commands cannot be meaningfully completed in a checkout without
the trusted certificates, Apple membership/API key, and matching native
runners. Record the workflow run URL and the pass/fail result of each platform
gate without copying secret values into the report.

### macOS erasure checkpoint qualification

This is a proposed qualification procedure for
[#2173](https://github.com/Rambolarsen/orkworks/issues/2173), outside the
current release gate. The [hosted test](https://github.com/Rambolarsen/orkworks/actions/runs/50460676789/job/155699290238)
reported a missing entitlement in the test executable. A successful file
keychain control does not qualify the Data Protection Keychain.

**Current gap.** The package signs `Contents/Resources/orkworksd` as a
standalone binary. The desktop app ID is `ai.orkworks.desktop`. The app
and inherited entitlement files currently request JIT only. The release
checks above verify signatures. They supply no evidence of a sidecar
profile or authorized keychain access group. No release settings should
change until the packaging design is approved.

1. **Identify the caller.** Keep custody in the sidecar under the proposed
   [ADR 0145](../adr/0145-session-erasure-custody.md). Plan a dedicated
   nested app-like bundle for that executable with its own stable bundle
   identifier, Info.plist and `Contents/embedded.provisionprofile`. Run in
   the logged-in user context. Do not move access to Electron, enable
   sharing for every helper or rely on the outer app signature. Apple
   describes the [keychain requirements](https://developer.apple.com/documentation/technotes/tn3137-on-mac-keychains)
   and [bundle structure for a restricted entitlement](https://developer.apple.com/documentation/xcode/signing-a-daemon-with-a-restricted-entitlement).
2. **Provision the exact target.** Register an explicit App ID for the
   approved bundle. The signing operator obtains a matching Developer ID
   provisioning profile and Developer ID Application identity through the
   protected release process. Validate the allowed certificate, team, expiry,
   App ID prefix and bundle ID against the profile. Use its authorized
   `com.apple.application-identifier` as the private default group. Do not
   infer the prefix from the team ID. Require the authorized team identity
   and reject extra shared groups, wildcard claims in the signed executable,
   debug access and inherited Electron entitlements. The profile authorizes
   claims and the executable must actually claim them. See
   [Apple TN3125](https://developer.apple.com/documentation/technotes/tn3125-inside-code-signing-provisioning-profiles)
   and [access group ordering](https://developer.apple.com/documentation/security/sharing-access-to-keychain-items-among-a-collection-of-apps).
3. **Check the shipped identity.** Sign the nested bundle with its own
   entitlements before the outer app. Verify the final signature and
   embedded profile after packaging for the staged app, DMG, ZIP and installed
   upgrade. The following are private diagnostic checks on an approved test
   bundle. Keep profile data, certificates, account identifiers and full
   entitlements out of CI logs and issue comments.

   ```bash
   codesign --verify --strict --verbose=2 "$SIDECAR_BUNDLE"
   codesign --display --entitlements - "$SIDECAR_BUNDLE"
   security cms -D -i "$SIDECAR_BUNDLE/Contents/embedded.provisionprofile" |
     plutil -extract Entitlements xml1 -o - -
   ```

   Inspect the signed claims against the authorized values, including
   permitted expansion of profile wildcards. Printed metadata alone cannot
   establish trust or successful access. Keep the existing app, notarization
   and installation checks. Before a path change, update binary discovery,
   resource copying, signature checks, package assertions, installed smoke
   tests and the [release contract](../../specs/release-pipeline.md) together.
   Never add a fallback to an unqualified loose executable.
4. **Prove the capability.** First use a separately provisioned disposable
   target in an isolated login account. Then test the actual packaged
   identity with synthetic entries using a reviewed test route. Require
   Data Protection Keychain, non-synchronizing access and device-only access
   while unlocked. Verify update, abrupt writer exit, fresh-process reads,
   lock and unlock, denial to a different app identity and account,
   continuity across an authorized upgrade, deletion and verified absence.
   Repeat after a revoked or expired profile and a changed signing identity.
   Record the tested build, platform and outcome codes only. Missing
   entitlement, unexpected access, UI prompts or an untested identity keep
   the capability blocked. Never copy signing material into PR workflows.

Even successful qualification leaves the
[paired rollback problem](../superpowers/specs/2026-12-19-erasure-checkpoint-freshness.md)
open. Keep keychain access and independent freshness as separate gates.

#### Proposed package layout for review

The [December 20 probe](https://github.com/Rambolarsen/orkworks/actions/runs/50623949562/job/156207589582)
again reported a missing entitlement. Keep the current release layout until
the repository owner approves the package change and the signing operator
confirms the identifiers. These are proposed names, with no registration
or access implied. Use Apple's [nested code locations](https://developer.apple.com/library/archive/technotes/tn2206/_index.html)
and the profile checks above.

```text
orkwork.app/Contents/
  Helpers/OrkWorksSidecar.app/Contents/
    Info.plist
    embedded.provisionprofile
    MacOS/orkworksd
  Resources/scripts/
```

Use `CFBundlePackageType=APPL`, `CFBundleExecutable=orkworksd` and
`CFBundleIdentifier=ai.orkworks.desktop.sidecar`. Bind both version fields
to the release build. Start the nested executable directly as the existing
child process. Preserve stdio, process supervision and shutdown. No login
item, elevated service or second launcher is needed. Reserve a different
identifier and private group for the disposable target. Never enroll a
production profile during qualification.

| Signed target | Expected access | Reject the candidate if |
| --- | --- | --- |
| Sidecar | Dedicated hardened runtime signature. Claim `com.apple.application-identifier` as the authorized prefix plus the exact sidecar ID and `com.apple.developer.team-identifier` as the authorized team. Use the implicit private group. | A wildcard remains in the signed ID, the profile does not authorize the signer or claims, or any shared group, debug or JIT claim appears. |
| Electron and helpers | Preserve their separately reviewed entitlements. | Any executable gains access to the sidecar group or can read its synthetic entry. |
| Git inspection worker | No custody access. | A second invocation of the entitled binary is treated as an isolated principal. |

**Worker isolation is an open design decision.** In `crates/orkworksd/src/git.rs`,
`scan` launches `current_exe()`. A mode argument does not change the signed
identity. Inventory every executable mode before granting access. Require
a separately signed worker without the group or another reviewed isolation
design and an observed denial. Test direct execution of the nested binary
outside Desktop too. Signing alone cannot authorize a caller or a deletion.

Apply these acceptance rules to the disposable target before enrollment.

- For an approved certificate renewal, require a valid replacement profile
  authorizing the new signer, unchanged team, App ID prefix, bundle ID and
  private group, and successful access to the original synthetic item.
  If continuity fails, hold the upgrade. Never replace the missing key.
- For an unauthorized signer, changed team, prefix or group, or an expired
  or revoked profile, reject promotion and deny protected operations. Record
  OS launch and item access separately. Do not assume automatic OS denial.
  Unexpected cross-identity access blocks qualification.
- Launch the same executable directly without an authorized test session.
  Require zero enrollment, item reads or writes, workspace access and
  maintenance effects through the protected test route. Confirm a valid
  test session can exercise the route. This checks application authorization
  only. It cannot prove OS isolation between invocations of the same binary
  or replace independent launch enforcement for protected installations.

#### Git scanner isolation proposal and drill

| Available inputs | What to run | Evidence to hand off |
| --- | --- | --- |
| No signed app or private settings | Run the worker checks below, the parent drill on macOS, and the synthetic package and denial tests. | Report local results only. If either private input is missing, mark signed qualification blocked and name the missing input without sharing paths or signing values. |
| Both inputs on a private Mac | Set `TEST_APP` to the disposable signed `.app` path and `PRIVATE_SETTINGS` to a separate JSON file outside the checkout supplied by the signing operator. Run the [read-only package diagnostic](#scanner-package-diagnostic). | Report only the result category. Even `metadata-consistent-only` leaves independent signing review and the signed test outstanding. |
| Independently reviewed signed app | Verify the packaged launch and run the signed Keychain test below before and after upgrade. | Record successful sidecar reads around each explicit worker denial, zero bytes returned to the worker and verified fixture removal. Keep activation blocked until all checks pass. |

##### Local scanner checks

Run `python3 -B scripts/qualification/scanner_package_test.py` and
`python3 -B scripts/qualification/scanner_denial_test.py` from the repository
root to exercise the diagnostic and denial sequence with synthetic inputs.

Propose a separate `Contents/Helpers/OrkWorksGitScanner` executable signed
as `ai.orkworks.desktop.git-scanner` with hardened runtime, no entitlement
to the sidecar group and no recovery or server entry point. Keep the
sidecar responsible for the five-second deadline, termination, reaping,
64 KiB response limit and existing unavailable result. Pass only the scan
mode and working directory. Start with an explicit minimal environment,
closed stdin and no inherited credentials, listener handles or writable
recovery channels. Keep Git context advisory. Never accept worker output
as authority for workspace access or maintenance.

Before activation require the packaged sidecar to launch only the verified
sibling in the same signed app. Reject substituted, linked, missing or
wrongly signed workers. Do not fall back to self-execution or in-process
scanning. Disable the legacy scan entry in the entitled build. Verify
a failed scan leaves the session usable with Git context unavailable.
Check repository discovery still performed in the parent separately.
Splitting the scan does not sandbox all Git operations.

[ADR 0155](../adr/0155-git-scanner.md) selects the split only for
qualification. The normal packaging command and installers remain unchanged.
Use these checks from the repository root.

- Run `python3 -B crates/orkworksd/tests/git_scanner_test.py` to build
  `orkworks-git-scanner` with the `git-scanner-worker` feature. Compare it
  with the ordinary sidecar on synthetic repositories and check argument
  handling.
- On macOS run `python3 -B crates/orkworksd/tests/git_scanner_parent_test.py`.
  The drill uses a dedicated Cargo profile and disposable nested layout.
  It builds the sidecar with `pinned-git-scanner` and passes the scanner's
  SHA-256 hex digest as `ORKWORKS_GIT_SCANNER_SHA256` and the native
  SHA-256 CodeDirectory's 40-character lowercase CDHash as
  `ORKWORKS_GIT_SCANNER_CDHASH` **at build time**. Derive both from the
  same final signed worker for the target architecture. Rebuild the parent
  if either changes. [ADR 0156](../adr/0156-scanner-identity.md) requires
  macOS to validate the suspended child against the second pin before resume.
  The selected sidecar must reject the old mode. A test driver uses the same
  parent code to verify dispatch and unavailable results, including a
  separately pinned synthetic worker for descriptor and timeout checks.
  Never supply that test pin to a release build.

The parent accepts a single-link executable up to 128 MiB and permits at
most four concurrent scans including cleanup. An absent or malformed pin, a mismatched
helper or exhausted validation capacity leaves Git context unavailable.
A late launch must not resume the worker. The local drill tests substitution
with and without restoration of the original path. It does not prove the
release signer, exclude all concurrent changes or demonstrate Keychain denial.
Keep release activation blocked until the signed app excludes replacement
during launch and passes the tests below.

##### Scanner package diagnostic

For a disposable test app with the proposed layout, run the read-only
diagnostic on a private macOS host. Keep the settings file outside the
checkout. Obtain the expected values independently from the signing
operator. Provide only the team, App ID prefix, disposable sidecar bundle
ID and scanner signing identifier. The example uses fictional values.

```json
{"team":"TESTTEAM","prefix":"TESTPREFIX","sidecar":"test.example.sidecar","scanner":"test.example.scanner"}
```

```bash
python3 -I -B scripts/qualification/scanner_package.py "$TEST_APP" < "$PRIVATE_SETTINGS"
```

A nonzero exit blocks this diagnostic. Investigate the indicated category
privately. The tool checks the layout, matching version fields, strict
signatures, native identity metadata, hardened runtime flags, the sidecar
leaf certificate against the decoded profile, expiry and exact claims.
It expects an explicit disposable App ID and an entitlement-free scanner.
It rejects the proposed production sidecar ID. It never launches the inspected
executables. Temporary certificate copies are removed when the check exits.

`metadata-consistent-only` means those comparisons passed on this host.
It cannot establish operator approval, profile trust, certificate revocation
status, notarization, other architectures, access by other helpers or actual
Keychain behavior. Keep the independent signing review and the signed test
below. Never use the diagnostic exit status to authorize release. The privacy
workflow runs only synthetic package tests and receives no signing material.

##### Scanner denial checks

The privacy review job runs the same offline denial rehearsal. Synthetic
actors exercise the exact query options, sidecar reads around each worker
query, continuity of the original value across a simulated upgrade and
verified cleanup. Only an explicit denial with zero bytes satisfies the
simulated challenge. The result is always simulation-only. It supplies no
evidence of signing, process isolation or macOS authorization.

For the signed test, create a unique synthetic item using the provisioned
sidecar. Require a successful read before and after the worker check.
From the separately signed worker identity, query the exact service,
account and explicit sidecar group using the Data Protection Keychain
without UI. Supply no secret to the worker. Require an observed access
denial and zero returned bytes. Treat an unexecuted query, missing item,
locked store, crash or timeout as inconclusive. Verify the test route
cannot ship enabled. Repeat after upgrade and verify fixture removal.
Keep the capability blocked until the packaged launch and denial are proved.

#### Migration and rejection checks

Change the following together in a separately approved package revision.

1. In `apps/desktop/electron-builder.yml`, stage the complete helper under
   `Contents/Helpers` and remove the macOS loose copy and its signing entry.
   Verify that the outer signing pass preserves the inner profile and
   entitlements. Reject duplicates, links escaping the bundle and a helper
   that resolves outside the inspected app.
2. Update `getPackagedSidecarPath` in `electron/paths.ts` under the desktop
   app and both desktop scripts `verifyReleaseArtifact.mjs` and
   `qualifyPackagedPrivacyRecovery.mjs`. Assert the same path in their tests,
   `electronPaths.test.ts` and `packageRelease.test.mjs`. Keep development
   and other platforms unchanged. Test an app path containing spaces.
3. Keep reporter assets at the outer `Contents/Resources/scripts`. The
   sidecar's `resolve_scripts_source_dir` in
   `harness_integration_application.rs` currently checks beside the executable
   then the build tree. For packaged macOS resolve the verified outer
   resources explicitly. Test install and repair without a checkout. Missing
   assets must fail without searching the working directory or build tree.
4. Replace the loose-binary verification in `.github/workflows/release.yml`
   and update the release spec. Check the nested and outer signatures
   independently in each artifact. Exercise the normal launch, reporter
   installation and recovery denial tests on fresh install and upgrade.
   For negative fixtures, omit the profile, substitute the disposable
   identity and leave only the legacy executable. Each must fail the gate.
5. A failed package check stops promotion. Before enrollment the current
   unmodified release remains the baseline. After enrollment, block a
   downgrade that could open protected data without enforcing the
   [independent launch decision](../superpowers/specs/2026-12-19-erasure-checkpoint-freshness.md#decisions-before-launch).
   Preserve the data and authority for restricted recovery.

### Fresh macOS DMG installation smoke

Run this report-only check on a signed Apple Silicon release candidate. The
release job verifies the bundles and runs packaged privacy recovery. The
manual check exercises Finder launch and workspace startup from the installed
app under a fresh user profile.

1. Select the DMG and `SHA256SUMS.txt` from the same source. Use the
   `release-mac-arm64` artifact of the exact release run or the assets of the
   corresponding GitHub Release. Record the run URL, frozen source SHA, and
   artifact or release URL. Note the run attempt or release tag, as applicable.
   Run `shasum -a 256 "$DMG_PATH"` and compare the result with the entry for
   the exact DMG filename in the manifest. Stop if provenance is missing or
   the digest differs.
2. Use a disposable Apple Silicon Mac or macOS account with no previous
   `orkwork` (or legacy `OrkWorks`) installation or state available to that
   account and no running `orkwork` (or `OrkWorks`) or sidecar processes.
   Download through the normal macOS browser
   flow so the downloaded candidate receives quarantine. Keep quarantine and
   Gatekeeper enabled. Mount the DMG in Finder, copy `orkwork.app` into an
   Applications folder, and eject the DMG. Run the macOS commands above
   against that installed app and its bundled sidecar. Stop if any check fails.
3. Open the installed app in Finder. After any standard first-open
   confirmation, allow up to 60 seconds for the workspace picker or main app
   window to appear. Record a Gatekeeper rejection as a failure. If launching
   requires a security override, end the attempt.
4. Open a new empty workspace folder in the app. Within 60 seconds of
   confirming the selection, verify the workspace opens and that the running
   `orkworksd` is a child of the installed app's main process. Find the
   process IDs in Activity Monitor, then use
   `ps -ww -p "$APP_PID,$SIDECAR_PID" -o pid=,ppid=,comm=` to record the
   executable paths and confirm that the sidecar's parent PID is the app's
   PID. The sidecar executable must be
   `Contents/Resources/orkworksd` inside the installed bundle. Record the
   observation before quitting orkwork normally.

Attach a receipt to [the qualification issue](https://github.com/Rambolarsen/orkworks/issues/3357).
Record the observation date, macOS version/build and architecture, clean
profile setup, DMG filename and SHA-256, expected checksum and manifest source,
and the release-run identity from step 1. Record separate outcomes for the
digest match, each native trust check, first launch, workspace load, and
bundled sidecar startup. Include elapsed times for launch and workspace
startup, plus the process evidence with local account names redacted.

Use `passed` only when every gate has supporting evidence. Use `failed` for
an observed rejection, digest mismatch, wrong executable or parent, or a
launch or workspace startup that times out during the attempt. Use
`incomplete` when the candidate, clean environment, or a required observation
is missing. Partial evidence, including a window opening without process
evidence, leaves the result incomplete. Record any optional pilot provider
sign-in separately. This receipt is advisory and leaves the release workflow's
publication gates in effect.

## Nightly dispatch and validation

Scheduled and manual runs share the `nightly-release` concurrency group.
`cancel-in-progress: false` preserves the run holding the group, but GitHub's
default pending-slot behavior can replace an older pending run with a newer
one. A run waiting for protected-environment approval can still hold the group.
A later run rechecks all GitHub Release pages; it exits successfully without
packaging when the frozen SHA already has one fully valid published nightly.
An incomplete release, failed draft, or tag alone does not suppress a retry.
The same publication job resumes its sole exact-tag draft
and uploads only missing assets after checking existing sizes and SHA-256
digests. Failed drafts and immutable attempt tags are retained; operators must
not retarget, overwrite, or delete them as part of a retry.
Publication revalidates its prepared tag target and ignores only that exact tag
in the ordering comparison, so rerunning a failed publication job does not
require deleting or moving the immutable ref.

### Before dispatch: check blocked release attempts

If a nightly is pending, waiting, or cancelled without packaging, inspect the
actual group and run state before attributing a credential or build failure.
These are read-only checks (`RUN_ID` is the exact run identified in the group):

```bash
gh api repos/Rambolarsen/orkworks/actions/concurrency_groups/nightly-release \
  --jq '{group_name, group_members: [.group_members[] | {run_id, status}]}'
gh run view "$RUN_ID" --repo Rambolarsen/orkworks \
  --json headSha,event,status,conclusion,jobs \
  --jq '{headSha,event,status,conclusion,jobs:[.jobs[]|{name,status,conclusion}]}'
gh api "repos/Rambolarsen/orkworks/actions/runs/$RUN_ID/pending_deployments" \
  --jq '[.[] | {environment: .environment.name, wait_timer, current_user_can_approve}]'
```

- A group holder with a waiting `prepare_nightly` job and a pending `release`
  deployment is blocked at the protected-environment gate, not a failed
  preparation command. A later pending run with no jobs may be waiting behind
  that holder. Inspect the holder's run, not just the latest run.
- A cancelled pending run is not proof of an attempted or failed build. The
  group's live membership does not by itself explain a historical cancellation;
  retain the observed status and job evidence. A group lookup can return 404
  when inactive; confirm the current release-run inventory with authorized
  access. An unavailable group or deployment read is an evidence gap, not proof
  that no blocker exists.
- Record the exact run URLs, frozen source SHAs, group membership and waiting
  job/environment. Ask the release owner to decide which immutable candidate
  to continue or retire. `current_user_can_approve` reports capability, not
  approval for this task. Do not approve a stale run simply to drain the queue,
  reject/cancel a run without scoped authorization, relax the protected
  environment, expose credentials, or dispatch again to try to clear a hold.
  Re-read the group and pending deployments after an authorized resolution
  before choosing the next run. Publication and native verification remain
  separate gates.

See GitHub's [concurrency behavior](https://docs.github.com/en/actions/concepts/workflows-and-actions/concurrency),
[concurrency group reads](https://docs.github.com/en/rest/actions/concurrency-groups#get-a-concurrency-group-for-a-repository),
and [pending deployment reads](https://docs.github.com/en/rest/actions/workflow-runs#get-pending-deployments-for-a-workflow-run).

Once the environment policy and credentials are configured, the queue is
resolved, and a new nightly dispatch is authorized, start it only from `main`:

```bash
gh workflow run release.yml --repo Rambolarsen/orkworks --ref main
```

### Successful run evidence

For a successful run, record the workflow and release URLs and verify:

- the prerelease is published rather than draft and its tag resolves to the
  frozen workflow SHA;
- its body contains exactly one
  `<!-- orkworks-nightly-source:<40-character-lowercase-SHA> -->` line;
- the macOS and Windows native signing gates passed;
- the exact expected assets are nonempty and have GitHub SHA-256 digests;
- `SHA256SUMS.txt`, `nightly.yml`, and `nightly-mac.yml` cross-check those
  assets, with no `latest*.yml` asset present; and
- a second dispatch at the unchanged SHA is a successful preparation-only
  no-op that skips Main CI and packaging.

The nightly source wiring is implemented, but issue #510 remains incomplete
until this credential-backed run is recorded. Installed applications do not
check or install the channel yet; that behavior belongs to issue #511.

## Ownership boundary

This runbook covers release signing, notarization, artifact metadata, native
release verification, and daily publication for issues #509 and #510. Issue
#511 owns testing that an
installed older signed build can update to a newer signed build. This document
does not claim that installed-build update testing or runtime updater behavior
is implemented.

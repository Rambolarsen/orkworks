> **DRAFT. Do not publish yet.** Complete every item marked TODO from the
> recorded checks, then delete this block.

# OrkWorks v0.3.0-alpha.1 (unsigned alpha)

An early build for a small group of testers. Download it only from this page.

**This build is unsigned.** Your operating system cannot confirm who published
it. `SHA256SUMS.txt` detects a corrupted download, but someone able to replace an
installer here could replace the checksums too.

## Before you install

- Back up `~/.orkworks` and your OrkWorks app settings before replacing v0.2.0.
- TODO: say whether v0.2.0 can read the data after going back.
- A managed work computer may block the installation. Do not turn off
  Gatekeeper, SmartScreen or antivirus software to get around that.

## Install

- **Apple Silicon Mac.** TODO: add the tested first-launch steps and macOS version.
- **Windows 11 x64.** TODO: add the tested first-launch steps and Windows version.

## Updates

This build does not offer updates. Check the releases page, and install the first
signed build manually.

## What OrkWorks stores and sends

TODO: describe local storage, model requests and the shared-knowledge refresh,
checked against this build. Do not claim GDPR readiness.

## Known upgrade effect

Taskmaster rollup cards now include a model-written proposed change. An unusable
rollups section degrades gracefully while valid individual recommendations still
apply. Upgrading from an earlier rollup prompt changes the rollup evaluation
cache key: each affected workspace may need a one-time re-evaluation on its next
eligible analysis, using the configured Taskmaster provider. Metered providers
may charge for that run; automatic analyses still count against the daily
allowance.

## Report a problem

Open an [issue](https://github.com/Rambolarsen/orkworks/issues). Do not include
private code, prompts or credentials.

Built from commit {{SOURCE_SHA}}.

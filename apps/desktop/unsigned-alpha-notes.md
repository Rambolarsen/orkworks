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

OrkWorks has no account and sends no usage analytics. It keeps its records on
your computer, but some features and your coding tools use the internet.

**Stored on your computer**

- Session details, events, recent terminal output, attached images, observations,
  recommendations and reports are in `~/.orkworks`. Terminal output is saved by
  default and can contain passwords or other people's information.
- App settings are in `~/Library/Application Support/OrkWorks` on macOS and
  `%APPDATA%\OrkWorks` on Windows.
- By default, inactive sessions are archived after 7 days and deleted 30 days
  after that. Favorites are kept. **This also applies to sessions from v0.2.0**,
  which did not delete by age by default. Change or turn off both timers in
  **Settings → Session retention**.
- Deleting a session does not remove your coding tool's own history, Git history
  or backups.

**Sent over the internet**

- **Coding tools.** Tools you start use their own accounts and services, and
  handle your prompts and files under their own terms. Refreshing usage in
  Settings also asks supported tools for your remaining allowance.
- **Peon and Taskmaster analysis.** These send nothing to a model until you choose
  one and approve its use for the workspace. Peon can then send recent terminal
  output and **the instructions you type**, to work out status, summaries and
  titles. Taskmaster can send observations and selected
  repository content. Review or revoke this in **Settings → Model providers →
  Workspace permissions**. Revoking cannot recall what was already sent.
- **Shared knowledge.** This is **on by default**, even without a model. OrkWorks
  checks GitHub Pages when a check is due at startup and every six hours while
  running. GitHub receives your IP address, but no workspace content. To stop it, clear
  **Update shared knowledge automatically** in **Settings → Recommendations** and
  choose **Save recommendation settings**.
- **Verified tool updates (Mac only).** If you choose verified updates for Codex or
  Claude Code permissions, OrkWorks fetches a signed release list from GitHub.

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

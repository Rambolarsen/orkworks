# Who receives OrkWorks data?

Public evidence reviewed 2026-12-14 against [source d821ab0e](https://github.com/Rambolarsen/orkworks/tree/d821ab0e).
Scope covers the [processing register](processing-register.json) for the
local-first desktop, public distribution and support. This review identifies
potential recipients. No account settings, signed contracts, live payloads
or packaged builds were verified. **No vendor is approved by this assessment.**

Track each route in the [vendor register](vendor-reviews.json). Follow
the [review procedure](README.md#vendor-and-subprocessor-reviews) when
a supplier changes its terms, locations or onward recipients.

## Decide who must act

- **Project operator** — account for site hosting, distribution, automatic
  knowledge delivery and support. Confirm the entity, private contact,
  purposes and lawful bases under [#2177](https://github.com/Rambolarsen/orkworks/issues/2177).
- **Workspace operator** — identify who selects and contracts with each tool,
  service and model. A customer using its own account may have a direct
  relationship with that supplier. Assess a managed OrkWorks service separately
  before offering one. A workspace grant records dispatch permission only.
- **Contract owner** — determine who decides each purpose and essential
  means, who processes under instructions and whether any party uses data
  independently. Check joint decisions separately. A service can occupy
  different roles for inference, account security and improvement.
  See [EDPB role guidance](https://www.edpb.europa.eu/sme/learn-the-basics/data-controller-or-data-processor_en)
  and [GDPR Articles 6, 26, 28, 35 and Chapter V](https://eur-lex.europa.eu/eli/reg/2016/679/oj/eng).

## Project services

| Activity | Public finding | Evidence still needed |
| --- | --- | --- |
| `site`, `knowledge` | [GitHub Pages](https://docs.github.com/en/pages/getting-started-with-github-pages/what-is-github-pages#data-collection) logs visitor IPs for security even without sign-in. The [desktop feed](../apps/desktop/electron/main.ts) contacts Pages for [signed knowledge](../specs/taskmaster-knowledge.md). Automatic refresh can run with inference off. | Separate a browser visit from a background request in the notice. Verify headers, destinations, disabled state, hosting log lifetime and rights contact. |
| `codex-catalog` | Opt-in [verified Codex checks](../docs/adr/0142-signed-codex-catalog.md) request a fixed signed list from raw.githubusercontent.com. The host sees IP and request metadata. | Verify request contents and cache behavior independently of the app release feed. Confirm hosting retention and transfer arrangements. |
| `claude-catalog` | Opt-in [verified Claude Code checks](../docs/adr/0151-claude-catalog.md) request a fixed signed list from raw.githubusercontent.com. The host sees IP and request metadata. | Verify request contents and cache behavior independently of the app release feed. Confirm hosting retention and transfer arrangements. |
| `updates`, site downloads | [Manual update checks](../docs/user/updates.md) and [release downloads](../apps/desktop/electron/electronUpdateEngine.ts) use GitHub Releases. The [privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement) describes request information and international processing including the US. | Trace redirects and final delivery hosts on both platforms. Confirm actual log retention and transfer arrangements separately from Pages and local update caches. |
| `issues` | A public report can expose account identity, logs or other people's data to readers and independent copies. | Use synthetic reports. Route accidental disclosures to restricted handling and verify redaction and downstream copies. Closing an issue does not erase it. |
| `requests` | The [rights procedure](../docs/user/privacy-requests.md) calls for restricted records. The channel and supplier remain unconfirmed. | Identify and assess the actual mailbox or case service, access list, retention, deletion and secure delivery before directing anyone there. |

GitHub describes independent controller purposes and contract-dependent
processing in its [customer DPA](https://github.com/customer-terms/github-data-protection-agreement).
Confirm the project account and covered services before relying on that DPA.
Compare the [subprocessor list](https://docs.github.com/en/site-policy/privacy-policies/github-subprocessors)
with the actual products. Public access to Issues is a separate disclosure.

## Workspace tools and inference

The [source catalog](../crates/orkworksd/resources/harnesses-v2.json) and
[registry](../crates/orkworksd/src/harness/registry.rs) distinguish the five
active coding-tool integrations below from retired Gemini CLI, retired Aider and the generic
shell. Check custom launch overrides independently.

- `native-tools` can hand instructions, images and workspace access to the
  selected tool. Identify the tool's own transcripts, caches and account services.
  [OpenCode exact resume](../crates/orkworksd/src/opencode_session_store.rs)
  runs a separate path lookup with limited launch and path settings. The
  sidecar checks the saved ID locally in the returned database. The path
  command receives no conversation ID argument. Check custom wrappers for
  consistent database selection between this lookup and interactive launch.
- `peon` can submit terminal and title context. Built-in CLI definitions
  include Codex, Claude Code, OpenCode and Copilot. Also assess direct
  Ollama and custom routes. Check the [effective transport](../crates/orkworksd/src/privacy_authority/peon_route.rs).
- `taskmaster` uses [read-only Brain analysis](../specs/gdpr-provider-controls.md#dispatch-admission)
  via Codex or Claude Code. Repository facts and permitted content can reach
  the model. Exclude historical Ollama evaluation fixtures from live Brain claims.

| Tool or route | Public evidence | Deployment decision |
| --- | --- | --- |
| OpenAI Codex | [ChatGPT sign-in](https://help.openai.com/en/articles/11369540-using-codex-with-your-chatgpt-plan) ties individual training use to settings. Business offerings exclude training by default. [API controls](https://developers.openai.com/api/docs/guides/your-data/) distinguish abuse logs, normally up to 30 days with exceptions, from endpoint-specific state. | Identify login, workspace, endpoint and model. Check sharing, cloud tasks, connected tools, storage and any special retention enrollment. Never apply an API limit to all ChatGPT sessions. |
| Anthropic Claude Code | [Data usage](https://code.claude.com/docs/en/data-usage) describes consumer retention of five years with improvement enabled and 30 days without it. Standard commercial retention is 30 days. Commercial training requires separate participation. | Confirm account settings, feedback submissions, exceptions, any negotiated retention and whether a third-party platform handles requests. Verify local transcripts separately. |
| GitHub Copilot CLI | [Plan rules](https://docs.github.com/en/copilot/get-started/whats-changing-with-copilot-in-the-cloud) distinguish individual training controls from Business and Enterprise protections. [Model hosting](https://docs.github.com/en/copilot/reference/ai-models/model-hosting) varies by model and feature. | Record the enabled model, actual host, organization policy and cloud features. Verify exceptions before claiming zero retention. A direct OpenAI or Anthropic agreement does not establish Copilot terms. |
| Google Antigravity CLI | [Google terms](https://antigravity.google/terms/) describe interaction storage, improvement use and possible human access, with different treatment for managed plans. | Confirm the applicable personal or administrator agreement, preferences, remote agents and deletion route. Exclude confidential inputs from unverified review or improvement paths. |
| OpenCode | [Provider selection](https://opencode.ai/docs/providers/) determines the model route. [Standalone server isolation](../docs/agents/harness-integration-contracts.md#opencode-server-isolation) concerns local process boundaries. | Verify the provider, gateway, plugins, sharing and server logs. Record each onward recipient and its terms. |
| Ollama | [Ollama](https://docs.ollama.com/faq) distinguishes local inference from cloud processing. It reports no cloud prompt or response logging or training, while retaining some usage metadata. | Only classify inference as device-only after confirming the server, model execution, cloud settings and outbound trace. A loopback URL alone cannot exclude onward transfer. Assess self-hosted remote operators separately. |
| Custom CLI, gateway or shell command | The executable and configuration determine recipients. No generic terms apply. | Identify wrappers, fallback routes, temporary files and downstream hosts. Leave unresolved destinations outside the verified scope. |

## Discovery and installation in current source

These observations use [source ed7d5f4e](https://github.com/Rambolarsen/orkworks/tree/ed7d5f4e).
A process receiving a command or environment can use its own services.
Verify onward traffic, account terms, region, logs and deletion per deployment.
Never publish login identifiers, environment values or captured banners.

### Provider verification and model lists

- **provider-check** — After settings restoration, Electron can
  [verify a saved Peon selection](../apps/desktop/electron/peonSelectionTransaction.ts)
  before applying it. Only the subsequent Apply test is skipped. For CLI
  providers, [verification](../crates/orkworksd/src/providers.rs) can invoke
  the provider with a [synthetic prompt](../crates/orkworksd/src/peon.rs)
  built from an empty terminal excerpt and then list models. For Ollama,
  verification requests `GET /api/tags` at the configured origin, which can
  be remote. The server can observe address and timing information.
  These setup calls are separate from [workspace inference permissions](../specs/gdpr-provider-controls.md).
- **session-catalog** — [New Session](../apps/desktop/src/components/NewSessionDialog.tsx)
  requests model options for the selected tool. Static lists stay local.
  On a cache miss, a dynamic list can involve Codex app-server `model/list`,
  OpenCode `models`, Antigravity `models` (falling back to the local static
  list on failure), or a configured command. Review wrappers and account
  access. [Electron](../apps/desktop/electron/main.ts) keeps separate maps for
  session models and Peon options. Clearing one does not establish erasure
  of the other or of any provider records.

### Tool and image checks

- **tool-discovery** — [Workspace notices](../apps/desktop/src/components/WorkspaceHookNotice.tsx)
  check active integration groups with Settings closed, including on focus.
  An outstanding notice or failed check can schedule another check after
  15 seconds. Settings and New Session also check profiles. Path and
  registration inspection can be followed by a [version probe](../crates/orkworksd/src/harness/detect.rs)
  for profiles with minimum versions, including built-in Codex and OpenCode.
  Startup report preparation can also probe eligible commands.
  The [cache](../crates/orkworksd/src/harness/probe_cache.rs) keys entries
  by profile, command and executable path. Current source parses combined
  standard output and error text before insertion and stores an optional
  numeric version. A completed probe, even with unparseable text, has a
  30-second reuse window. A missing result has a 5-second window.
  Reuse deadlines trigger pruning on later accesses.
  An idle cache can still hold expired entries.
- **image-probe** — Opening New Session requests [image capabilities](../crates/orkworksd/src/image_context.rs)
  even without an attachment. The full query checks configured profiles
  independently of the active tool list. Eligible routes include Codex and
  Antigravity on Windows x64 and macOS arm64, plus Claude Code and OpenCode
  on macOS arm64. Version and help probes return capability information.
  The live-only query skips those probes.

Current source restricts [common version and image probes](../crates/orkworksd/src/harness/detect.rs),
[Codex isolation help](../crates/orkworksd/src/runtime/codex_launch.rs) and
[Unix native Codex version, help and app-server help checks](../crates/orkworksd/src/runtime/codex_native/launch.rs)
to [listed environment variables](../docs/superpowers/specs/2026-11-07-probe-process-ownership-design.md#common-detection-environment).
Launch, profile, temporary directory and locale settings can identify the
device user. A failed check never retries with the full environment. Tools
can still use files and account services available to the user. Assess
provider, quota, native launch and APM commands separately.

### Skills and APM

- **skill-scan** — [Skills settings](../apps/desktop/src/components/SkillsSettings.tsx)
  loads [local inventory](../apps/desktop/electron/skillInventory.ts) on
  mount, workspace changes and refresh. Inspect personal roots as well as
  the workspace. Electron keeps the last inventory in memory.
- **apm-check** — The [APM adapter](../apps/desktop/electron/skillInstall.ts)
  can run `--version` and `install --help` using the saved path or PATH
  lookup before installation is requested and again during preview. Electron
  passes only [approved launch, profile, temporary directory and locale
  settings](../specs/workspace-skills.md). Failure never widens the environment.
  APM can still read profile files and access the network.
- **apm-preview** — An eligible local preview passes the source path to
  `install --dry-run` in temporary staging, which can contain a manifest.
  Dry runs and confirmed installs share the [operation allowlist](../apps/desktop/electron/skillInstall.ts).
  Both can receive Git credentials, host restrictions, SSH agent and prompt
  settings, APM and Git configuration, proxy settings and certificate paths
  in addition to probe settings. Cancellation occurs after the dry run.
  The [installer tests](../apps/desktop/tests/skillInstall.test.ts) check
  both scopes and exclude unrelated secrets. The full environment still
  contributes to a local fingerprint for detecting changes during review.
  Verify cleanup after interruption. Review expiry limits reuse. It does
  not guarantee that paths or expired reviews have left process memory.
- **apm-install** — After confirmation and revalidation, APM runs as the
  device user. Review the selected destination, shared skills, locks and
  partial changes. The desktop preview rejects remote sources and Windows
  installation. Check independent APM caches and downstream services
  separately. The pending `apm-cli` scope identifies the executable.
  No external APM service or legal role has been established.

For packaged qualification, use synthetic profiles and a controlled
endpoint. Compare first run and saved-selection restore, empty New Session
and live-only checks, and browsing versus preview and confirmed install.
Record destinations, child arguments, cache lifetime and residual files
on fresh installs and upgrades of each supported platform.

## Account usage in current source

[Settings Usage](../apps/desktop/src/components/CodingToolUsage.tsx) requests
readings on Refresh. The [sidecar](../crates/orkworksd/src/http/quota_handlers.rs)
checks the workspace and enabled tool configuration before returning readings.
Closing the panel clears its display. The two activities below have different
triggers and storage lifetimes.

### Installed CLI queries (`quota-probe`)

The [quota adapters](../docs/agents/harness-integration-contracts.md#coding-tool-account-quota)
run in temporary working directories. The local client receives normalized
windows and observation times. Raw responses and account identifiers are
used during the exchange and excluded from the Settings response.

| Native scope | Exchange with the installed command |
| --- | --- |
| `native-codex` | Compare account and session scope before and after reading rate limits. Require the matching billing account. The requests disable token and workspace metadata refresh. |
| `native-copilot-cli` | Compare the single GitHub account before and after requesting quota by ID. If account listing reports method unavailable, request quota with the existing sign-in and no explicit ID. |
| `native-antigravity` | Run `agy usage --json` and read group names, remaining fractions, durations and reset times. |

Check each CLI's actual service calls, caches, temporary files, regions and
retention separately for each deployment. Source and synthetic tests cover
the local exchange only. Packaged fresh installs and upgrades on Windows
and macOS still need tracing.

### Local Claude Code report (`claude-quota`)

During active turns an installed OrkWorks status line filters the input
locally. The session route and report credential accompany the five-hour
and seven-day percentages and optional reset values. The sidecar validates
the report and keeps one workspace-scoped snapshot in process memory and
privately on disk (`~/.orkworks/workspaces/<hash>/claude-quota.json`) bound
to a SHA-256 digest of the configured Claude Code launch command (without
storing the raw path, account identifiers, prompts, or session IDs). Refresh
reads unexpired windows from this snapshot for the matching workspace and
configured command (built-in `claude` or an absolute executable path
override) without a new call to Claude, and removes the persisted file once
all reported windows have expired. Changing workspaces or the configured
command limits visibility. The coding tool's own account processing remains
under `native-tools`.

## Act on vendor notices immediately

Quarterly review can miss contractual windows. These examples apply only
where the linked version governs the account. Assign a monitored notice
address and backup owner, verify subscription and record each deadline
from the governing agreement when the notice arrives.

| Published terms | Action for the contract owner |
| --- | --- |
| [GitHub DPA §9](https://github.com/customer-terms/github-data-protection-agreement) | Check the 30-day advance notice before access. Affected subscription termination requires written notice before the period ends. Check bundle impact. |
| [OpenAI DPA §2.9](https://openai.com/policies/data-processing-addendum/) and [supplier list](https://openai.com/policies/sub-processor-list/) | Review the affected service and processing locations. The published objection period is 30 days from receiving notice. |
| [Anthropic DPA §C and Schedule 4](https://www.anthropic.com/legal/data-processing-addendum) | Assess reasonable privacy or security concerns immediately. The published written objection window is 15 days from the notice date. |
| Other routes | Obtain the applicable terms and notice method before relying on any response period. |

## Close a deployment review

Keep one restricted decision per purpose, account type, model and recipient
chain. Record the following before claiming coverage under [#2172](https://github.com/Rambolarsen/orkworks/issues/2172).

1. Record the accountable owner, legal entities, service tier, agreement
   version, roles, lawful basis where applicable and risk assessment.
   Confirm binding processor terms, onward authorization and notice rights
   where required.
2. Verify storage and remote access countries, onward recipients, applicable
   adequacy or transfer safeguards, assessments and supplementary measures.
   Capture security, audit, incident assistance and rights obligations.
3. Match a synthetic fresh install and upgrade trace to the exact build and
   configuration. Check enabled, disabled, revoked and failure paths.
   Verify provider and local retention, access, return or deletion, backups
   and exit arrangements. Local Forget cannot verify a vendor deletion.
4. Record scope, decision, exclusions, evidence reference and next review.
   Reopen on changed purposes, settings, model hosts, terms or subprocessors.
   Escalate unresolved changes before their effective date. Keep the affected
   use outside approval until resolved. Publish only the sanitized outcome.

---
name: troubleshooting-github-connectivity
description: Use before GitHub issue, pull-request, or remote API work to select an authorized access path, and when GitHub CLI (`gh`) requests fail due to connectivity or transport problems, especially with stale output, invalid-token messages, or when other sessions can reach GitHub.
---

# Troubleshooting GitHub CLI API Connectivity

Distinguish cached output, reachability, authentication, and permissions before changing credentials; cached results and `gh auth status` alone prove neither reachability nor token validity.

## Before the first GitHub request

Choose the access path based on the requested operation and actual reachability. Use `gh` when shell networking works and its credentials are authorized for that action. When shell networking is blocked or `gh` is unavailable, use a configured GitHub connector only for operations it authorizes. Use the first useful read-only request to the exact target as the access check; do not add a separate probe before it. Reuse a successful request in this session for the same execution environment, host, identity, target, and access path; a successful read establishes access only for that identity, host, and resource, not write permission. A sandbox or shell network block is not an authentication or permission failure. A blocked or failed connection (such as a socket-access error or unreachable host) leaves remote state unknown — never infer that a remote issue, branch, commit, or pull request is absent, and report the specific unavailable remote state explicitly without changing network configuration or access policy. Historical use of another application capability (such as a GitHub app or connector in an earlier step or session) does not establish current availability or authorization for this target and operation. For mutations, choose a path known to be authorized for that action when possible. If a write is denied, stop using that path; use another only when it is independently known to be authorized, never to evade the denial.

This preflight is only a path-selection and target-access check. Use the supplied tool inventory or an existing successful invocation to establish tool availability; no separate `command -v`, version, or `gh auth status` check is needed. Recheck the affected capability after a relevant failure or a change in environment, sandbox/network policy, tool configuration, credentials/identity, or target. App-startup checks and other sessions do not establish this session's access. Do not run failure diagnostics when the selected path can already read the requested target.

When active instructions require a wrapper, use it for every probe; here that is `rtk proxy <command>`. It bypasses RTK output handling, not network restrictions. If required RTK is missing, report it rather than using an unwrapped fallback. Use direct commands only when no wrapper is required.

## Diagnose in order

1. **Check freshness.** RTK may show cached output beside a failed live request. Rerun via the required raw-command path and read its exit status and error.
2. **Identify the target host.** For `gh api`, `--hostname`/`GH_HOST` select the API host (default `github.com`); `GH_REPO` supplies endpoint placeholders only, even with `[HOST/]OWNER/REPO` ([manual](https://cli.github.com/manual/gh_api)). For other commands, check `--help` and local repo rules. `gh --hostname` takes a hostname, not a URL. Host / curl API base pairs: GitHub.com `github.com` / `https://api.github.com`; Enterprise Cloud `SUBDOMAIN.ghe.com` / `https://api.SUBDOMAIN.ghe.com` ([GitHub docs](https://docs.github.com/en/enterprise-cloud@latest/admin/data-residency/about-github-enterprise-cloud-with-data-residency)); GHES `HOSTNAME` / `https://HOSTNAME/api/v3` ([REST guidance](https://docs.github.com/en/enterprise-server@3.22/rest/using-the-rest-api/getting-started-with-the-rest-api)).
3. **Check the failing transport.** REST probes do not test Git clone/checkout transport. Inspect `git_protocol` or URL scheme, then test the credential-free target with `git -c credential.interactive=false ls-remote <URL>`. HTTPS uses the configured helper; disable helper prompts or report it unavailable. For SSH inspect the effective `core.sshCommand`/`GIT_SSH_COMMAND`, agent/key, and host/port; preserve SSH settings and use `BatchMode=yes` and `ConnectTimeout=5` (or client equivalents). Never expose embedded tokens ([Git credential settings](https://git-scm.com/docs/git-config#Documentation/git-config.txt-credentialinteractive)). For `gh release download`, the asset request may redirect to a separate host; inspect its `Location` and test that host too. A successful API probe does not test asset delivery ([CLI manual](https://cli.github.com/manual/gh_release_download), [asset API](https://docs.github.com/en/rest/releases/assets#get-a-release-asset)).

   For API requests, probe the selected host's `/meta` endpoint without credentials. Replace the sample URL and prefix the wrapper required by the runtime.

   ```bash
   curl --connect-timeout 5 --max-time 10 -sS -D - -o /dev/null -w 'status=%{http_code} error=%{errormsg}\n' https://api.github.com/meta
   ```

   ```powershell
   curl.exe --connect-timeout 5 --max-time 10 -sS -D - -o NUL -w "status=%{http_code} error=%{errormsg}" https://api.github.com/meta
   ```

   Target `/meta`: `https://api.github.com/meta`, `https://api.SUBDOMAIN.ghe.com/meta`, or `https://HOSTNAME/api/v3/meta`. DNS/connection failure means this command environment cannot reach the target; `gh auth status` remains inconclusive until it can.
4. **Verify authentication after reachability.** For a user token, run `gh api user --jq .login` through the required wrapper (`--hostname <host>` if needed). A login confirms this invocation. For Actions `GITHUB_TOKEN` or another installation token, `/user` may be unsupported; verify with the same safe repository endpoint the token needs. On error, inspect selected host/account/config (`GH_CONFIG_DIR`, `GH_HOST`) and token-variable presence, never values. `GH_TOKEN`/`GITHUB_TOKEN` apply to GitHub.com and `*.ghe.com`; GHES also supports `GH_ENTERPRISE_TOKEN`/`GITHUB_ENTERPRISE_TOKEN` ([environment docs](https://cli.github.com/manual/gh_help_environment), [Actions tokens](https://docs.github.com/en/actions/security-for-github-actions/security-guides/automatic-token-authentication)).
5. **Separate permission errors from rate limits.** `403` can mean missing permission or a limit; `429` can indicate rate limiting. Inspect the original safe request with the same host and authentication: for API calls, `gh api --include <same-endpoint> --hostname <host>` shows status, headers, and error body. Check `x-ratelimit-resource`, `x-ratelimit-remaining`, and `retry-after`; inspect the body locally if needed, without logging or sharing it. Do not replace the failing endpoint with an unrelated one, use unauthenticated `curl` to infer an authenticated token's quota, or use `gh api --verbose` (prints the full request). For non-API commands, inspect that command's response/context ([rate-limit guidance](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api#exceeding-the-rate-limit)).
6. **Use an authorized network-enabled path if isolated.** Retry the minimal read-only request and report which environment failed and which succeeded.

## When a PR file lookup returns 404

Confirm the PR's base and head repository, commit SHA, and exact file path.
Use the path and revision that match the side of the change you are reviewing.
For a rename, use the old path on the base and the new path on the head.
Read the intended revision explicitly because the Contents API defaults to
the repository's default branch. Set `repo` to `OWNER/REPO`, `file` to the
URL-encoded repository path, and `revision` to that side's commit SHA.

```bash
gh api --method GET "repos/$repo/contents/$file" -f ref="$revision" --jq '{path,type}'
```

Check the changed-file list to see whether the file was added, moved or
removed at that revision. GitHub also [returns 404 for some private resources
when access is missing](https://docs.github.com/en/rest/using-the-rest-api/troubleshooting-the-rest-api#404-not-found-for-an-existing-resource).
If the lookup remains unresolved, record the file as unavailable at that
repository, path and SHA. State which part of the review lacks evidence.

### When the raw file host is blocked

If the metadata lookup confirmed a file and the authenticated Contents API is
authorized for that repository, request the bytes there using the same path
and commit. Keep the request on the Contents API host by asking for its
[raw media type](https://docs.github.com/en/rest/repos/contents#get-repository-content).

```bash
gh api --method GET -H 'Accept: application/vnd.github.raw+json' \
  "repos/$repo/contents/$file" -f ref="$revision"
```

If the bytes are still unavailable through the authorized API, record the
file and commit as an evidence gap in the review.

## Actions job log downloads blocked by a storage host

If `gh run view --log` or `--log-failed` is denied at a redirected storage
host but the repository's Actions and Checks API is reachable, do not retry
that storage host or change credentials. Follow the exact-job evidence helper
and evidence-gap rules in [When an Actions log download is blocked](../../docs/agents/development-workflow.md#when-an-actions-log-download-is-blocked).
The helper retrieves check evidence, not log contents; a successful job can
still have unavailable diagnostic output. `gh run view --log` can itself use a
previously downloaded run-log archive, even when invoked through `rtk proxy`.
A successful historical log read is evidence for that job, not proof that a
different job's storage host is reachable. Do not clear the CLI cache or retry
a denied download solely to probe reachability.

## Auxiliary requests blocked during PR monitoring

Retain the exact failed command, denied hostname and error. An auxiliary-host
denial (for example, one naming `cafe.github.com`) does not establish that the
repository API, authentication or all GitHub access failed. Do not infer which
feature used that host when the command is missing from the evidence.
GitHub CLI 2.106.1 added an event-subscription eligibility request before
printing some agent-facing hints on ordinary PR/run/API commands
([upstream change](https://github.com/cli/cli/pull/15223)). This is one reason
a read may make an auxiliary request; it does not identify the cause of every
historical `cafe.github.com` denial or justify changing the allowlist.

If PR/check snapshots still work through the verified authorized path, continue
with them. Set `task_repo` and `task_pr` to the exact repository and PR:

```bash
gh pr view "$task_pr" --repo "$task_repo" --json state,headRefOid,mergeStateStatus
gh pr checks "$task_pr" --repo "$task_repo"
```

Apply the runtime's required wrapper. These are snapshots: retain the complete
[comment inventory, head recheck and continuation contract](../babysitting-pull-requests/SKILL.md).
Use them within the existing active polling or scheduled continuation budget;
a successful snapshot does not establish background monitoring.

A CLI hint to use `gh event listen` is not proof that its subscription transport
is available here. Its current help describes subscriptions lasting up to 24
hours with an account limit, so do not create subscriptions solely as a network
probe or repeat subscription attempts after a transport denial. Check the
installed command's help when selecting it for an actual wait. Exit 8 means
pending checks for `gh pr checks`, but a timeout without an event for
`gh event listen`; neither means all checks passed or proves a network failure.
Similarly, a preview capability warning (for example, `"Event subscriptions are
in preview and may not be enabled for your account."`) establishes neither
actual subscription availability or failure, nor a failed GitHub operation, nor
any pull request outcome. Judge the command by its actual exit status, observed
events, and independently verified remote state, and do not recommend enabling
preview features or changing account or network settings based solely on the
warning.
If snapshot reads also fail, use the ordered diagnostics and, where available,
the independently authorized connector path below. Do not change credentials,
accounts or allowlists to bypass a denial.

### Preserve partial status evidence through a connector

Inspect the connected GitHub tool descriptions for the exact authorized
read operations. Do not assume the shell CLI and a connector share an identity,
permissions, pagination or returned fields. For the selected repository and
numeric PR:

1. Read PR metadata (for example, `get_pr_info`), recording the head SHA, base
   ref, state and draft status. Resolve the head repository explicitly for a
   cross-repository PR; do not guess where checks ran.
2. When provided, list Actions runs for that exact head SHA and PR event
   (`fetch_commit_workflow_runs`), then read jobs for each identified run
   (`fetch_workflow_run_jobs`). Record run/job IDs, attempt if supplied,
   status and conclusion. A first-page or latest-attempt-only tool provides
   only that bounded evidence; absent jobs are unknown, not passed.
3. A legacy combined commit-status read (`get_commit_combined_status`) is not
   a Checks API inventory. On PR #2927, the connected tool returned no legacy
   statuses even though Actions workflow jobs reported Desktop/Rust success.
   Do not infer no CI or successful required checks from an empty status list.
4. Re-read PR metadata after the evidence reads; discard the snapshot if the
   head SHA or base ref changed. Record which channels were available and any
   pagination, attempt, required-context or non-Actions check gaps.

The example tool names are capability hints, not a fixed runtime contract.
Even a successful Actions job list may omit other Checks API/status contexts
or the branch's required-check policy. Preserve the existing full
[PR comment and review inventory](../babysitting-pull-requests/SKILL.md) and
[required-context comparison](../../docs/agents/development-workflow.md#when-github-cli-reports-no-required-checks).
A merged discussion snapshot is not automatically complete inline/thread
coverage. If the authorized tools cannot establish these gates, report the
specific missing evidence and keep the merge decision unresolved. Connector
read access does not establish permission to write or create subscriptions.

## Guardrails

- Never print, log, copy, or ask the user to paste tokens; check variable presence only.
- Do not infer token validity from stale output or `gh auth status` while unreachable. Do not repeat login, refresh, logout, or account-switch operations until a reachable authenticated request confirms an auth problem and the user authorizes the credential change.
- Treat unreachable or blocked GitHub requests as unknown remote state, never as confirmed absence of remote issues, branches, or pull requests; preserve existing network configuration and access restrictions.

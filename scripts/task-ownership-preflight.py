#!/usr/bin/env python3
"""Read-only advisory task-ownership preflight for issues and recommendations.

Inspects local non-main git worktrees, open GitHub PRs (including drafts),
open GitHub issue advisory claims, and linked terminal PRs in one pass. This is
an advisory discovery helper only — never an atomic lock or authorization grant.
"""
from __future__ import annotations

import argparse
import json
import pathlib
import re
import subprocess
import sys
from typing import Any

DEFAULT_REPO = "Rambolarsen/orkworks"
SEARCH_ISSUE_LIMIT = 50
REPO_RE = re.compile(r"^[A-Za-z0-9-]+/[A-Za-z0-9_.-]+$")
REC_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9_.:-]{2,127}$")
CLAIM_TASK_RE = re.compile(r"(?im)^[ \t]*task claim:\s*`?([A-Za-z0-9._/-]+)`?")
CLAIM_ISSUE_RE = re.compile(r"(?im)^[ \t]*claiming\s+#\d+\b")
CLAIM_BRANCH_RE = re.compile(r"(?i)\bon branch\s+`?([A-Za-z0-9._/-]+)`?")
HANDOFF_RELEASE_RE = re.compile(
    r"Handoff and release of ([A-Za-z0-9._/-]+) \(#issuecomment-([0-9]+)\)\.(?=\s|$)"
)
RELEASE_RE = re.compile(
    r"(?i)\b("
    r"releasing the linked task claim"
    r"|advisory (?:implementation )?claim released"
    r"|closing the scoped advisory claim"
    r"|claim released"
    r"|releasing (?:my |the )?(?:advisory )?claim"
    r"|abandoning (?:the )?claim"
    r"|handed off (?:to|the claim)"
    r")\b"
)
EXPLICIT_COMMENT_ID_RE = re.compile(r"(?i)\bissuecomment-(\d+)\b")
EXPLICIT_TARGET_BRANCH_RE = re.compile(
    r"(?i)(?:\bfor\s+(?:branch\s+)?|\bbranch\s+)([A-Za-z0-9][A-Za-z0-9._/-]*[-_/][A-Za-z0-9._/-]*)"
)
BACKTICK_BRANCH_RE = re.compile(r"`([A-Za-z0-9][A-Za-z0-9._/-]*[-_/][A-Za-z0-9._/-]*)`")
COMMENT_PR_REF_RE = re.compile(
    r"(?i)(?:\bPR\s*#|/pull/|\bmerged\s+in\s+(?:\[PR\s*#|#))(\d+)\b"
)


def validate_repo(repo: str) -> str:
    if not REPO_RE.fullmatch(repo) or repo.split("/")[1] in (".", ".."):
        raise ValueError("expected a GitHub.com OWNER/REPO")
    return repo


def validate_recommendation_id(rec_id: str) -> str:
    if not REC_ID_RE.fullmatch(rec_id):
        raise ValueError(f"invalid recommendation ID: {rec_id!r}")
    return rec_id


def parse_worktree_porcelain(text: str) -> list[dict[str, Any]]:
    entries: list[dict[str, Any]] = []
    current: dict[str, Any] | None = None

    def flush() -> None:
        if current is None or not current.get("path"):
            return
        if current.get("branch") == "main":
            return
        path = current["path"]
        entries.append(
            {
                "path": path,
                "name": pathlib.Path(path).name,
                "branch": current.get("branch"),
                "detached": bool(current.get("detached", False)),
            }
        )

    for raw in text.splitlines():
        line = raw.strip()
        if not line:
            flush()
            current = None
            continue
        if line.startswith("worktree "):
            flush()
            current = {"path": line[len("worktree "):].strip(), "branch": None, "detached": False}
        elif current is not None and line.startswith("branch refs/heads/"):
            current["branch"] = line[len("branch refs/heads/"):].strip()
        elif current is not None and line == "detached":
            current["detached"] = True
    flush()
    return entries


def issue_matches_text(number: int, text: str) -> bool:
    if not text:
        return False
    pattern = rf"(?i)(?:^|[^0-9A-Za-z_])(?:#|issues/|pull/){number}(?![0-9])"
    return re.search(pattern, text) is not None


def issue_matches_ref(number: int, ref_name: str) -> bool:
    if not ref_name:
        return False
    pattern = rf"(?:^|[^0-9]){number}(?![0-9])"
    return re.search(pattern, ref_name) is not None


def rec_matches_text(rec_id: str, text: str) -> bool:
    if not text:
        return False
    pattern = rf"(?i)(?<![A-Za-z0-9_]){re.escape(rec_id)}(?![A-Za-z0-9_])"
    return re.search(pattern, text) is not None


def branch_matches_text(branch: str, text: str) -> bool:
    if not branch or not text:
        return False
    pattern = rf"(?i)(?<![A-Za-z0-9_./-]){re.escape(branch)}(?![A-Za-z0-9_./-])"
    return re.search(pattern, text) is not None


def _extract_claim_branch(body: str) -> str | None:
    match = CLAIM_TASK_RE.search(body)
    if match:
        return match.group(1).strip("`.,;:()")
    branch_match = CLAIM_BRANCH_RE.search(body)
    if branch_match:
        return branch_match.group(1).strip("`.,;:()")
    return None


def _is_claim_comment(body: str) -> bool:
    return bool(CLAIM_TASK_RE.search(body) or CLAIM_ISSUE_RE.search(body))


def _explicit_release_targets(body: str) -> tuple[set[str], set[str]]:
    comment_ids = set(EXPLICIT_COMMENT_ID_RE.findall(body))
    branches = {m.strip("`.,;:()") for m in EXPLICIT_TARGET_BRANCH_RE.findall(body)}
    branches.update(m.strip("`.,;:()") for m in BACKTICK_BRANCH_RE.findall(body))
    branches.discard("")
    return comment_ids, branches


def _release_matches_claim(body: str, claim: dict[str, Any], active_count: int) -> bool:
    if claim.get("url") and claim["url"] in body:
        return True
    if claim.get("id") is not None and f"issuecomment-{claim['id']}" in body:
        return True
    branch = claim.get("branch")
    if branch and branch_matches_text(branch, body):
        return True

    # Reject the untargeted single-claim fallback whenever the comment names
    # an explicit claim comment ID or branch target that did not match.
    explicit_comment_ids, explicit_branches = _explicit_release_targets(body)
    if explicit_comment_ids or explicit_branches:
        return False

    if active_count == 1 and re.search(
        r"(?i)\b(releasing the linked task claim|advisory (?:implementation )?claim released|closing the scoped advisory claim)\b",
        body,
    ):
        return True
    return False


def _extract_comment_pr_numbers(body: str) -> list[int]:
    numbers: list[int] = []
    for raw in COMMENT_PR_REF_RE.findall(body):
        num = int(raw)
        if num > 0 and num not in numbers:
            numbers.append(num)
    return numbers


def extract_claims(comments: list[dict[str, Any]]) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    active: list[dict[str, Any]] = []
    released: list[dict[str, Any]] = []

    for index, comment in enumerate(comments):
        body = comment.get("body") or ""
        if not isinstance(body, str) or not body.strip():
            continue
        handoff = HANDOFF_RELEASE_RE.match(body)
        if active and (handoff or RELEASE_RE.search(body)):
            remaining: list[dict[str, Any]] = []
            matched_any = False
            for claim in active:
                if handoff:
                    # Later sentences can cite other claims that remain active.
                    matches = (
                        handoff.group(1) == claim["branch"]
                        and handoff.group(2) == str(claim["id"])
                        and bool(claim["author"])
                        and claim["author"] == (comment.get("user") or {}).get("login")
                    )
                else:
                    matches = _release_matches_claim(body, claim, len(active))
                if matches:
                    matched_any = True
                    released.append(
                        {
                            **claim,
                            "releasedByCommentUrl": comment.get("html_url") or comment.get("url"),
                            "releasedAt": comment.get("created_at"),
                        }
                    )
                else:
                    remaining.append(claim)
            active = remaining
            if matched_any:
                continue
        if _is_claim_comment(body):
            active.append(
                {
                    "id": comment.get("id"),
                    "url": comment.get("html_url") or comment.get("url"),
                    "author": (comment.get("user") or {}).get("login"),
                    "createdAt": comment.get("created_at"),
                    "branch": _extract_claim_branch(body),
                    "_commentIndex": index,
                }
            )

    return active, released


def _pr_matches_claim(pr: dict[str, Any], claim: dict[str, Any]) -> bool:
    body = pr.get("body") or ""
    title = pr.get("title") or ""
    combined = f"{title}\n{body}"
    if claim.get("url") and claim["url"] in combined:
        return True
    if claim.get("id") is not None and f"issuecomment-{claim['id']}" in combined:
        return True
    branch = claim.get("branch")
    if branch:
        head_ref = pr.get("headRefName") or ""
        if head_ref and head_ref.lower() == branch.lower():
            return True
        if branch_matches_text(branch, combined):
            return True
    return False


def _strip_internal_claim_fields(claims: list[dict[str, Any]]) -> list[dict[str, Any]]:
    return [{k: v for k, v in claim.items() if not k.startswith("_")} for claim in claims]


def _resolve_claims_against_terminal_prs(
    repo: str,
    number: int,
    active: list[dict[str, Any]],
    released: list[dict[str, Any]],
    comments: list[dict[str, Any]],
    sources: Any,
) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    if not active:
        return active, released

    timeline_prs = sources.list_issue_timeline_prs(repo, number)
    terminal_by_number: dict[int, dict[str, Any]] = {}
    for pr in timeline_prs:
        pr_num = pr.get("number")
        if isinstance(pr_num, int) and pr_num > 0 and (pr.get("state") or "").lower() == "closed":
            terminal_by_number[pr_num] = pr

    # Also resolve any PR explicitly referenced in a comment posted after an
    # active claim (e.g. "PR #20 merged; first slice complete.").
    earliest_active_idx = min(claim.get("_commentIndex", 0) for claim in active)
    referenced_pr_numbers: list[int] = []
    for idx, comment in enumerate(comments):
        if idx <= earliest_active_idx:
            continue
        body = comment.get("body") or ""
        if not isinstance(body, str):
            continue
        for pr_num in _extract_comment_pr_numbers(body):
            if pr_num not in terminal_by_number and pr_num not in referenced_pr_numbers:
                referenced_pr_numbers.append(pr_num)

    for pr_num in referenced_pr_numbers:
        pr_data = sources.get_pull(repo, pr_num)
        if (pr_data.get("state") or "").lower() == "closed":
            terminal_by_number[pr_num] = pr_data

    # Ensure every closed PR linked from the timeline has its headRefName
    # available when matching a claim by branch name.
    remaining: list[dict[str, Any]] = []
    for claim in active:
        matched_pr: dict[str, Any] | None = None
        for pr in terminal_by_number.values():
            if _pr_matches_claim(pr, claim):
                matched_pr = pr
                break
        if matched_pr is None and claim.get("branch"):
            # Timeline cross-referenced PR payloads omit head.ref; inspect PR
            # metadata only when a closed timeline PR hasn't already matched
            # by URL/body.
            for pr_num, pr in list(terminal_by_number.items()):
                if pr.get("headRefName"):
                    continue
                detailed = sources.get_pull(repo, pr_num)
                terminal_by_number[pr_num] = detailed
                if (detailed.get("state") or "").lower() == "closed" and _pr_matches_claim(detailed, claim):
                    matched_pr = detailed
                    break
        if matched_pr is not None:
            released.append(
                {
                    **claim,
                    "releasedByPrNumber": matched_pr.get("number"),
                    "releasedByPrUrl": matched_pr.get("url"),
                }
            )
        else:
            remaining.append(claim)

    return remaining, released


def _flatten_slurped_pages(raw_json: str, label: str) -> list[dict[str, Any]]:
    pages = json.loads(raw_json)
    if not isinstance(pages, list):
        raise RuntimeError(f"malformed paginated {label} response: expected list")
    items: list[dict[str, Any]] = []
    for page in pages:
        if not isinstance(page, list):
            raise RuntimeError(f"malformed paginated {label} page: expected list")
        for row in page:
            if not isinstance(row, dict):
                raise RuntimeError(f"malformed {label} entry: expected object")
            items.append(row)
    return items


def _normalize_rest_pr(raw: dict[str, Any]) -> dict[str, Any]:
    head = raw.get("head")
    head_ref = head.get("ref") if isinstance(head, dict) else None
    return {
        "number": raw.get("number"),
        "state": (raw.get("state") or "").lower(),
        "title": raw.get("title") or "",
        "headRefName": head_ref or "",
        "isDraft": bool(raw.get("draft", False)),
        "url": raw.get("html_url") or raw.get("url"),
        "body": raw.get("body") or "",
    }


def _extract_timeline_prs(events: list[dict[str, Any]], repo: str) -> list[dict[str, Any]]:
    prefix = f"https://github.com/{repo}/pull/".lower()
    prs: list[dict[str, Any]] = []
    seen: set[int] = set()
    for event in events:
        if event.get("event") != "cross-referenced":
            continue
        source = event.get("source")
        if not isinstance(source, dict):
            continue
        issue = source.get("issue")
        if not isinstance(issue, dict) or not isinstance(issue.get("pull_request"), dict):
            continue
        url = issue.get("html_url") or ""
        if not isinstance(url, str) or not url.lower().startswith(prefix):
            continue
        num = issue.get("number")
        if not isinstance(num, int) or num <= 0 or num in seen:
            continue
        seen.add(num)
        prs.append(
            {
                "number": num,
                "state": (issue.get("state") or "").lower(),
                "title": issue.get("title") or "",
                "headRefName": "",
                "isDraft": bool(issue.get("draft", False)),
                "url": url,
                "body": issue.get("body") or "",
            }
        )
    return prs


class LiveSources:
    def list_worktrees(self) -> list[dict[str, Any]]:
        out = subprocess.check_output(
            ["git", "worktree", "list", "--porcelain"],
            text=True,
            stderr=subprocess.PIPE,
            timeout=15,
        )
        return parse_worktree_porcelain(out)

    def list_open_prs(self, repo: str) -> list[dict[str, Any]]:
        out = subprocess.check_output(
            [
                "gh",
                "api",
                "--hostname",
                "github.com",
                "--method",
                "GET",
                "--paginate",
                "--slurp",
                f"repos/{repo}/pulls?state=open&per_page=100",
            ],
            text=True,
            stderr=subprocess.PIPE,
            timeout=30,
        )
        return [_normalize_rest_pr(row) for row in _flatten_slurped_pages(out, "open PRs")]

    def get_issue(self, repo: str, number: int) -> dict[str, Any]:
        out = subprocess.check_output(
            [
                "gh",
                "api",
                "--hostname",
                "github.com",
                "--method",
                "GET",
                f"repos/{repo}/issues/{number}",
            ],
            text=True,
            stderr=subprocess.PIPE,
            timeout=30,
        )
        data = json.loads(out)
        if not isinstance(data, dict):
            raise RuntimeError(f"malformed issue response for #{number}")
        return data

    def list_issue_comments(self, repo: str, number: int) -> list[dict[str, Any]]:
        out = subprocess.check_output(
            [
                "gh",
                "api",
                "--hostname",
                "github.com",
                "--method",
                "GET",
                "--paginate",
                "--slurp",
                f"repos/{repo}/issues/{number}/comments?per_page=100",
            ],
            text=True,
            stderr=subprocess.PIPE,
            timeout=30,
        )
        return _flatten_slurped_pages(out, f"issue #{number} comments")

    def list_issue_timeline_prs(self, repo: str, number: int) -> list[dict[str, Any]]:
        out = subprocess.check_output(
            [
                "gh",
                "api",
                "--hostname",
                "github.com",
                "--method",
                "GET",
                "--paginate",
                "--slurp",
                f"repos/{repo}/issues/{number}/timeline?per_page=100",
            ],
            text=True,
            stderr=subprocess.PIPE,
            timeout=30,
        )
        return _extract_timeline_prs(_flatten_slurped_pages(out, f"issue #{number} timeline"), repo)

    def get_pull(self, repo: str, number: int) -> dict[str, Any]:
        out = subprocess.check_output(
            [
                "gh",
                "api",
                "--hostname",
                "github.com",
                "--method",
                "GET",
                f"repos/{repo}/pulls/{number}",
            ],
            text=True,
            stderr=subprocess.PIPE,
            timeout=30,
        )
        data = json.loads(out)
        if not isinstance(data, dict):
            raise RuntimeError(f"malformed PR response for #{number}")
        return _normalize_rest_pr(data)

    def search_open_issues_for_recommendation(self, repo: str, rec_id: str) -> list[dict[str, Any]]:
        out = subprocess.check_output(
            [
                "gh",
                "issue",
                "list",
                "--repo",
                f"github.com/{repo}",
                "--state",
                "open",
                "--limit",
                str(SEARCH_ISSUE_LIMIT),
                "--search",
                f'"{rec_id}" in:body,comments',
                "--json",
                "number,title,url,body",
            ],
            text=True,
            stderr=subprocess.PIPE,
            timeout=30,
        )
        rows = json.loads(out)
        if not isinstance(rows, list) or any(not isinstance(row, dict) for row in rows):
            raise RuntimeError(f"malformed open issue search for {rec_id}")
        if len(rows) >= SEARCH_ISSUE_LIMIT:
            raise RuntimeError(
                f"open issue search for {rec_id} reached {SEARCH_ISSUE_LIMIT}-item limit; results may be truncated"
            )
        return rows


def _summarize_error(exc: Exception) -> str:
    if isinstance(exc, subprocess.CalledProcessError) and exc.stderr:
        return exc.stderr.strip()[:400]
    return str(exc)[:400] or type(exc).__name__


def _matching_worktrees_for_issue(worktrees: list[dict[str, Any]], number: int) -> list[dict[str, Any]]:
    return [
        wt
        for wt in worktrees
        if issue_matches_ref(number, wt.get("branch") or "")
        or issue_matches_ref(number, wt.get("name") or "")
    ]


def _matching_prs_for_issue(open_prs: list[dict[str, Any]], number: int) -> list[dict[str, Any]]:
    matches = []
    for pr in open_prs:
        if (
            issue_matches_ref(number, pr.get("headRefName") or "")
            or issue_matches_text(number, pr.get("title") or "")
            or issue_matches_text(number, pr.get("body") or "")
        ):
            matches.append(
                {
                    "number": pr.get("number"),
                    "title": pr.get("title"),
                    "headRefName": pr.get("headRefName"),
                    "isDraft": bool(pr.get("isDraft", False)),
                    "url": pr.get("url"),
                }
            )
    return matches


def _evaluate_issue(
    repo: str,
    number: int,
    *,
    sources: Any,
    worktrees: list[dict[str, Any]] | None,
    open_prs: list[dict[str, Any]] | None,
    global_incomplete: bool,
) -> dict[str, Any]:
    wt_matches = _matching_worktrees_for_issue(worktrees or [], number)
    pr_matches = _matching_prs_for_issue(open_prs or [], number)

    try:
        issue = sources.get_issue(repo, number)
        comments = sources.list_issue_comments(repo, number)
        active_claims, released_claims = extract_claims(comments)
        if active_claims:
            active_claims, released_claims = _resolve_claims_against_terminal_prs(
                repo, number, active_claims, released_claims, comments, sources
            )
    except Exception as exc:  # noqa: BLE001 - fail closed on any source error
        return {
            "number": number,
            "status": "unresolved",
            "error": _summarize_error(exc),
            "localWorktrees": wt_matches,
            "openPrs": pr_matches,
            "activeClaims": [],
            "releasedClaims": [],
        }

    active_claims = _strip_internal_claim_fields(active_claims)
    released_claims = _strip_internal_claim_fields(released_claims)
    state = (issue.get("state") or "").lower()

    if global_incomplete:
        status = "unresolved"
    elif state != "open":
        status = "closed-issue"
    elif wt_matches or pr_matches or active_claims:
        status = "conflict"
    else:
        status = "clear-advisory"

    return {
        "number": number,
        "state": state,
        "title": issue.get("title"),
        "url": issue.get("html_url") or issue.get("url"),
        "status": status,
        "localWorktrees": wt_matches,
        "openPrs": pr_matches,
        "activeClaims": active_claims,
        "releasedClaims": released_claims,
    }


def evaluate(
    repo: str,
    issue_numbers: list[int],
    recommendation_ids: list[str],
    *,
    sources: Any | None = None,
) -> tuple[dict[str, Any], int]:
    validate_repo(repo)
    for number in issue_numbers:
        if number <= 0:
            raise ValueError(f"expected a positive issue number, got {number}")
    for rec_id in recommendation_ids:
        validate_recommendation_id(rec_id)

    backend = sources if sources is not None else LiveSources()

    worktrees: list[dict[str, Any]] | None = None
    wt_section: dict[str, Any]
    try:
        worktrees = backend.list_worktrees()
        wt_section = {
            "state": "available",
            "scopeLimitation": "local-host-only",
            "count": len(worktrees),
            "items": worktrees,
        }
    except Exception as exc:  # noqa: BLE001
        wt_section = {
            "state": "unavailable",
            "scopeLimitation": "local-host-only",
            "error": _summarize_error(exc),
            "count": 0,
            "items": [],
        }

    open_prs: list[dict[str, Any]] | None = None
    pr_section: dict[str, Any]
    try:
        open_prs = backend.list_open_prs(repo)
        pr_section = {
            "state": "available",
            "count": len(open_prs),
            "items": [
                {
                    "number": pr.get("number"),
                    "title": pr.get("title"),
                    "headRefName": pr.get("headRefName"),
                    "isDraft": bool(pr.get("isDraft", False)),
                    "url": pr.get("url"),
                }
                for pr in open_prs
            ],
        }
    except Exception as exc:  # noqa: BLE001
        pr_section = {
            "state": "unavailable",
            "error": _summarize_error(exc),
            "count": 0,
            "items": [],
        }

    global_incomplete = worktrees is None or open_prs is None

    issue_reports: list[dict[str, Any]] = []
    issue_cache: dict[int, dict[str, Any]] = {}
    for number in issue_numbers:
        report = _evaluate_issue(
            repo,
            number,
            sources=backend,
            worktrees=worktrees,
            open_prs=open_prs,
            global_incomplete=global_incomplete,
        )
        issue_cache[number] = report
        issue_reports.append(report)

    rec_reports: list[dict[str, Any]] = []
    for rec_id in recommendation_ids:
        wt_matches = [
            wt
            for wt in (worktrees or [])
            if rec_matches_text(rec_id, wt.get("branch") or "")
            or rec_matches_text(rec_id, wt.get("name") or "")
        ]
        pr_matches = [
            {
                "number": pr.get("number"),
                "title": pr.get("title"),
                "headRefName": pr.get("headRefName"),
                "isDraft": bool(pr.get("isDraft", False)),
                "url": pr.get("url"),
            }
            for pr in (open_prs or [])
            if rec_matches_text(rec_id, pr.get("title") or "")
            or rec_matches_text(rec_id, pr.get("body") or "")
            or rec_matches_text(rec_id, pr.get("headRefName") or "")
        ]
        try:
            matching_raw = backend.search_open_issues_for_recommendation(repo, rec_id)
        except Exception as exc:  # noqa: BLE001
            rec_reports.append(
                {
                    "id": rec_id,
                    "status": "unresolved",
                    "error": _summarize_error(exc),
                    "localWorktrees": wt_matches,
                    "openPrs": pr_matches,
                    "matchingIssues": [],
                }
            )
            continue

        matching_issues: list[dict[str, Any]] = []
        any_issue_unresolved = False
        any_issue_conflict = False
        for raw_issue in matching_raw:
            num = raw_issue.get("number")
            if not isinstance(num, int) or num <= 0:
                continue
            detail = issue_cache.get(num)
            if detail is None:
                detail = _evaluate_issue(
                    repo,
                    num,
                    sources=backend,
                    worktrees=worktrees,
                    open_prs=open_prs,
                    global_incomplete=global_incomplete,
                )
                issue_cache[num] = detail
            matching_issues.append(detail)
            if detail["status"] == "unresolved":
                any_issue_unresolved = True
            elif detail["status"] == "conflict":
                any_issue_conflict = True

        if global_incomplete or any_issue_unresolved:
            status = "unresolved"
        elif wt_matches or pr_matches or any_issue_conflict:
            status = "conflict"
        else:
            status = "clear-advisory"

        rec_reports.append(
            {
                "id": rec_id,
                "status": status,
                "localWorktrees": wt_matches,
                "openPrs": pr_matches,
                "matchingIssues": matching_issues,
            }
        )

    statuses = [item["status"] for item in issue_reports] + [item["status"] for item in rec_reports]
    if global_incomplete or "unresolved" in statuses:
        exit_code = 1
    elif any(s in ("conflict", "closed-issue") for s in statuses):
        exit_code = 2
    else:
        exit_code = 0

    payload = {
        "repository": repo,
        "advisoryOnly": True,
        "localWorktrees": wt_section,
        "openPrs": pr_section,
        "issues": issue_reports,
        "recommendations": rec_reports,
    }
    return payload, exit_code


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Read-only advisory task-ownership preflight for issues and recommendations."
    )
    parser.add_argument("--repo", default=DEFAULT_REPO, help="GitHub OWNER/REPO (default: Rambolarsen/orkworks)")
    parser.add_argument("--issue", action="append", type=int, default=[], help="GitHub issue number to inspect (repeatable)")
    parser.add_argument("--recommendation", action="append", default=[], help="Taskmaster recommendation ID to inspect (repeatable)")
    args = parser.parse_args(argv)

    try:
        report, exit_code = evaluate(args.repo, args.issue, args.recommendation)
    except ValueError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    print(json.dumps(report, indent=2))
    return exit_code


if __name__ == "__main__":
    raise SystemExit(main())

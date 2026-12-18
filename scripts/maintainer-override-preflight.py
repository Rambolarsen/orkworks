#!/usr/bin/env python3
"""Read-only merge-evidence preflight for the single-maintainer override.

Reuses scripts/pr-check-evidence.py for the head-bound check snapshot,
compares reported checks against configured branch-protection required
contexts, and verifies that applicable code-review evidence covers the
current code diff. Reports unresolved evidence explicitly and always leaves
the merge decision with the maintainer.
"""
import argparse
import importlib.util
import json
import re
import subprocess
import sys
import urllib.parse
from pathlib import Path

CODE_REVIEW_PREFIXES = ("apps/desktop/", "crates/orkworksd/")
PASSING_BUCKETS = ("pass", "skipping")
COMPARE_FILE_CAP = 300


def is_reviewable_code_path(path):
    return path.startswith(CODE_REVIEW_PREFIXES) and not path.lower().endswith(".md")


def _load_pr_check_evidence():
    script = Path(__file__).with_name("pr-check-evidence.py")
    spec = importlib.util.spec_from_file_location("pr_check_evidence", script)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


pr_check_evidence = _load_pr_check_evidence()


def _gh_api_json(endpoint, *, paginate_slurp=False):
    command = ["gh", "api", "--hostname", "github.com", "--method", "GET"]
    if paginate_slurp:
        command.extend(["--paginate", "--slurp"])
    command.append(endpoint)
    try:
        result = subprocess.run(command, capture_output=True, text=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired) as error:
        return None, type(error).__name__
    if result.returncode != 0:
        detail = result.stderr.strip()[:600] or f"gh api exited {result.returncode}"
        return None, detail
    try:
        return json.loads(result.stdout), None
    except ValueError:
        return None, "malformed JSON response"


def fetch_required_contexts(repo, base_ref):
    encoded_ref = urllib.parse.quote(base_ref, safe="")
    endpoint = f"repos/{repo}/branches/{encoded_ref}/protection/required_status_checks"
    payload, error = _gh_api_json(endpoint)
    if error is not None or not isinstance(payload, dict):
        return {"state": "unavailable", "error": error or "malformed branch protection payload", "contexts": []}
    contexts = []
    seen = set()
    raw_checks = payload.get("checks")
    raw_contexts = payload.get("contexts")
    if raw_checks is not None and not isinstance(raw_checks, list):
        return {"state": "unavailable", "error": "malformed checks field", "contexts": []}
    if raw_contexts is not None and not isinstance(raw_contexts, list):
        return {"state": "unavailable", "error": "malformed contexts field", "contexts": []}
    if raw_checks is None and raw_contexts is None:
        return {"state": "unavailable", "error": "missing contexts in branch protection payload", "contexts": []}
    for item in raw_checks or []:
        if isinstance(item, dict) and isinstance(item.get("context"), str) and item["context"] not in seen:
            seen.add(item["context"])
            contexts.append(item["context"])
    for item in raw_contexts or []:
        if isinstance(item, str) and item not in seen:
            seen.add(item)
            contexts.append(item)
    return {"state": "ok", "contexts": contexts}


def _gh_api_raw(endpoint, *, accept=None):
    command = ["gh", "api", "--hostname", "github.com", "--method", "GET"]
    if accept:
        command.extend(["-H", f"Accept: {accept}"])
    command.append(endpoint)
    try:
        result = subprocess.run(command, capture_output=True, text=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired) as error:
        return None, type(error).__name__
    if result.returncode != 0:
        detail = result.stderr.strip()[:600] or f"gh api exited {result.returncode}"
        return None, detail
    return result.stdout, None


def fetch_pr_files(repo, pr):
    endpoint = f"repos/{repo}/pulls/{pr}/files?per_page=100"
    payload, error = _gh_api_json(endpoint, paginate_slurp=True)
    if error is not None or not isinstance(payload, list):
        return {"state": "unavailable", "error": error or "malformed PR files payload", "files": []}
    files = []
    for page in payload:
        rows = page if isinstance(page, list) else [page]
        for row in rows:
            if not isinstance(row, dict) or not isinstance(row.get("filename"), str):
                return {"state": "unavailable", "error": "malformed PR file entry", "files": []}
            files.append(row["filename"])
            prev = row.get("previous_filename")
            if isinstance(prev, str) and prev:
                files.append(prev)
    return {"state": "ok", "files": files}


def fetch_compare(repo, base_sha, head_sha):
    endpoint = f"repos/{repo}/compare/{base_sha}...{head_sha}"
    payload, error = _gh_api_json(endpoint)
    if error is not None or not isinstance(payload, dict):
        return {"state": "unavailable", "error": error or "malformed compare payload", "status": None, "files": [], "truncated": True}
    status = payload.get("status")
    raw_files = payload.get("files")
    if not isinstance(status, str) or not isinstance(raw_files, list):
        return {"state": "unavailable", "error": "incomplete compare payload", "status": None, "files": [], "truncated": True}
    files = []
    for row in raw_files:
        if not isinstance(row, dict) or not isinstance(row.get("filename"), str):
            return {"state": "unavailable", "error": "malformed compare file entry", "status": None, "files": [], "truncated": True}
        files.append(row["filename"])
        prev = row.get("previous_filename")
        if isinstance(prev, str) and prev:
            files.append(prev)
    return {"state": "ok", "status": status, "files": files, "truncated": len(raw_files) >= COMPARE_FILE_CAP}


def extract_review_fields(text):
    sha_match = re.search(r"(?i)reviewed\b[^:\n]*\bsha\b[^0-9a-f\n]*([0-9a-f]{7,40})\b", text or "")
    effort_match = re.search(r"(?i)\beffort\b[^a-z\n]*(low|medium|high)\b", text or "")
    return {
        "reviewedSha": sha_match.group(1).lower() if sha_match else None,
        "effort": effort_match.group(1).lower() if effort_match else None,
    }


def parse_code_review(body):
    cleaned = re.sub(r"<!--.*?-->", "", body or "", flags=re.DOTALL)
    match = re.search(r"(?im)^##\s+code\s+review\s*$(.*?)(?=^##\s+|\Z)", cleaned, flags=re.DOTALL)
    if not match:
        return {"sectionPresent": False, "reviewedSha": None, "effort": None, "artifactLinks": []}
    section = match.group(1)
    fields = extract_review_fields(section)
    links = []
    seen = set()
    for target in re.findall(r"\[[^\]]*\]\(([^)\s]+)\)", section):
        if target not in seen:
            seen.add(target)
            links.append(target)
    for url in re.findall(r"https://github\.com/[^\s)>]+", section):
        if url not in seen:
            seen.add(url)
            links.append(url)
    return {
        "sectionPresent": True,
        "reviewedSha": fields["reviewedSha"],
        "effort": fields["effort"],
        "artifactLinks": links,
    }


def fetch_review_artifact(repo, pr, head_sha, target):
    repo_esc = re.escape(repo)
    comment_match = re.fullmatch(rf"https://github\.com/{repo_esc}/pull/{pr}#issuecomment-(\d+)", target)
    if comment_match:
        payload, error = _gh_api_json(f"repos/{repo}/issues/comments/{comment_match.group(1)}")
        if error is not None or not isinstance(payload, dict) or not isinstance(payload.get("body"), str):
            return {"state": "unavailable", "error": error or "malformed comment payload", "content": None}
        return {"state": "ok", "content": payload["body"]}

    review_match = re.fullmatch(rf"https://github\.com/{repo_esc}/pull/{pr}#pullrequestreview-(\d+)", target)
    if review_match:
        payload, error = _gh_api_json(f"repos/{repo}/pulls/{pr}/reviews/{review_match.group(1)}")
        if error is not None or not isinstance(payload, dict) or not isinstance(payload.get("body"), str):
            return {"state": "unavailable", "error": error or "malformed review payload", "content": None}
        return {"state": "ok", "content": payload["body"]}

    blob_match = re.fullmatch(rf"https://github\.com/{repo_esc}/blob/([^/]+)/(.+)", target)
    if blob_match:
        ref = urllib.parse.quote(blob_match.group(1), safe="")
        rel_path = blob_match.group(2).split("#", 1)[0].split("?", 1)[0]
        encoded_path = urllib.parse.quote(rel_path, safe="/")
        content, error = _gh_api_raw(f"repos/{repo}/contents/{encoded_path}?ref={ref}", accept="application/vnd.github.raw+json")
        if error is not None:
            return {"state": "unavailable", "error": error, "content": None}
        return {"state": "ok", "content": content}

    if "://" not in target and not target.startswith("#"):
        rel_path = target.split("#", 1)[0].split("?", 1)[0].lstrip("./")
        parts = rel_path.split("/")
        if rel_path and all(part not in ("", ".", "..") for part in parts) and rel_path.lower().endswith((".md", ".txt")):
            encoded_path = urllib.parse.quote(rel_path, safe="/")
            content, error = _gh_api_raw(f"repos/{repo}/contents/{encoded_path}?ref={head_sha}", accept="application/vnd.github.raw+json")
            if error is not None:
                return {"state": "unavailable", "error": error, "content": None}
            return {"state": "ok", "content": content}

    return {"state": "unsupported", "error": "unsupported review artifact link", "content": None}


def _evaluate_required_contexts(protection, all_checks_inventory, unresolved):
    if protection["state"] != "ok":
        unresolved.append("branch-protection-unavailable")
        return {
            "source": "branch-protection",
            "state": "unavailable",
            "error": protection.get("error"),
            "configured": [],
            "missing": [],
            "nonPassing": [],
            "passing": [],
        }
    configured = protection["contexts"]
    if all_checks_inventory["state"] in ("unavailable", "unknown"):
        unresolved.append("check-inventory-unavailable")
        return {
            "source": "branch-protection",
            "state": "check-inventory-unavailable",
            "configured": configured,
            "missing": list(configured),
            "nonPassing": [],
            "passing": [],
        }
    by_name = {}
    for row in all_checks_inventory.get("checks", []):
        by_name.setdefault(row["name"], []).append(row)
    missing = []
    non_passing = []
    passing = []
    for ctx in configured:
        rows = by_name.get(ctx, [])
        if not rows:
            missing.append(ctx)
            continue
        bad_rows = [row for row in rows if row.get("bucket") not in PASSING_BUCKETS]
        if bad_rows:
            for row in bad_rows:
                non_passing.append({"name": ctx, "bucket": row.get("bucket"), "state": row.get("state")})
        else:
            passing.append(ctx)
    if missing:
        unresolved.append("missing-required-contexts")
    if non_passing:
        unresolved.append("non-passing-required-contexts")
    if missing and non_passing:
        state = "missing-and-non-passing-contexts"
    elif missing:
        state = "missing-contexts"
    elif non_passing:
        state = "non-passing-contexts"
    else:
        state = "satisfied"
    return {
        "source": "branch-protection",
        "state": state,
        "configured": configured,
        "missing": missing,
        "nonPassing": non_passing,
        "passing": passing,
    }


def _evaluate_code_review(repo, pr, head_sha, pr_body, files_result, unresolved):
    if files_result["state"] != "ok":
        unresolved.append("pr-files-unavailable")
        return {
            "required": None,
            "state": "unavailable",
            "satisfied": False,
            "error": files_result.get("error"),
            "codeFilesCount": None,
            "reviewedSha": None,
            "effort": None,
        }
    code_files = [path for path in files_result["files"] if is_reviewable_code_path(path)]
    if not code_files:
        return {
            "required": False,
            "state": "exempt",
            "satisfied": True,
            "codeFilesCount": 0,
            "reviewedSha": None,
            "effort": None,
        }
    parsed = parse_code_review(pr_body)
    reviewed_sha = parsed["reviewedSha"]
    effort = parsed["effort"]
    artifact_error = None
    if (not reviewed_sha or not effort) and parsed["artifactLinks"]:
        for link in parsed["artifactLinks"]:
            artifact = fetch_review_artifact(repo, pr, head_sha, link)
            if artifact["state"] == "ok":
                fields = extract_review_fields(artifact["content"])
                if fields["reviewedSha"] and fields["effort"]:
                    reviewed_sha = fields["reviewedSha"]
                    effort = fields["effort"]
                    break
            elif artifact["state"] == "unavailable" and artifact_error is None:
                artifact_error = artifact.get("error")
    if not reviewed_sha or not effort:
        if artifact_error is not None:
            unresolved.append("code-review-artifact-unavailable")
            return {
                "required": True,
                "state": "artifact-unavailable",
                "satisfied": False,
                "error": artifact_error,
                "codeFilesCount": len(code_files),
                "reviewedSha": reviewed_sha,
                "effort": effort,
            }
        unresolved.append("missing-code-review")
        return {
            "required": True,
            "state": "missing",
            "satisfied": False,
            "codeFilesCount": len(code_files),
            "reviewedSha": reviewed_sha,
            "effort": effort,
        }
    if head_sha.lower().startswith(reviewed_sha):
        return {
            "required": True,
            "state": "current",
            "satisfied": True,
            "codeFilesCount": len(code_files),
            "reviewedSha": reviewed_sha,
            "effort": effort,
        }
    compare = fetch_compare(repo, reviewed_sha, head_sha)
    if compare["state"] != "ok":
        unresolved.append("code-review-compare-unavailable")
        return {
            "required": True,
            "state": "unverified",
            "satisfied": False,
            "error": compare.get("error"),
            "codeFilesCount": len(code_files),
            "reviewedSha": reviewed_sha,
            "effort": effort,
        }
    code_changed_since_review = any(is_reviewable_code_path(path) for path in compare["files"])
    if compare["status"] == "ahead" and not compare["truncated"] and not code_changed_since_review:
        return {
            "required": True,
            "state": "current-code-diff",
            "satisfied": True,
            "codeFilesCount": len(code_files),
            "reviewedSha": reviewed_sha,
            "effort": effort,
        }
    unresolved.append("stale-code-review")
    return {
        "required": True,
        "state": "stale",
        "satisfied": False,
        "codeFilesCount": len(code_files),
        "reviewedSha": reviewed_sha,
        "effort": effort,
    }


def run_preflight(repo, pr):
    snapshot = pr_check_evidence.collect(repo, pr)
    head_sha = snapshot["pr"]["headSha"]
    if not isinstance(head_sha, str) or not re.fullmatch(r"[0-9a-f]{40}", head_sha):
        raise ValueError("missing or invalid full 40-character PR head SHA")
    expected_identity = (
        snapshot["pr"]["number"],
        head_sha,
        snapshot["pr"]["baseRef"],
    )
    pr_before = pr_check_evidence.pr_metadata(repo, pr)
    if pr_check_evidence.identity(pr_before) != expected_identity:
        raise ValueError("PR head or base changed during preflight; discard and repeat")

    protection = fetch_required_contexts(repo, snapshot["pr"]["baseRef"])
    files_result = fetch_pr_files(repo, pr)

    unresolved = []
    if pr_before.get("state") != "open":
        unresolved.append("pr-not-open")
    if pr_before.get("draft"):
        unresolved.append("pr-is-draft")

    required_contexts = _evaluate_required_contexts(protection, snapshot["all"], unresolved)
    code_review = _evaluate_code_review(
        repo,
        pr,
        snapshot["pr"]["headSha"],
        pr_before.get("body", ""),
        files_result,
        unresolved,
    )

    pr_after = pr_check_evidence.pr_metadata(repo, pr)
    if pr_check_evidence.identity(pr_after) != expected_identity:
        raise ValueError("PR head or base changed during preflight; discard and repeat")

    return {
        "repository": repo,
        "pr": snapshot["pr"],
        "checkSnapshot": {
            "bothQueriesReported": snapshot["bothQueriesReported"],
            "required": snapshot["required"],
            "all": snapshot["all"],
        },
        "requiredContexts": required_contexts,
        "codeReview": code_review,
        "preflightSatisfied": len(unresolved) == 0,
        "unresolved": unresolved,
        "mergeDecision": "maintainer-required",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repository", metavar="OWNER/REPO")
    parser.add_argument("pull_request", type=int)
    args = parser.parse_args()
    try:
        report = run_preflight(args.repository, args.pull_request)
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError) as error:
        print(f"maintainer-override-preflight: preflight could not be confirmed: {error}", file=sys.stderr)
        return 1
    print(json.dumps(report, indent=2))
    return 0 if report["preflightSatisfied"] else 2


if __name__ == "__main__":
    sys.exit(main())

"""Read-only GitHub.com fallback for finish-pr.sh. Never access CLI credentials."""
import json
import re
import sys
from urllib.parse import urlencode
from urllib.request import urlopen

REPO = "Rambolarsen/orkworks"


def number(origin, ref):
    if not re.fullmatch(r"(?:https://github\.com/|git@github\.com:|ssh://git@github\.com/)"
                        + REPO + r"(?:\.git)?/?", origin, re.I):
        raise ValueError("public verification requires the OrkWorks GitHub origin")
    match = re.fullmatch(r"(?:https://github\.com/" + REPO + r"/pull/)?([1-9][0-9]*)/?", ref, re.I)
    if not match:
        raise ValueError("expected an OrkWorks PR number or URL")
    return int(match[1])


def get(suffix):
    url = f"https://api.github.com/repos/{REPO}/pulls{suffix}"
    with urlopen(url, timeout=20) as response:
        if response.status != 200 or response.geturl() != url or response.headers.get("Link"):
            raise ValueError("unexpected or incomplete GitHub response")
        return json.load(response)


def fields(pr, expected):
    if pr["number"] != expected or pr["state"] != "closed" or pr["merged"] is not True:
        raise ValueError("could not verify merged PR")
    for side in (pr["base"], pr["head"]):
        repo = side["repo"]
        if not repo or repo["full_name"] != REPO or repo["private"] is not False:
            raise ValueError("expected a public same-repository PR")
        if not re.fullmatch(r"[^\x00-\x20\x7f]+", side["ref"]):
            raise ValueError("invalid branch name")
    head = pr["head"]
    if not re.fullmatch("[0-9a-f]{40}", head["sha"]):
        raise ValueError("invalid PR head")
    return [expected, "MERGED", pr["base"]["ref"], head["ref"], head["sha"], REPO, "false"]


def check_open(branch):
    query = urlencode({"state": "open", "head": f"Rambolarsen:{branch}", "per_page": 100})
    if get("?" + query) != []:
        raise ValueError("could not verify absence of open PRs for this branch")


if __name__ == "__main__":
    # Bash reads LF-delimited fields and compares them byte for byte.
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    try:
        if sys.argv[1] == "view":
            n = number(sys.argv[2], sys.argv[3])
            print(*fields(get(f"/{n}"), n), sep="\n")
        elif sys.argv[1] == "open":
            check_open(sys.argv[2])
            print("verified")
        else:
            raise ValueError("invalid operation")
    except (OSError, ValueError, KeyError, TypeError, IndexError) as error:
        sys.exit(f"finish-pr: {error}; nothing changed")

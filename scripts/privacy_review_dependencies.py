"""Advisory dependency hints. Compare committed data without running package managers."""
import json
from pathlib import PurePosixPath
import re
import subprocess


def pnpm_names(text):
    """Read package keys in each generated v9 document, never resolutions."""
    names = set()
    documents = [doc for doc in re.split(r"(?m)^---[ \t]*\r?$", text) if doc.strip()]
    if not documents:
        raise ValueError("empty lockfile")
    for doc in documents:
        if not re.search(r"""(?m)^lockfileVersion: (['"]?)9\.0\1\r?$""", doc):
            raise ValueError("unsupported pnpm version")
        lines = iter(doc.splitlines())
        header = next((line for line in lines if line.startswith("packages:")), None)
        if header == "packages: {}":
            continue
        if header != "packages:":
            raise ValueError("unsupported package section")
        found = False
        for line in lines:
            if not line.strip() or line.lstrip().startswith("#"):
                continue
            if not line.startswith(" "):
                break
            if found and line.startswith("    "):
                continue
            key = re.fullmatch(r"""  (['"]?)((?:@[\w.-]+/)?[\w.-]+)@[^'"]+\1:.*""", line)
            if not key:
                raise ValueError("unsupported package key")
            names.add(key[2])
            found = True
        if not found:
            raise ValueError("missing package keys")
    return names


def inventory(filename, text):
    if text is None:
        return {}
    if filename == "pnpm-lock.yaml":
        return {name: None for name in pnpm_names(text)}
    if filename == "package.json":
        data = json.loads(text)
        tables = [("", data)]
        groups = ("dependencies", "devDependencies", "optionalDependencies", "peerDependencies")
    else:
        import tomllib  # Python 3.11+ in CI. Older interpreters request manual review.
        data = tomllib.loads(text)
        if filename == "Cargo.lock":
            return {pkg["name"]: None for pkg in data["package"]}
        tables = [("", data), ("workspace", data.get("workspace", {}))]
        tables.extend(data.get("target", {}).items())
        groups = ("dependencies", "dev-dependencies", "build-dependencies")

    entries = {}
    for scope, table in tables:
        for group in groups:
            for alias, spec in table.get(group, {}).items():
                name = alias
                if filename == "package.json" and isinstance(spec, str) and spec.startswith("npm:"):
                    name = spec[4:]
                    version = name.find("@", 1)
                    if version >= 0:
                        name = name[:version]
                elif isinstance(spec, dict):
                    name = spec.get("package", alias)
                entries[(scope, group, alias, name)] = spec
    return entries


def compare(filename, before, after):
    old = inventory(filename, before)
    new = inventory(filename, after)
    locked = filename in ("Cargo.lock", "pnpm-lock.yaml")
    labels = []
    for key, spec in new.items():
        if key in old and old[key] == spec:
            continue
        if locked:
            name, category = key, "new lockfile name"
        else:
            _, group, _, name = key
            category = ("changed " if key in old else "new ") + group
        safe = name if re.fullmatch(r"(?:@[a-zA-Z0-9_.-]{1,64}/)?[a-zA-Z0-9_.-]{1,150}", name) else "name-withheld"
        labels.append(f"{category} `{safe}`")
    if not labels:
        return ""
    labels.sort(key=lambda label: (label.startswith("changed "), label))
    return f"Matches ({len(labels)}) — " + ", ".join(labels[:10])


def dependency_report(changes, read):
    rows = []
    for status, path in changes:
        filename = PurePosixPath(path).name
        if status == "D" or filename not in ("package.json", "pnpm-lock.yaml", "Cargo.toml", "Cargo.lock"):
            continue
        safe = path if re.fullmatch(r"[a-zA-Z0-9_./-]{1,200}", path) else "path-withheld"
        try:
            before = None if status == "A" else read("HEAD^1", path).decode("utf-8")
            result = compare(filename, before, read("HEAD", path).decode("utf-8"))
        except (OSError, subprocess.SubprocessError, ImportError, ValueError, TypeError,
                KeyError, AttributeError, RecursionError):
            result = "comparison unavailable, review manually"
        if result:
            rows.append(f"- `{safe}` — {result}")
    if not rows:
        return ""
    return "\n".join(["## Dependency privacy review", "",
                      "Check defaults, data sent, recipients and retention. Up to ten matches per file.",
                      "A package name alone does not establish a transfer.", "", *rows])

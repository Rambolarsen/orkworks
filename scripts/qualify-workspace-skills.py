#!/usr/bin/env python3
"""Qualify workspace skill delivery with a real APM CLI in disposable directories.

Checks on-disk discovery paths, not native harness invocation or adherence.
The pinned external packages are deployed with all lifecycle scripts disabled;
only the repository's own lifecycle commands run in the inert local fixture.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory


ROOT = Path(__file__).resolve().parent.parent
TARGETS = (".agents/skills", ".claude/skills", ".github/skills")
SHARED_EXTERNAL = ("using-superpowers", "brainstorming", "rust-skills", "codebase-design",
                   "grilling", "improve-codebase-architecture", "context-engineering",
                   "doubt-driven-development")
PONYTAIL = ("ponytail", "ponytail-help", "ponytail-review")


def run(args, directory, env, timeout=300):
    result = subprocess.run(args, cwd=directory, env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=timeout)
    print(f"{Path(args[0]).name} {' '.join(args[1:])}: exit {result.returncode}\n{result.stdout}", flush=True)
    result.check_returncode()
    return result.stdout


def stage_fixture(base):
    stage = base / "checkout"
    stage.mkdir(parents=True)
    home = base / "home"
    home.mkdir()
    # Do not inherit account credentials, harness config, or user APM settings.
    env = {key: os.environ[key] for key in ("PATH", "LANG", "LC_ALL") if key in os.environ}
    env.update(HOME=str(home), APM_HOME=str(home / ".apm"),
               XDG_CONFIG_HOME=str(home / ".config"), XDG_CACHE_HOME=str(home / ".cache"),
               XDG_DATA_HOME=str(home / ".local/share"), CODEX_HOME=str(home / ".codex"),
               CLAUDE_CONFIG_DIR=str(home / ".claude"), COPILOT_HOME=str(home / ".copilot"),
               GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull, GIT_TERMINAL_PROMPT="0",
               APM_CHECK_UPDATES="0", NO_COLOR="1", CI="true")
    shutil.copytree(ROOT / "skills", stage / "skills")
    for relative in ("apm.yml", "opencode.json", "scripts/sync-repo-skills.mjs",
                     "scripts/repair-codex-session-start-hooks.sh"):
        target = stage / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / relative, target)
    return stage, env


def sync(stage, env, *, check=False):
    return run(["node", "scripts/sync-repo-skills.mjs", *(["--check"] if check else [])], stage, env)


def external_snapshot(stage):
    return {str(path.relative_to(stage)): hashlib.sha256(path.read_bytes()).hexdigest()
            for target in TARGETS for path in (stage / target).glob("*/SKILL.md") if path.is_file()}


def assert_discovery(stage, expected):
    for target, names in expected.items():
        missing = [name for name in names if not (stage / target / name / "SKILL.md").is_file()]
        assert not missing, (target, missing)
    # OpenCode is explicitly configured to see the shared and canonical paths.
    paths = json.loads((stage / "opencode.json").read_text())["skills"]["paths"]
    assert {".agents/skills", "skills"}.issubset(paths), paths


def qualify_pinned_install(base, apm):
    stage, env = stage_fixture(base)
    manifest = (stage / "apm.yml").read_bytes()
    env["APM_NO_SCRIPTS"] = "1"
    run([apm, "install", "--no-trust-bin"], stage, env)
    assert (stage / "apm.yml").read_bytes() == manifest, "install rewrote the pinned manifest"
    assert (stage / "apm.lock.yaml").is_file(), "missing resolved lockfile"
    assert_discovery(stage, {".agents/skills": SHARED_EXTERNAL + PONYTAIL,
                             ".claude/skills": SHARED_EXTERNAL})
    before = external_snapshot(stage)
    assert before, "no external skill files"
    run(["bash", "scripts/repair-codex-session-start-hooks.sh"], stage, env)
    sync(stage, env)
    sync(stage, env, check=True)
    after = external_snapshot(stage)
    assert all(after.get(path) == digest for path, digest in before.items()), "sync modified external skills"
    print("Pinned install: external skills preserved; repository skills synced across all configured paths.")


def qualify_lifecycle(base, apm):
    stage, env = stage_fixture(base)
    run([apm, "--version"], stage, env)
    # Exercise the actual repo lifecycle commands without executing anything from third parties.
    manifest = (stage / "apm.yml").read_text()
    prefix, remainder = manifest.split("dependencies:\n", 1)
    _, suffix = remainder.split("includes: auto", 1)
    (stage / "apm.yml").write_text(prefix + "dependencies:\n  apm:\n    - ./fixture-skill\nincludes: auto" + suffix)
    source = stage / "fixture-skill"
    source.mkdir()
    (source / "SKILL.md").write_text("---\nname: fixture-skill\ndescription: Inert local fixture.\n---\nDo nothing.\n")
    run([apm, "lifecycle", "trust"], stage, env)
    run([apm, "install", "--no-trust-bin"], stage, env)
    sync(stage, env, check=True)
    assert_discovery(stage, {".agents/skills": ("fixture-skill",), ".claude/skills": ("fixture-skill",)})
    external_before = (stage / ".agents/skills/fixture-skill/SKILL.md").read_bytes()
    # A no-op update may skip post-update. Missing repo-owned files must be
    # detectable/recoverable even when the command itself returned success.
    victim = stage / ".agents/skills/starting-work"
    shutil.rmtree(victim)
    run([apm, "update"], stage, env)
    drift = subprocess.run(["node", "scripts/sync-repo-skills.mjs", "--check"], cwd=stage,
                           env=env, capture_output=True, text=True, timeout=30)
    if not victim.exists():
        assert drift.returncode == 1 and "starting-work" in drift.stderr, drift
        print("No-op update did not restore missing repo skill; explicit check detected drift.")
    else:
        assert drift.returncode == 0, drift
        print("No-op update restored the repo skill through lifecycle.")
    sync(stage, env)
    sync(stage, env, check=True)
    assert (stage / ".agents/skills/fixture-skill/SKILL.md").read_bytes() == external_before
    print("Lifecycle install and no-op update recovery: pass.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apm", default="apm", help="Path to the CLI under qualification")
    parser.add_argument("--lifecycle-only", action="store_true", help="Offline local-only fixture")
    args = parser.parse_args()
    apm = shutil.which(args.apm)
    if not apm:
        parser.error(f"APM executable not found: {args.apm}")
    with TemporaryDirectory(prefix="orkworks-workspace-skills-") as temporary:
        base = Path(temporary)
        qualify_lifecycle(base / "lifecycle", apm)
        if not args.lifecycle_only:
            qualify_pinned_install(base / "pinned", apm)


if __name__ == "__main__":
    main()

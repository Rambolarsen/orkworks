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
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory


ROOT = Path(__file__).resolve().parent.parent
TARGETS = (".agents/skills", ".claude/skills", ".github/skills")
SUPERPOWERS = ("brainstorming", "diagnosing-superpowers", "dispatching-parallel-agents",
               "executing-plans", "finishing-a-development-branch", "receiving-code-review",
               "requesting-code-review", "subagent-driven-development", "systematic-debugging",
               "test-driven-development", "using-git-worktrees", "using-superpowers",
               "verification-before-completion", "writing-plans", "writing-skills")
SHARED_EXTERNAL = SUPERPOWERS + ("rust-skills", "codebase-design", "grilling",
                                "improve-codebase-architecture", "context-engineering",
                                "doubt-driven-development")
PONYTAIL = ("ponytail", "ponytail-audit", "ponytail-debt", "ponytail-gain",
            "ponytail-help", "ponytail-review")


ADDY_SKILLS = ("context-engineering", "doubt-driven-development")
REVIEW_ROLES = ("code-reviewer", "security-auditor", "test-engineer", "web-performance-auditor")
ROLE_TARGETS = {".claude/agents": ".md", ".codex/agents": ".toml",
                ".github/agents": ".agent.md", ".opencode/agents": ".md"}


def assert_addy_manifest(manifest):
    blocks = re.findall(r"(?m)^    - .*addyosmani/agent-skills[^\n]*(?:\n      [^\n]*)*", manifest)
    matches = [re.fullmatch(r"    - git: addyosmani/agent-skills\n"
                            r"      path: skills/([a-z-]+)\n"
                            r"      ref: ([0-9a-f]{40})", block) for block in blocks]
    assert all(matches), "Addy must use standalone pinned skills, without native plugin delivery"
    assert sorted(match[1] for match in matches) == sorted(ADDY_SKILLS), "missing or duplicate Addy skills"
    assert len({match[2] for match in matches}) == 1, "Addy skills must share one immutable pin"
    return "\n".join(blocks)


def assert_review_roles(stage, *, local=True):
    for target, suffix in ROLE_TARGETS.items():
        expected = {name + suffix for name in REVIEW_ROLES}
        actual = {path.name for path in (stage / target).glob("*") if path.is_file()}
        assert actual == expected, (target, "missing", sorted(expected - actual), "unexpected", sorted(actual - expected))
        if local:
            for name in REVIEW_ROLES:
                role = (stage / target / (name + suffix)).read_text()
                assert "Report findings to the owning session; do not launch another coding harness." in role, (target, name, "local role not deployed")


def assert_addy_support(stage):
    for target in (".agents/skills", ".claude/skills"):
        for relative in ("context-engineering/references/shared/agent-first-clis.md",
                         "doubt-driven-development/references/shared/orchestration-patterns.md"):
            assert (stage / target / relative).is_file(), (target, relative)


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


def assert_committed_claude_settings(stage):
    settings = json.loads((stage / ".claude/settings.json").read_text(encoding="utf-8"))
    hooks = settings["hooks"]
    assert "SessionStart" not in hooks, "obsolete Claude automatic bootstrap registration"
    commands = {hook["command"] for group in hooks["Stop"] for hook in group["hooks"]}
    assert commands == {'bash "$CLAUDE_PROJECT_DIR/scripts/doc-check.sh"',
                        'bash "$CLAUDE_PROJECT_DIR/.claude/hooks/worktree-check.sh" --current'}, "repository Stop hooks changed"
    return settings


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


def superpowers_manifest(manifest):
    prefix, remainder = manifest.split("dependencies:\n", 1)
    dependencies, suffix = remainder.split("includes: auto", 1)
    entries = [line for line in dependencies.splitlines()
               if "obra/superpowers" in line and not line.lstrip().startswith("#")]
    matches = [re.fullmatch(r"    - obra/superpowers/skills/([a-z-]+)#([0-9a-f]{40})(?: #.*)?", line)
               for line in entries]
    assert all(matches), "Superpowers must use standalone skill paths, never the root plugin"
    assert sorted(match[1] for match in matches) == sorted(SUPERPOWERS), "missing or duplicate Superpowers skills"
    assert len({match[2] for match in matches}) == 1, "Superpowers skills must share one immutable pin"
    return prefix + "dependencies:\n  apm:\n" + "\n".join(entries) + "\nincludes: auto" + suffix


def assert_superpowers_delivery(stage):
    assert_discovery(stage, {target: SUPERPOWERS for target in (".agents/skills", ".claude/skills")})
    # Main skill docs and the nested final-review reference contain sibling
    # links as well as local support links. They must resolve to deployed copies.
    for target in (".agents/skills", ".claude/skills"):
        root = (stage / target).resolve()
        documents = [root / name / "SKILL.md" for name in SUPERPOWERS]
        documents.append(root / "subagent-driven-development/references/final-review.md")
        for doc in documents:
            for link in re.findall(r"\]\(([^)\s]+)\)", doc.read_text()):
                path = link.split("#", 1)[0]
                if not path or re.match(r"[\w-]+:|/", path):
                    continue
                resolved = (doc.parent / path).resolve()
                assert root in resolved.parents and resolved.is_file(), (doc, link, resolved)
        for support in ("executing-plans/scripts/task-start", "executing-plans/scripts/task-done",
                        "subagent-driven-development/scripts/sdd-workspace",
                        "subagent-driven-development/scripts/task-brief",
                        "subagent-driven-development/scripts/review-package",
                        "brainstorming/scripts/start-server.sh"):
            assert (root / support).is_file(), (target, support)


def assert_no_automatic_plugin_output(stage, opencode):
    # Fresh, isolated project: no third-party automatic hook/plugin delivery.
    for directory in (".claude/hooks", ".codex/hooks", ".github/hooks", ".opencode/plugins",
                      ".agents/plugins", ".claude/plugins", ".codex/plugins"):
        assert not any(path.is_file() for path in (stage / directory).rglob("*")), directory
    for config in (".claude/settings.json", ".codex/hooks.json", ".github/copilot/settings.json"):
        path = stage / config
        if path.exists():
            data = json.loads(path.read_text())
            assert not any(data.get(key) for key in ("hooks", "enabledPlugins", "plugins")), config
    assert (stage / "opencode.json").read_bytes() == opencode, "OpenCode plugin configuration changed"


def qualify_superpowers(base, apm):
    stage, env = stage_fixture(base)
    manifest = superpowers_manifest((stage / "apm.yml").read_text())
    (stage / "apm.yml").write_text(manifest)
    opencode = (stage / "opencode.json").read_bytes()
    env["APM_NO_SCRIPTS"] = "1"
    run([apm, "install", "--no-trust-bin"], stage, env)
    assert (stage / "apm.yml").read_text() == manifest, "install changed the skill-only manifest"
    assert_superpowers_delivery(stage)
    assert_no_automatic_plugin_output(stage, opencode)
    run([apm, "audit", "--ci"], stage, env)
    before = external_snapshot(stage)
    sync(stage, env)
    sync(stage, env, check=True)
    after = external_snapshot(stage)
    assert all(after.get(path) == digest for path, digest in before.items()), "sync modified external skills"
    print("Superpowers: 15 skill-only dependencies, deployed references, no hook/plugin output, audit and repo sync passed.")


def assert_exact_external_inventory(stage):
    expected = {".agents/skills": set(SHARED_EXTERNAL + PONYTAIL),
                ".claude/skills": set(SHARED_EXTERNAL), ".github/skills": set()}
    for target, names in expected.items():
        actual = {path.parent.name for path in (stage / target).glob("*/SKILL.md") if path.is_file()}
        assert actual == names, (target, "missing", sorted(names - actual), "unexpected", sorted(actual - names))


def assert_selected_skill_support(stage):
    for target in (".agents/skills", ".claude/skills"):
        root = stage / target
        rust = root / "rust-skills"
        index = (rust / "SKILL.md").read_text()
        declared = re.search(r"(\d+) rules across \d+ categories", index)
        linked = set(re.findall(r"\]\(rules/([^\s)]+\.md)\)", index))
        installed = {path.name for path in (rust / "rules").glob("*.md") if path.is_file()}
        assert declared and len(linked) == int(declared[1]) and linked == installed, (target, "Rust rule coverage", len(linked), len(installed))
        for path in ("codebase-design/DEEPENING.md", "codebase-design/DESIGN-IT-TWICE.md",
                     "improve-codebase-architecture/HTML-REPORT.md"):
            assert (root / path).is_file(), (target, path)


def assert_ponytail_manifest(manifest):
    blocks = re.findall(r"(?m)^    - git: DietrichGebert/ponytail[^\n]*(?:\n      [^\n]*)*", manifest)
    matches = [re.fullmatch(r"    - git: DietrichGebert/ponytail\n"
                            r"      path: skills/([a-z-]+)\n"
                            r"      ref: ([0-9a-f]{40})\n"
                            r"      targets: \[copilot, opencode\]", block) for block in blocks]
    assert all(matches), "Ponytail must use standalone pinned skills for Copilot/OpenCode only"
    assert sorted(match[1] for match in matches) == sorted(PONYTAIL), "missing or duplicate Ponytail skills"
    assert len({match[2] for match in matches}) == 1, "Ponytail skills must share one immutable pin"


def qualify_pinned_install(base, apm):
    stage, env = stage_fixture(base)
    manifest = (stage / "apm.yml").read_bytes()
    assert_ponytail_manifest(manifest.decode())
    assert_addy_manifest(manifest.decode())
    shutil.copytree(ROOT / ".apm/agents", stage / ".apm/agents")
    opencode = (stage / "opencode.json").read_bytes()
    env["APM_NO_SCRIPTS"] = "1"
    run([apm, "install", "--no-trust-bin"], stage, env)
    assert (stage / "apm.yml").read_bytes() == manifest, "install rewrote the pinned manifest"
    assert (stage / "apm.lock.yaml").is_file(), "missing resolved lockfile"
    assert_discovery(stage, {".agents/skills": SHARED_EXTERNAL + PONYTAIL,
                             ".claude/skills": SHARED_EXTERNAL})
    assert_exact_external_inventory(stage)
    assert_selected_skill_support(stage)
    assert_addy_support(stage)
    assert_review_roles(stage)
    assert_no_automatic_plugin_output(stage, opencode)
    run([apm, "audit", "--ci"], stage, env)
    before = external_snapshot(stage)
    assert before, "no external skill files"
    run(["bash", "scripts/repair-codex-session-start-hooks.sh"], stage, env)
    sync(stage, env)
    sync(stage, env, check=True)
    after = external_snapshot(stage)
    assert all(after.get(path) == digest for path, digest in before.items()), "sync modified external skills"
    print("Pinned install: external skills preserved; repository skills synced across all configured paths.")


def qualify_addy_migration(base, apm):
    stage, env = stage_fixture(base)
    manifest = (stage / "apm.yml").read_text()
    prefix, remainder = manifest.split("dependencies:\n", 1)
    _, suffix = remainder.split("includes: auto", 1)
    prefix += "dependencies:\n  apm:\n"
    suffix = "\nincludes: auto" + suffix
    # Recreate 0.6.13, then remove its old deployment claims before adopting local roles.
    old = ("    - git: addyosmani/agent-skills#aeac41d4d005999432bb7312f7ff06383a91d59d\n"
           "      skills:\n        - context-engineering\n        - doubt-driven-development")
    (stage / "apm.yml").write_text(prefix + old + suffix)
    opencode = (stage / "opencode.json").read_bytes()
    env["APM_NO_SCRIPTS"] = "1"
    run([apm, "install", "--no-trust-bin"], stage, env)
    assert_review_roles(stage, local=False)
    assert_discovery(stage, {target: ADDY_SKILLS for target in TARGETS[:2]})
    # Direct replacement rendered the roles but left their old dependency ownership
    # in the audit ledger. Use the supported uninstall path, not force or hand edits.
    run([apm, "uninstall", "addyosmani/agent-skills"], stage, env)
    for target, extension in ROLE_TARGETS.items():
        assert not any((stage / target / (name + extension)).exists() for name in REVIEW_ROLES), target
    for target in TARGETS[:2]:
        assert not any((stage / target / name / "SKILL.md").exists() for name in ADDY_SKILLS), target
    candidate = prefix + assert_addy_manifest(manifest) + suffix
    (stage / "apm.yml").write_text(candidate)
    shutil.copytree(ROOT / ".apm/agents", stage / ".apm/agents")
    # CI defaults to a frozen lockfile; this fixture deliberately changes the manifest.
    run([apm, "install", "--no-frozen", "--no-trust-bin"], stage, env)
    assert (stage / "apm.yml").read_text() == candidate
    assert_review_roles(stage)
    assert_discovery(stage, {target: ADDY_SKILLS for target in TARGETS[:2]})
    assert_addy_support(stage)
    assert_no_automatic_plugin_output(stage, opencode)
    run([apm, "audit", "--ci"], stage, env)
    print("Addy 0.6.13 migration: prior deployment uninstalled; both skills and all four project-owned roles adopted without force.")


def qualify_lifecycle(base, apm):
    stage, env = stage_fixture(base)
    settings_path = stage / ".claude/settings.json"
    settings_path.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(ROOT / ".claude/settings.json", settings_path)
    committed_settings = assert_committed_claude_settings(stage)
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
    assert assert_committed_claude_settings(stage) == committed_settings, "APM install changed committed Claude settings"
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
    assert assert_committed_claude_settings(stage) == committed_settings, "APM changed committed Claude settings"
    print("Lifecycle install and no-op update recovery; committed Claude settings preserved: pass.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apm", default="apm", help="Path to the CLI under qualification")
    scope = parser.add_mutually_exclusive_group()
    scope.add_argument("--lifecycle-only", action="store_true", help="Offline local-only fixture")
    scope.add_argument("--superpowers-only", action="store_true", help="Isolated Superpowers package qualification")
    args = parser.parse_args()
    apm = shutil.which(args.apm)
    if not apm:
        parser.error(f"APM executable not found: {args.apm}")
    with TemporaryDirectory(prefix="orkworks-workspace-skills-") as temporary:
        base = Path(temporary)
        if args.superpowers_only:
            qualify_superpowers(base / "superpowers", apm)
        else:
            qualify_lifecycle(base / "lifecycle", apm)
            if not args.lifecycle_only:
                qualify_pinned_install(base / "pinned", apm)
                qualify_addy_migration(base / "addy-migration", apm)


if __name__ == "__main__":
    main()

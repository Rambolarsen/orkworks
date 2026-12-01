import { mkdtemp, mkdir, realpath, rm, writeFile } from "node:fs/promises";
import { createHash, randomUUID } from "node:crypto";
import assert from "node:assert/strict";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { execFileSync } from "node:child_process";

// Run from a disposable directory containing the verified 0.3.332 SDK.
// The SDK is imported only after redirecting its saved-session directory.
const root = await realpath(await mkdtemp(join(tmpdir(), "orkworks-claude-saved-")));
process.env.CLAUDE_CONFIG_DIR = join(root, "profile");

try {
  const { getSessionMessages, listSubagents, getSubagentMessages } =
    await import("@anthropic-ai/claude-agent-sdk");
  const workspace = join(root, "original");
  const other = join(root, "other");
  const linked = join(root, "linked");
  const collisionSource = join(root, "collision-a");
  const collisionSelected = join(root, "collision_a");
  await mkdir(workspace);
  await mkdir(other);
  await mkdir(collisionSource);
  await mkdir(collisionSelected);
  const git = (...args) => execFileSync("git", ["-C", workspace, ...args], { stdio: "pipe" });
  git("init", "-q");
  git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
      "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "Fixture");
  git("worktree", "add", "-q", "--detach", linked);

  const parent = "83f86559-ade7-4e52-aae0-fe34560f9fcb";
  const outsider = "83f86559-ade7-4e52-aae0-fe34560f9fcc";
  const linkedId = "83f86559-ade7-4e52-aae0-fe34560f9fcd";
  const missingId = "83f86559-ade7-4e52-aae0-fe34560f9fce";
  const collisionId = "83f86559-ade7-4e52-aae0-fe34560f9fcf";
  const makeRow = (cwd, sessionId, type, content, predecessor, extra = {}) => ({
    type, cwd, sessionId, uuid: randomUUID(), parentUuid: predecessor?.uuid ?? null,
    timestamp: "2026-11-30T00:00:00.000Z", version: "2.1.332",
    isSidechain: false, message: { role: type, content, ...(type === "assistant" ?
      { id: "msg_fixture_" + randomUUID(), stop_reason: "end_turn", type: "message" } : {}) },
    ...extra,
  });
  const project = dir => join(root, "profile", "projects", dir.replace(/[^a-zA-Z0-9]/g, "-"));
  const save = async (file, rows) => writeFile(file, rows.map(row => JSON.stringify(row)).join("\n") + "\n");
  const agent = (id, toolId, state = "complete") => ({ id, toolId, state });
  const requested = [agent("a0101", "toolu_review_a"), agent("a0102", "toolu_review_b"),
                     agent("a0103", "toolu_unrelated"), agent("a0104", undefined),
                     agent("a0105", "toolu_review_b", "incomplete"),
                     agent("a0106", "toolu_interrupted", "interrupted"),
                     agent("a0107", "toolu_review_b")];
  const digest = text => createHash("sha256").update(text).digest("hex");
  const candidateApprovalDigests = ["Plan revision A\n", "Plan revision B\n"].map(digest);
  const saveSession = async (dir, sessionId, agents) => {
    const folder = project(dir);
    const subagents = join(folder, sessionId, "subagents");
    await mkdir(subagents, { recursive: true });
    const parentRows = [];
    const distinct = new Map(agents.filter(item => item.toolId && item.state !== "incomplete")
      .map(item => [item.toolId, item]));
    const calls = [...distinct.values()];
    if (dir === workspace) {
      calls.splice(1, 0, agent("a0102", "toolu_initial_b"));
    }
    for (const item of calls) {
      const ask = makeRow(dir, sessionId, "user", "Review plan.md", parentRows.at(-1));
      const call = makeRow(dir, sessionId, "assistant", [{
        type: "tool_use", name: "Agent", id: item.toolId,
        input: { description: "Fixture", prompt: "Review plan.md",
          ...(item.toolId === "toolu_review_b" ? { resume: "a0102" } : {}) },
      }], ask);
      const result = makeRow(dir, sessionId, "user", [{
        type: "tool_result", tool_use_id: item.toolId,
        ...(item.state === "interrupted" ? { is_error: true } : {}),
        content: item.state === "interrupted" ? "Interrupted" : "Fixture completion",
      }], call);
      parentRows.push(ask, call, result);
    }
    await save(join(folder, sessionId + ".jsonl"), parentRows);
    for (const item of agents) {
      const stem = join(subagents, "agent-" + item.id);
      const prompt = makeRow(dir, sessionId, "user", "Synthetic review", null,
        { isSidechain: true, agentId: item.id });
      const report = makeRow(dir, sessionId, "assistant", [{type:"text", text:"Fixture report " + item.id}], prompt,
        { isSidechain: true, agentId: item.id,
          ...(item.state === "interrupted" ? { interruptedByShutdown: true } : {}) });
      const rows = item.state === "incomplete" ? [prompt] : [prompt, report];
      if (item.id === "a0102") {
        const resumed = makeRow(dir, sessionId, "user", "Synthetic resume", report,
          { isSidechain: true, agentId: item.id });
        rows.push(resumed, makeRow(dir, sessionId, "assistant", [{type:"text", text:"Resumed report"}], resumed,
          { isSidechain: true, agentId: item.id }));
      }
      await save(stem + ".jsonl", rows);
      if (item.toolId) await writeFile(stem + ".meta.json", JSON.stringify({toolUseId:item.toolId}));
    }
  };
  await saveSession(workspace, parent, requested);
  await saveSession(other, outsider, [agent("a0201", "toolu_other")]);
  await saveSession(linked, linkedId, [agent("a0301", "toolu_linked")]);
  // The SDK's project directory key substitutes '-' for both separators here.
  // Save only under the source directory and explicitly select the other one.
  assert.notEqual(await realpath(collisionSource), await realpath(collisionSelected));
  assert.equal(project(collisionSource), project(collisionSelected));
  await saveSession(collisionSource, collisionId, [agent("a0401", "toolu_collision")]);

  const info = messages => messages.map(({type, parent_tool_use_id, session_id, interruptedByShutdown}) =>
    ({type, parent_tool_use_id, session_id, ...(interruptedByShutdown ? {interruptedByShutdown} : {})}));
  const children = {};
  for (const item of requested) {
    children[item.id] = info(await getSubagentMessages(parent, item.id, { dir: workspace }));
  }
  const parentBlocks = (await getSessionMessages(parent, {dir:workspace})).flatMap(
    ({message}) => Array.isArray(message.content) ? message.content : []);
  const savedExcerpts = (await getSubagentMessages(parent, "a0101", {dir:workspace})).flatMap(
    ({message}) => Array.isArray(message.content) ? message.content : []);
  const report = {
    platform: process.platform, arch: process.arch, node: process.version,
    candidateApprovalDigests,
    mainToolUseIds: parentBlocks.filter(block => block.type === "tool_use").map(
      ({id, input}) => ({id, resume: input.resume ?? null, hasRevisionDigest: Object.hasOwn(input, "digest")})),
    mainToolResults: parentBlocks.filter(block => block.type === "tool_result").map(
      ({tool_use_id, is_error}) => ({tool_use_id, failed: is_error === true})),
    listed: (await listSubagents(parent, {dir:workspace})).sort(), children,
    linkedViaSelected: {
      parent: (await getSessionMessages(linkedId, {dir:workspace})).length,
      ids: await listSubagents(linkedId, {dir:workspace}),
      child: (await getSubagentMessages(linkedId, "a0301", {dir:workspace})).length,
    },
    collidingProject: {
      parent: (await getSessionMessages(collisionId, {dir:collisionSelected})).length,
      ids: await listSubagents(collisionId, {dir:collisionSelected}),
      child: (await getSubagentMessages(collisionId, "a0401", {dir:collisionSelected})).length,
    },
    otherViaSelected: {
      parent: (await getSessionMessages(outsider, {dir:workspace})).length,
      ids: await listSubagents(outsider, {dir:workspace}),
      child: (await getSubagentMessages(outsider, "a0201", {dir:workspace})).length,
    },
    missing: (await getSubagentMessages(parent, "a0999", {dir:workspace})).length,
    missingParent: {
      parent: (await getSessionMessages(missingId, {dir:workspace})).length,
      ids: await listSubagents(missingId, {dir:workspace}),
      child: (await getSubagentMessages(missingId, "a0999", {dir:workspace})).length,
    },
    reportExcerpt: savedExcerpts.find(block => block.type === "text")?.text,
  };
  assert.deepEqual(report.otherViaSelected, { parent: 0, ids: [], child: 0 });
  assert.deepEqual(report.collidingProject, { parent: 3, ids: ["a0401"], child: 2 });
  assert.deepEqual(report.linkedViaSelected, { parent: 3, ids: ["a0301"], child: 2 });
  assert.equal(report.missing, 0);
  assert.deepEqual(report.missingParent, { parent: 0, ids: [], child: 0 });
  assert.equal(report.reportExcerpt, "Fixture report a0101");
  assert.ok(children.a0104.every(row => row.parent_tool_use_id === null));
  assert.deepEqual(children.a0105.map(row => row.type), ["user"]);
  assert.ok(children.a0106.at(-1).interruptedByShutdown);
  assert.ok(report.mainToolResults.some(row => row.tool_use_id === "toolu_interrupted" && row.failed));
  const completed = id => Object.keys(children).filter(child =>
    children[child].some(row => row.type === "assistant" && row.parent_tool_use_id === id));
  assert.deepEqual(completed("toolu_review_a"), ["a0101"]);
  assert.deepEqual(completed("toolu_review_b"), ["a0102", "a0107"]);
  assert.deepEqual(completed("toolu_initial_b"), []);
  assert.deepEqual(children.a0102.map(row => row.parent_tool_use_id), Array(4).fill("toolu_review_b"));
  assert.ok(report.mainToolUseIds.every(row => !row.hasRevisionDigest));
  console.log(JSON.stringify(report, null, 2));
} finally {
  await rm(root, { recursive: true, force: true });
}

import assert from "node:assert/strict";
import { fork, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync } from "node:fs";
import net from "node:net";
import path from "node:path";
import test from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const executable = path.resolve(
  process.env.ORKWORKS_HARMLESS_LAUNCHER ?? "claude-harmless-launcher.exe",
);

const helper = process.argv[2];
const runningTests = helper !== "--owner-helper" && helper !== "--peer-helper";

if (runningTests) test("the native harmless launcher fixture is available", {
  skip: process.platform !== "win32" && !process.env.ORKWORKS_HARMLESS_LAUNCHER,
}, () => {
  assert.ok(existsSync(executable), "compile the harmless launcher before testing");
});

function windowsTest(name, body) {
  if (runningTests) test(name, { skip: process.platform !== "win32", timeout: 35_000 }, body);
}

function start(t, args) {
  const child = spawn(executable, args, {
    // The controller-death case needs the launcher to outlive libuv's
    // kill-on-close Job for non-detached Windows children.
    detached: helper === "--owner-helper",
    windowsHide: true,
    env: process.env.SystemRoot ? { SystemRoot: process.env.SystemRoot } : {},
  });
  child.stdin.on("error", () => {});
  const exited = new Promise((resolve) => {
    child.once("error", (error) => resolve({ error }));
    child.once("close", (code, signal) => resolve({ code, signal }));
  });
  t.after(() => child.kill());
  return { child, exited };
}

function collect(stream) {
  const chunks = [];
  stream.on("data", (chunk) => chunks.push(chunk));
  return () => Buffer.concat(chunks);
}

function lines(stream) {
  let buffered = "";
  const complete = [];
  stream.setEncoding("ascii");
  stream.on("data", (chunk) => {
    buffered += chunk;
    let end;
    while ((end = buffered.indexOf("\n")) >= 0) {
      complete.push(buffered.slice(0, end));
      buffered = buffered.slice(end + 1);
    }
  });
  return async () => {
    const end = Date.now() + 12_000;
    while (!complete.length && Date.now() < end) await delay(10);
    assert.ok(complete.length, "expected a complete protocol receipt");
    return complete.shift();
  };
}

async function connect(name) {
  const end = Date.now() + 6_000;
  do {
    const socket = net.createConnection(name);
    const connected = await new Promise((resolve) => {
      socket.once("connect", () => resolve(true));
      socket.on("error", () => resolve(false));
    });
    if (connected) return socket;
    socket.destroy();
    await delay(20);
  } while (Date.now() < end);
  assert.fail("the local controller could not connect to the launcher");
}

function startHelper(t, mode, argument) {
  const helper = fork(fileURLToPath(import.meta.url), [mode, argument], {
    windowsHide: true,
    stdio: ["ignore", "ignore", "ignore", "ipc"],
    execArgv: [],
  });
  t.after(() => helper.kill());
  return helper;
}

async function attempt(t, mode, {
  holdStdout = false, observe = false, observerPid = 0, unrelatedPeer = false,
} = {}) {
  const token = randomBytes(16).toString("hex");
  const observer = observe ? start(t, ["--observe"]) : undefined;
  const observerLine = observer && lines(observer.child.stdout);
  const { child, exited } = start(t, [
    "--run", mode, String(process.pid), token, String(observer?.child.pid ?? observerPid),
  ]);
  const stdout = holdStdout ? undefined : collect(child.stdout);
  const stderr = collect(child.stderr);
  const pipe = "\\\\.\\pipe\\orkworks-harmless-" + token;
  if (unrelatedPeer) {
    const other = startHelper(t, "--peer-helper", pipe);
    const code = await new Promise((resolve, reject) => {
      other.once("error", reject);
      other.once("exit", resolve);
    });
    assert.equal(code, 0, "the unrelated process must receive no control receipt");
  }
  const socket = await connect(pipe);
  t.after(() => socket.destroy());
  const next = lines(socket);
  socket.write("H");
  const ready = await next();
  const match = new RegExp("^ready " + token + " (\\d+) (\\d+)(?: (\\d+) (\\d+) (\\d+))?$").exec(ready);
  assert.ok(match, "expected same-attempt readiness with two process witnesses: " + ready);
  assert.notEqual(match[1], match[2]);

  if (observer) {
    assert.ok(match[3] && match[4] && match[5], "expected original process handles in the observer");
    observer.child.stdin.end([child.pid, ...match.slice(1)].join(" ") + "\n");
    assert.equal(await observerLine(), "observing " + match[1] + " " + match[2]);
  }

  const witness = [child.pid, ...match.slice(1)].join(" ");
  return { token, child, exited, stdout, stderr, socket, next, observer, observerLine, witness };
}

const endFrame = Buffer.from([255, 255, 255, 255]);

function intentionalEof(run, data = Buffer.alloc(0)) {
  run.child.stdin.end(Buffer.concat([data, endFrame]));
}

async function receiptChallenge(run, expected) {
  const line = await run.next();
  const prefix = expected + " " + run.token + " root=1 descendant=1 active=0 ack=";
  assert.ok(line.startsWith(prefix), line);
  const challenge = line.slice(prefix.length);
  assert.match(challenge, /^[0-9a-f]{32}$/);
  return challenge;
}

async function acknowledge(run, expected) {
  run.socket.write("A" + await receiptChallenge(run, expected));
}

async function settlement(run, expected, status) {
  await acknowledge(run, expected);
  assert.deepEqual(await run.exited, { code: status, signal: null });
}

windowsTest("exchanges a binary frame and preserves the descendant's late final frame", async (t) => {
  const run = await attempt(t, "roundtrip");
  const frame = Buffer.from([5, 0, 0, 0, 0, 10, 13, 26, 255]);
  intentionalEof(run, frame);
  await settlement(run, "complete", 0);
  assert.deepEqual(run.stdout(), Buffer.concat([
    frame, Buffer.from([4, 0, 0, 0]), Buffer.from("late"),
  ]));
  assert.equal(run.stderr().toString(), "root\nlate\n");
});

windowsTest("a raw stdin break without owner authorization aborts", async (t) => {
  const run = await attempt(t, "roundtrip");
  run.child.stdin.end();
  await settlement(run, "input-broken", 11);
});

windowsTest("an incomplete end frame before raw EOF aborts", async (t) => {
  const run = await attempt(t, "hold");
  run.child.stdin.end(endFrame.subarray(0, 3));
  await settlement(run, "input-broken", 11);
});

windowsTest("data after the in-band end frame aborts", async (t) => {
  const run = await attempt(t, "hold");
  run.child.stdin.end(Buffer.concat([endFrame, Buffer.of(0)]));
  await settlement(run, "input-broken", 11);
});

windowsTest("owner cancellation settles a live descendant after normal root exit", async (t) => {
  const run = await attempt(t, "hold", { observe: true });
  intentionalEof(run);
  // The root waits for EOF and exits. The descendant emits this only after
  // waiting on the original root process handle, then remains live.
  const until = Date.now() + 3_000;
  while (!run.stderr().includes(Buffer.from("root-exited\n")) && Date.now() < until) {
    await delay(10);
  }
  assert.equal(run.stderr().toString(), "root\nroot-exited\n");
  run.socket.write("C");
  await settlement(run, "cancelled", 10);
  assert.equal(await run.observerLine(), "exited root=1 descendant=1 census=unavailable");
  assert.deepEqual(await run.observer.exited, { code: 0, signal: null });
});

windowsTest("cancellation settles while a raw stdout consumer is paused", async (t) => {
  const run = await attempt(t, "pressure", { holdStdout: true });
  const until = Date.now() + 3_000;
  while (!run.stderr().includes(Buffer.from("pressure\n")) && Date.now() < until) {
    await delay(10);
  }
  assert.equal(run.stderr().toString(), "root\npressure\n");
  run.socket.write("C");
  await acknowledge(run, "cancelled");
  run.child.stdout.resume();
  assert.deepEqual(await run.exited, { code: 10, signal: null });
});

windowsTest("a broken stdout consumer aborts the attempt", async (t) => {
  const run = await attempt(t, "roundtrip");
  run.child.stdout.destroy();
  const frame = Buffer.from([1, 0, 0, 0, 255]);
  run.child.stdin.write(frame);
  await settlement(run, "output-broken", 11);
});

windowsTest("output exhaustion settles the Job even while stdout is held", async (t) => {
  const run = await attempt(t, "excess", { holdStdout: true });
  await acknowledge(run, "output-excess");
  run.child.stdout.resume();
  assert.deepEqual(await run.exited, { code: 11, signal: null });
});

windowsTest("launcher death leaves two original process exit witnesses and no census receipt", async (t) => {
  const run = await attempt(t, "hold", { observe: true });
  run.child.kill();
  assert.equal(await run.observerLine(), "exited root=1 descendant=1 census=unavailable");
  assert.deepEqual(await run.observer.exited, { code: 0, signal: null });
});

windowsTest("arbitrary executable names are rejected before launch", async (t) => {
  const { exited } = start(t, ["--run", "cmd.exe", String(process.pid), "0".repeat(32), "0"]);
  assert.deepEqual(await exited, { code: 2, signal: null });
});

windowsTest("a prequeued acknowledgment cannot acknowledge an unread cancellation receipt", async (t) => {
  const run = await attempt(t, "hold");
  run.socket.write("CA");
  await receiptChallenge(run, "cancelled");
  assert.deepEqual(await run.exited, { code: 12, signal: null });
});

windowsTest("repeated cancellation does not acknowledge settlement", async (t) => {
  const run = await attempt(t, "hold");
  run.socket.write("CC");
  assert.deepEqual(await run.exited, { code: 12, signal: null });
});

windowsTest("controller death terminates the Job and the surviving launcher verifies the census", async (t) => {
  const observer = start(t, ["--observe"]);
  const next = lines(observer.child.stdout);
  const owner = startHelper(t, "--owner-helper", String(observer.child.pid));
  const witness = await new Promise((resolve, reject) => {
    owner.once("message", resolve);
    owner.once("error", reject);
    owner.once("close", () => reject(new Error("the controller helper exited before readiness")));
  });
  observer.child.stdin.end(witness + "\n");
  assert.match(await next(), /^observing \d+ \d+$/);
  owner.kill();
  assert.equal(await next(), "exited root=1 descendant=1 census=unavailable");
  assert.equal(await next(), "launcher-exit 13");
  assert.deepEqual(await observer.exited, { code: 0, signal: null });
});

windowsTest("an unrelated local process receives no cancellation authority", async (t) => {
  const run = await attempt(t, "hold", { unrelatedPeer: true });
  run.socket.write("C");
  await settlement(run, "cancelled", 10);
});

if (helper === "--owner-helper") {
  const run = await attempt({ after() {} }, "hold", { observerPid: Number(process.argv[3]) });
  process.send(run.witness);
}

if (helper === "--peer-helper") {
  const socket = await connect(process.argv[3]);
  let received = 0;
  socket.on("data", (chunk) => { received += chunk.length; });
  const closed = new Promise((resolve) => socket.once("close", resolve));
  socket.setTimeout(5_000, () => process.exit(3));
  socket.write("HC");
  await closed;
  process.exitCode = received === 0 ? 0 : 2;
}

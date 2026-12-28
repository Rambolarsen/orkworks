// A stand-in sidecar with one workspace per storage format. It keeps the read
// contract of step 6 in docs/superpowers/plans/2026-12-22-sqlite-activation.md: a
// SQLite workspace lists running sessions, plus the one named by `selected`, and
// serves the others as pages.
import { createHash } from "node:crypto";
import { createServer } from "node:http";

const CREATED = "2026-12-01T10:00:00Z";
const PAGE = 50;

function frame(value) {
  const bytes = Buffer.from(JSON.stringify(value));
  const header = bytes.length < 126
    ? Buffer.from([0x81, bytes.length])
    : Buffer.from([0x81, 126, bytes.length >> 8, bytes.length & 255]);
  return Buffer.concat([header, bytes]);
}

/** `state` is what the user organizes; a session runs while it is `active`. */
export function savedSession(id, state, label = id, facts = {}) {
  return { id, label, state, revision: 0, facts };
}

const token = session => `${session.id}@${session.revision}`;

function row(session) {
  const isRunning = session.state === "active";
  return {
    id: session.id, label: session.label, cwd: "/fixture/repo", created_at: CREATED,
    status: isRunning ? "running" : "ended", lifecycle: isRunning ? "alive" : "dead",
    lifecyclePhase: isRunning ? "active" : "ended", memoryState: isRunning ? "live" : "resumable",
    resumeStrategy: isRunning ? "none" : "exact", harnessId: "codex", harness: "codex",
    sessionState: session.state, sessionActionToken: token(session), summary: `Summary of ${session.label}`,
    ...session.facts,
  };
}

function summary(session, recency) {
  return {
    id: session.id, createdAt: CREATED, state: session.state, organizationRevision: String(session.revision),
    revision: "1", recency, title: session.label, summary: null, repository: "/fixture/repo", branch: session.facts.branch ?? "main",
    harness: "codex", model: "", nativeId: null, previewTruncated: false,
    ...(session.state === "active" ? { lifecyclePhase: "active" } : {}),
  };
}

function detail(session) {
  return {
    document: { id: session.id, createdAt: CREATED, metadataRevision: "1", label: session.label },
    recorded: {
      repository: "/fixture/repo", branch: "main", worktreeRoot: "/fixture/repo", harness: "codex", model: "",
      summary: null, outcome: null, createdAt: CREATED, lastActivityAt: CREATED, nativeId: null,
    },
    organization: { state: session.state, revision: String(session.revision) },
    availability: { worktree: "available", plan: "not_checked", replay: "available", nativeResume: "available", currentBranch: "main" },
    actions: { sessionState: session.state, sessionActionToken: token(session), favorited: false },
  };
}

export async function startPagedSidecar({ json, sql, opening, page }) {
  const workspaces = {
    "/json": { protocol: 1, sessions: json },
    "/sql": { protocol: 2, sessions: sql },
  };
  let current = "/json";
  let generation = 1;
  let isBroken = false;
  const sockets = new Set();
  const requests = [];
  const connections = new Map();

  const open = () => workspaces[current];
  const running = workspace => workspace.sessions.filter(session => session.state === "active");
  const listed = selected => (open().protocol === 1
    ? open().sessions
    : open().sessions.filter(session => session.state === "active" || session.id === selected)).map(row);

  function publish() {
    generation++;
    for (const [socket, stream] of connections) {
      if (stream.workspace !== current) continue;
      const base = stream.sequence++;
      if (stream.isPaged) {
        const live = running(open()).map((session, index) => summary(session, 1_000 - index));
        const ids = new Set(live.map(session => session.id));
        const removed = stream.ids.filter(id => !ids.has(id));
        stream.ids = [...ids];
        socket.write(frame({ version: 2, instance: stream.instance, reset: false, base, sequence: stream.sequence,
          changed: live, removed, history_changed: String(generation) }));
      } else {
        const rows = listed();
        const ids = new Set(rows.map(session => session.id));
        const removed = stream.ids.filter(id => !ids.has(id));
        stream.ids = [...ids];
        socket.write(frame({ version: 1, workspace: current, instance: stream.instance, generation: 1, base,
          sequence: stream.sequence, type: "sessions-delta", changed: rows, removed, order: [...ids] }));
      }
    }
  }

  function history(params) {
    const state = params.get("state") ?? "all";
    const text = (params.get("q") ?? "").toLowerCase();
    const matches = open().sessions
      .filter(session => session.state !== "active" && (state === "all" ? session.state !== "archived" : session.state === state))
      .filter(session => session.label.toLowerCase().includes(text));
    const from = Number(params.get("cursor") ?? 0);
    const rows = matches.slice(from, from + PAGE).map((session, index) => summary(session, 900_000 - from - index));
    const hasMore = from + PAGE < matches.length;
    return { rows, cursor: hasMore ? String(from + PAGE) : null, hasMore, generation: String(generation) };
  }

  const server = createServer(async (request, response) => {
    const url = new URL(request.url, "http://127.0.0.1");
    const reply = (status, body) => {
      response.writeHead(status, { "Content-Type": "application/json" });
      response.end(JSON.stringify(body));
    };
    let body = "";
    for await (const chunk of request) body += chunk;
    if (url.pathname === "/") {
      response.setHeader("Content-Type", "text/html");
      return response.end('<!doctype html><link rel="stylesheet" href="/fixture.css"><div id="root"></div><script src="/fixture.js"></script>');
    }
    if (url.pathname === "/fixture.js" || url.pathname === "/fixture.css") {
      response.setHeader("Content-Type", url.pathname.endsWith("js") ? "text/javascript" : "text/css");
      return response.end(page[url.pathname]);
    }
    if (url.pathname === "/fixture/open") {
      current = url.searchParams.get("workspace");
      for (const [socket, stream] of connections) if (stream.workspace !== current) socket.end();
      return reply(200, { sessionReadProtocol: open().protocol });
    }
    if (url.pathname === "/fixture/requests") return reply(200, requests);
    if (url.pathname === "/fixture/drop") {
      for (const socket of connections.keys()) socket.destroy();
      return reply(200, {});
    }
    if (url.pathname === "/fixture/break") {
      isBroken = url.searchParams.get("on") === "1";
      return reply(200, {});
    }
    if (url.pathname === "/fixture/end") {
      const session = open().sessions.find(session => session.id === url.searchParams.get("id"));
      Object.assign(session, { state: "closed", revision: session.revision + 1 });
      publish();
      return reply(200, {});
    }
    requests.push({ method: request.method, url: request.url, protocol: request.headers["x-orkworks-session-read-protocol"] ?? null, body });
    if (url.pathname === "/health") return reply(200, { status: "ok" });
    if (url.pathname === "/workspace/storage") {
      return reply(200, open().protocol === 1 ? { sessionReadProtocol: 1 } : { sessionReadProtocol: 2, opening });
    }
    const [, collection, name, action] = url.pathname.split("/").map(decodeURIComponent);
    if (collection === "harnesses" && !name) {
      const definition = { id: "codex", name: "Codex", retired: false, defaultModel: null, integration: null,
        launch: { kind: "command-template", command: "codex", args: [], modelPrefix: null } };
      const compatibility = { profile: null, sessionSignals: null, integration: null };
      return reply(200, { harnesses: [{ definition, origin: "builtin", compatibility }], documentRevision: null });
    }
    if (collection !== "sessions") return reply(404, {});
    if (isBroken) return reply(503, { reasonCode: "storage_busy" });
    const declared = (request.headers["x-orkworks-session-read-protocol"] ?? "").split(",");
    const isPagedRead = request.method === "GET" && !action && (!name || ["live", "history"].includes(name) || open().protocol === 2);
    if (isPagedRead && open().protocol === 2 && !declared.includes("2")) return reply(426, { reasonCode: "session_read_protocol_upgrade_required" });
    if (!name) return reply(200, listed(url.searchParams.get("selected")));
    if (open().protocol === 1 && isPagedRead) return reply(409, { reasonCode: "session_read_protocol_mismatch" });
    if (name === "live") return reply(200, { rows: running(open()).map((session, index) => summary(session, 1_000 - index)) });
    if (name === "history") return reply(200, history(url.searchParams));
    const session = open().sessions.find(session => session.id === name);
    if (!session) return reply(404, { reasonCode: "session_not_found" });
    if (request.method === "GET" && !action) return reply(200, detail(session));
    if (action === "workflow-observations") return reply(500, {});
    if (action === "state") {
      const asked = JSON.parse(body);
      if (asked.token !== token(session)) return reply(409, { error: "The session changed; refresh and try again." });
      if (asked.action === "delete") open().sessions = open().sessions.filter(other => other !== session);
      else Object.assign(session, { state: asked.action === "archive" ? "archived" : "closed", revision: session.revision + 1 });
      publish();
      return reply(200, null);
    }
    if (action === "resume") {
      Object.assign(session, { state: "active", revision: session.revision + 1 });
      publish();
      return reply(200, row(session));
    }
    if (action === "terminal-output") {
      return reply(200, { lines: [`Output of ${session.label}`], cols: 80, rows: 24 });
    }
    return reply(200, { entries: [] });
  });

  server.on("upgrade", (request, socket) => {
    sockets.add(socket);
    socket.on("close", () => { sockets.delete(socket); connections.delete(socket); });
    socket.on("error", () => socket.destroy());
    const url = new URL(request.url, "http://127.0.0.1");
    requests.push({ method: "WS", url: request.url, protocol: null, body: "" });
    if (url.pathname !== "/workspace/updates") return socket.destroy();
    const isDeclared = url.searchParams.get("sessionReadProtocol") === "2";
    if (isDeclared !== (open().protocol === 2)) return socket.end(`HTTP/1.1 ${isDeclared ? 409 : 426} Refused\r\n\r\n`);
    const accept = createHash("sha1").update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
    const isPaged = isDeclared && !url.searchParams.has("capability");
    const instance = `stream-${requests.length}`;
    const rows = isPaged ? running(open()) : listed();
    connections.set(socket, { workspace: current, isPaged, instance, sequence: 0, ids: rows.map(session => session.id) });
    socket.write(frame(isPaged
      ? { version: 2, instance, reset: true, sequence: 0, changed: rows.map((session, index) => summary(session, 1_000 - index)),
        removed: [], history_changed: String(generation) }
      : { version: 1, type: "snapshot", workspace: current, instance, generation: 1, sequence: 0, sessions: rows }));
    // Only a close comes from the renderer.
    socket.once("data", () => socket.end());
  });

  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${server.address().port}/`,
    async close() {
      for (const socket of sockets) socket.destroy();
      await new Promise(resolve => server.close(resolve));
    },
  };
}

import { realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";

const ROOT = "ahp-root://";
const INPUT_NEEDED = 1 << 4;
const IN_PROGRESS = 1 << 3;

function localPath(uri) {
  try {
    const url = new URL(uri);
    if (url.protocol !== "file:" || url.host) return null;
    const path = realpathSync.native(fileURLToPath(url));
    return process.platform === "win32" ? path.toLowerCase() : path;
  } catch { return null; }
}

function attention(status) {
  if (!Number.isInteger(status) || status < 0) return null;
  if ((status & (IN_PROGRESS | INPUT_NEEDED)) === (IN_PROGRESS | INPUT_NEEDED)) return "needs_you";
  if (status & IN_PROGRESS) return "working";
  return null;
}

export function createObserver({ hostId, workspaceRoot }) {
  const root = realpathSync.native(workspaceRoot);
  const selected = process.platform === "win32" ? root.toLowerCase() : root;
  let generation = 0;
  let freshness = "unavailable";
  let initialized = false;
  let catalogue = new Map();
  let pending = new Map();
  let notifications = [];
  let cursors = new Set();
  let expectedPageId = null;
  let alerts = [];
  const alerted = new Set();
  const messages = [];
  let requestId = 0;
  const send = (method, params, request = true) => {
    const id = request ? ++requestId : null;
    messages.push({ jsonrpc: "2.0", ...(request ? { id } : {}), method, params });
    return id;
  };
  const key = resource => `${hostId}\u0000${resource}`;
  const eligible = item => item?.provider === "copilot" &&
    typeof item.resource === "string" && item.resource.startsWith("ahp-session:/") &&
    Array.isArray(item.workingDirectories) && item.workingDirectories.length === 1 &&
    localPath(item.workingDirectories[0]) === selected;

  function reconcileAlerts() {
    const now = new Set([...catalogue.values()].filter(eligible)
      .filter(item => attention(item.status) === "needs_you").map(item => key(item.resource)));
    for (const value of now) if (!alerted.has(value)) alerts.push(value);
    for (const value of alerted) if (!now.has(value)) alerted.delete(value);
    for (const value of now) alerted.add(value);
  }

  function apply(notification) {
    if (notification?.params?.channel !== ROOT) return;
    const { method, params } = notification;
    if (method === "root/sessionAdded" && params.summary?.resource) {
      catalogue.set(params.summary.resource, params.summary);
    } else if (method === "root/sessionRemoved") {
      catalogue.delete(params.session);
    } else if (method === "root/sessionSummaryChanged") {
      const existing = catalogue.get(params.session);
      if (!existing || !params.changes || typeof params.changes !== "object") return;
      const { resource: _resource, provider: _provider, createdAt: _createdAt, ...changes } = params.changes;
      catalogue.set(params.session, { ...existing, ...changes });
    }
  }

  return {
    connect() {
      generation++;
      freshness = "refreshing";
      initialized = false;
      catalogue = new Map(); pending = new Map(); notifications = []; cursors = new Set(); alerts = [];
      expectedPageId = null;
      send("initialize", { channel: ROOT,
        protocolVersions: ["0.3.0"], clientId: "synthetic-read-only-observer", initialSubscriptions: [ROOT] });
      return generation;
    },
    acceptInitialize(receivedGeneration, negotiatedVersion) {
      if (receivedGeneration !== generation || freshness !== "refreshing" || initialized) return;
      if (negotiatedVersion !== "0.3.0") {
        freshness = "unavailable"; notifications = []; return;
      }
      initialized = true;
      expectedPageId = send("listSessions", { channel: ROOT, limit: 50 });
    },
    page(receivedGeneration, requestId, result) {
      if (receivedGeneration !== generation || freshness !== "refreshing" || !initialized) return;
      if (requestId !== expectedPageId) return;
      if (!Array.isArray(result?.items) || result.items.some(item => !item?.resource)) {
        freshness = "unavailable"; pending.clear(); return;
      }
      for (const item of result.items) pending.set(item.resource, item);
      if (result.nextCursor !== undefined && result.nextCursor !== null) {
        if (typeof result.nextCursor !== "string" || !result.nextCursor || cursors.has(result.nextCursor)) {
          freshness = "unavailable"; pending.clear(); return;
        }
        cursors.add(result.nextCursor);
        expectedPageId = send("listSessions", { channel: ROOT, limit: 50, cursor: result.nextCursor });
        return;
      }
      // Root notifications have no replay cursor or ordering proof relative to a page.
      if (notifications.length) {
        freshness = "unavailable"; pending.clear(); notifications = []; return;
      }
      catalogue = pending; pending = new Map();
      expectedPageId = null;
      freshness = "current";
      reconcileAlerts();
    },
    notification(receivedGeneration, item) {
      if (receivedGeneration !== generation || freshness === "unavailable") return;
      if (item?.params?.channel !== ROOT || !["root/sessionAdded", "root/sessionRemoved", "root/sessionSummaryChanged"].includes(item.method)) return;
      if (freshness === "refreshing") { notifications.push(item); return; }
      apply(item);
      reconcileAlerts();
    },
    expire(receivedGeneration) {
      if (receivedGeneration !== generation || freshness !== "refreshing") return;
      freshness = "unavailable";
      pending.clear(); notifications = [];
    },
    disconnect() {
      generation++;
      freshness = "unavailable";
      initialized = false;
      catalogue.clear(); pending.clear(); notifications = []; alerts = [];
      expectedPageId = null;
    },
    close() {
      send("unsubscribe", { channel: ROOT }, false);
      this.disconnect();
    },
    snapshot() {
      const sessions = freshness === "current" ? [...catalogue.values()].filter(eligible)
        .map(item => ({ key: key(item.resource), attention: attention(item.status) }))
        .filter(item => item.attention !== null).sort((a, b) => a.key.localeCompare(b.key)) : [];
      const result = { freshness, sessions, alerts };
      alerts = [];
      return result;
    },
    outbound() { return messages; },
  };
}

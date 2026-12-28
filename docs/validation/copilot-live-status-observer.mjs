import { openSync, writeSync, closeSync } from "node:fs";

const MAX_EVENTS = 128;
const MAX_PENDING = 32;
const REQUEST_KINDS = ["permission", "user_input", "elicitation"];
export const EVENT_TYPES = Object.freeze([
  "assistant.turn_start", "assistant.turn_end", "session.idle", "abort",
  "session.start", "session.resume", "session.shutdown",
  "subagent.started", "subagent.completed", "subagent.failed",
  "command.queued", "command.completed", "hook.start", "hook.end",
  ...REQUEST_KINDS.flatMap(kind => [kind + ".requested", kind + ".completed"]),
]);
const eventTypes = new Set(EVENT_TYPES);
const STOP_REASONS = new Set([
  "invalid-session-id", "identity-changed", "session-replaced", "session-ended",
  "invalid-request-id", "duplicate-request", "unmatched-completion",
  "idle-with-pending-request", "event-limit", "pending-limit",
  "deadline", "subscription-failed", "subscription-race", "receipt-failed", "misrouted-event",
]);
const boundedId = value => typeof value === "string" && value.length > 0 && value.length <= 256;

// Diagnostic-only summary. Request identifiers are temporary correlation keys,
// not receipt fields; no event data other than IDs and the idle abort flag is read.
export function createObserver(sessionId, write, onStop = () => {}) {
  const pending = new Set();
  let sequence = 0;
  let stopped = false;
  const record = (type, fields = {}) => write({ sequence: sequence++, type, ...fields });
  function stop(reason) {
    if (stopped) return;
    stopped = true;
    pending.clear();
    try {
      record("stopped", { reason: STOP_REASONS.has(reason) ? reason : "subscription-failed" });
    } finally {
      onStop();
    }
  }
  if (!boundedId(sessionId)) stop("invalid-session-id");
  else record("ready");

  function observe(event, currentSessionId) {
    if (stopped) return;
    if (currentSessionId !== sessionId ||
        (event?.sessionId !== undefined && event.sessionId !== sessionId)) {
      return stop("identity-changed");
    }
    const type = event?.type;
    if (!eventTypes.has(type)) return;
    if (type === "session.start" || type === "session.resume") return stop("session-replaced");
    if (type === "session.shutdown") return stop("session-ended");
    if (sequence > MAX_EVENTS) return stop("event-limit");
    const [kind, phase] = type.split(".");
    if (REQUEST_KINDS.includes(kind)) {
      const id = event.data?.requestId;
      if (!boundedId(id)) return stop("invalid-request-id");
      const key = kind + ":" + id;
      if (phase === "requested") {
        if (pending.has(key)) return stop("duplicate-request");
        if (pending.size === MAX_PENDING) return stop("pending-limit");
        pending.add(key);
        record(type, { correlation: "opened", pending: pending.size });
      } else {
        if (!pending.delete(key)) return stop("unmatched-completion");
        record(type, { correlation: "matched", pending: pending.size });
      }
      return;
    }
    if (type === "session.idle") {
      if (pending.size) return stop("idle-with-pending-request");
      const aborted = event.data?.aborted;
      record(type, { pending: 0, ...(typeof aborted === "boolean" ? { aborted } : {}) });
    } else {
      record(type);
    }
  }
  return { observe, stop, get stopped() { return stopped; } };
}

// Use only the SDK's event subscription method. A receipt is ready only after
// all subscriptions are installed; early/replayed callbacks invalidate the trial.
export function attachObserver(session, write) {
  const unsubscribes = [];
  let registering = true;
  let ready;
  const observer = createObserver(session.sessionId, row => {
    if (registering && row.type === "ready") ready = row;
    else write(row);
  }, () => {
    for (const unsubscribe of unsubscribes.splice(0)) { try { unsubscribe(); } catch {} }
  });
  const stop = reason => { try { observer.stop(reason); } catch {} };
  if (observer.stopped) return stop;
  try {
    for (const type of EVENT_TYPES) {
      const unsubscribe = session.on(type, event => {
        try {
          if (registering) observer.stop("subscription-race");
          else if (event?.type !== type) observer.stop("misrouted-event");
          else observer.observe(event, session.sessionId);
        } catch { stop("receipt-failed"); }
      });
      if (typeof unsubscribe !== "function") {
        observer.stop("subscription-failed");
        break;
      }
      if (observer.stopped) {
        unsubscribe();
        break;
      }
      unsubscribes.push(unsubscribe);
    }
    registering = false;
    if (!observer.stopped) write(ready);
  } catch {
    stop("subscription-failed");
  }
  return stop;
}
// One owned receipt per extension activation. No replacement or retry;
// a failed join, write, or deadline is an inconclusive diagnostic.
export async function startDiagnostic(joinSession, receiptPath, deadlineMs = 8 * 60 * 1000) {
  let fd;
  try { fd = openSync(receiptPath, "wx", 0o600); }
  catch { return () => {}; }
  let closed = false;
  let timer;
  function close() {
    if (closed) return;
    closed = true;
    clearTimeout(timer);
    try { closeSync(fd); } catch {}
  }
  function write(row) {
    if (closed) return;
    try {
      const bytes = Buffer.from(JSON.stringify(row) + "\n");
      if (writeSync(fd, bytes) !== bytes.length) throw new Error("short receipt write");
      if (row.type === "stopped") close();
    } catch {
      close();
      throw new Error("receipt write failed");
    }
  }
  let stop = reason => {
    try { write({ sequence: 0, type: "stopped", reason }); } catch {}
  };
  // A deadline can abandon the observer's wait, not cancel an SDK-internal
  // join. A late join is ignored and must never register callbacks.
  const budget = Number.isFinite(deadlineMs) && deadlineMs > 0
    ? Math.min(deadlineMs, 8 * 60 * 1000) : 8 * 60 * 1000;
  const deadline = new Promise(resolve => {
    timer = setTimeout(() => { stop("deadline"); resolve({ expired: true }); }, budget);
  });
  const joining = Promise.resolve().then(() => joinSession({}))
    .then(session => ({ session }), () => ({ failed: true }));
  const outcome = await Promise.race([joining, deadline]);
  if (outcome.failed) stop("join-failed");
  else if (!outcome.expired && !closed) {
    try {
      stop = attachObserver(outcome.session, write);
      timer.unref();
    } catch {
      stop("join-failed");
    }
  }
  return reason => stop(reason === "deadline" ? "deadline" : "subscription-failed");
}
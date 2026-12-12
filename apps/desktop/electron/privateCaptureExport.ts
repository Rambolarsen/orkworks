import { spawn, type ChildProcessByStdio } from "node:child_process";
import { isAbsolute, resolve } from "node:path";
import type { Readable, Writable } from "node:stream";

export type ExportOutcome = "saved" | "unknown";
type HelperOptions = { cwd: string; env: NodeJS.ProcessEnv; stdio: ["pipe", "pipe", "ignore"]; shell: false; windowsHide: true };
type Launch = (binary: string, args: string[], options: HelperOptions) => ChildProcessByStdio<Writable, Readable, null>;
type Phase = "preflight" | "prepared" | "staging" | "ready" | "committed" | "closed";
export type PrivateCaptureExport = {
  stage(packet: string): Promise<void>;
  /** Main checks local currentness immediately before this synchronous dispatch. */
  commit(): Promise<ExportOutcome>;
  cancel(): void;
};

const unavailable = () => new Error("Private capture export unavailable.");
function frame(text: string, maximum: number): Buffer {
  const size = Buffer.byteLength(text, "utf8");
  if (!size || size > maximum) throw unavailable();
  const bytes = Buffer.from(text, "utf8");
  if (bytes.toString("utf8") !== text) throw unavailable();
  const length = Buffer.alloc(4);
  length.writeUInt32BE(bytes.length);
  return Buffer.concat([length, bytes]);
}

/**
 * One helper, one native-selected path, no session or provider credentials.
 * Raw bytes travel only in the two bounded stdin frames. The optional
 * dependencies are for synthetic tests, not a renderer/activation interface.
 */
export async function preparePrivateCaptureExport(
  binary: string, destination: string, signal: AbortSignal,
  test?: { launch?: Launch; deadlineMs?: number },
): Promise<PrivateCaptureExport> {
  if (signal.aborted || !isAbsolute(binary) || !isAbsolute(destination) || destination.includes("\0")) throw unavailable();
  const pathFrame = frame(destination, 4096);
  let child: ChildProcessByStdio<Writable, Readable, null>;
  try {
    const launch = test?.launch ?? ((exe, args, options) => spawn(exe, args, options));
    child = launch(binary, ["--peon-capture-export-v1"], {
      cwd: resolve("/"), env: {}, stdio: ["pipe", "pipe", "ignore"], shell: false, windowsHide: true,
    });
  } catch { throw unavailable(); }

  let phase: Phase = "preflight";
  const isPhase = (expected: Phase) => phase === expected;
  let waiting: { marker: string; next: Phase; resolve(): void; reject(error: Error): void } | null = null;
  let finish: ((result: ExportOutcome) => void) | null = null;
  let successMarker = false;

  const timer = setTimeout(fault, test?.deadlineMs ?? 35_000);
  timer.unref();
  function stopWaiting(): void {
    clearTimeout(timer);
    signal.removeEventListener("abort", cancel);
  }
  function finishCommitted(outcome: ExportOutcome): void {
    if (!isPhase("committed")) return;
    phase = "closed";
    stopWaiting();
    const done = finish;
    finish = null;
    done?.(outcome);
  }
  function cancel(): void {
    if (isPhase("committed") || isPhase("closed")) return;
    phase = "closed";
    stopWaiting();
    const pending = waiting;
    waiting = null;
    pending?.reject(unavailable());
    // Close without a commit; do not kill a helper which can clean its stage.
    child.stdin.destroy();
  }
  function fault(): void {
    if (isPhase("committed")) finishCommitted("unknown");
    else cancel();
  }
  child.on("error", fault);
  child.stdin.on("error", fault);
  child.stdout.on("error", fault);
  child.stdout.on("data", (chunk: Buffer) => {
    if (isPhase("closed")) return;
    if (isPhase("committed")) {
      if (!successMarker && chunk.length === 1 && chunk[0] === 0x53) successMarker = true;
      else finishCommitted("unknown");
      return;
    }
    const pending = waiting;
    if (!pending || chunk.length !== 1 || chunk[0] !== pending.marker.charCodeAt(0)) {
      cancel();
      return;
    }
    waiting = null;
    phase = pending.next;
    pending.resolve();
  });
  // A success byte alone (or an early exit event) is not a terminal receipt.
  // Node close follows child exit and closure of its stdio streams.
  child.once("close", (code, exitSignal) => {
    if (isPhase("committed")) finishCommitted(successMarker && code === 0 && exitSignal === null ? "saved" : "unknown");
    else cancel();
  });
  signal.addEventListener("abort", cancel, { once: true });

  function exchange(bytes: Buffer, marker: string, next: Phase): Promise<void> {
    return new Promise((resolve, reject) => {
      waiting = { marker, next, resolve, reject };
      try { child.stdin.write(bytes); } catch { cancel(); }
    });
  }
  if (signal.aborted) { cancel(); throw unavailable(); }
  // Q distinguishes memory-only precommit custody on the same worker entrypoint.
  // Refuse legacy P before the caller can consume or send a packet.
  await exchange(pathFrame, "Q", "prepared");
  if (!isPhase("prepared")) throw unavailable();

  return {
    // R acknowledges the validated packet in native memory. The file is still empty.
    async stage(packet) {
      if (!isPhase("prepared") || signal.aborted) throw unavailable();
      let bytes: Buffer;
      try {
        bytes = frame(packet, 64 * 1024);
        const value: unknown = JSON.parse(packet);
        if (!value || typeof value !== "object" || Array.isArray(value)) throw unavailable();
      } catch { cancel(); throw unavailable(); }
      phase = "staging";
      await exchange(bytes, "R", "ready");
      if (!isPhase("ready")) throw unavailable();
    },
    commit() {
      if (!isPhase("ready") || signal.aborted) return Promise.reject(unavailable());
      phase = "committed";
      const result = new Promise<ExportOutcome>(resolve => { finish = resolve; });
      // This is the local point of no return. No await between the caller's
      // final currentness check and sending the single C and EOF.
      try { child.stdin.end(Buffer.from("C")); } catch { finishCommitted("unknown"); }
      return result;
    },
    cancel,
  };
}

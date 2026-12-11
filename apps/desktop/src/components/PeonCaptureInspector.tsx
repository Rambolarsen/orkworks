import { useLayoutEffect, useRef, useState } from "react";
import {
  createPeonCaptureInspector, initialCaptureInspectorState,
  type CaptureSubject, type CaptureInspectorState,
} from "../peonCaptureInspector";

const unavailableReasons: Record<string, string> = {
  expired: "The capture expired.",
  dispatchUnavailable: "The observation was unavailable.",
  sensitive: "The capture was refused by sensitive-content screening.",
  tooLarge: "The capture exceeded the size limit.",
  invalidProof: "The observation could not be verified.",
};

function statusText(state: CaptureInspectorState): string {
  switch (state.phase) {
    case "idle": return "Capture one ordinary observation for local evaluation.";
    case "confirming": return "Waiting for native confirmation…";
    case "armed": return "Waiting for the next ordinary Peon observation…";
    case "claimed": return "Capturing the selected observation…";
    case "ready": return "Capture ready for preview.";
    case "unavailable": return state.reason && unavailableReasons[state.reason]
      ? unavailableReasons[state.reason] : "Capture unavailable.";
  }
}

export default function PeonCaptureInspector({ subject }: { subject: CaptureSubject }) {
  const bridge = window.orkworks.peonCapture;
  const [state, setState] = useState(initialCaptureInspectorState);
  const owner = useRef<ReturnType<typeof createPeonCaptureInspector> | null>(null);
  const { workspaceIdentity, sessionId, createdAt } = subject;
  useLayoutEffect(() => {
    if (!bridge) { setState(initialCaptureInspectorState); return; }
    const controller = createPeonCaptureInspector(bridge, { workspaceIdentity, sessionId, createdAt }, setState);
    owner.current = controller;
    return () => {
      owner.current = null;
      controller.dispose();
    };
  }, [bridge, workspaceIdentity, sessionId, createdAt]);

  if (!state.available) return null;
  const canArm = state.phase === "idle" || state.phase === "unavailable";
  return <section className="peon-capture-inspector" aria-label="Peon evaluation capture">
    <div className="peon-diagnostics-title">Peon evaluation capture</div>
    <p role="status">{statusText(state)}</p>
    <div className="peon-capture-actions">
      {canArm && <button type="button" className="debug-injection-apply"
        onClick={() => owner.current?.arm()}>Capture next Peon observation</button>}
      {state.phase === "ready" && state.preview === null && <button type="button" className="debug-injection-apply"
        disabled={state.previewPending} onClick={() => owner.current?.preview()}>Preview capture</button>}
      {!canArm && <button type="button" className="debug-injection-apply"
        onClick={() => owner.current?.discard()}>{state.phase === "ready" ? "Discard capture" : "Cancel capture"}</button>}
    </div>
    {state.preview !== null && <>
      <p>Local preview only. Automatic screening is incomplete; do not share raw captures.
        Literal control characters are escaped for display.</p>
      <pre className="peon-capture-preview" aria-label="Exact capture JSON">{state.preview}</pre>
    </>}
  </section>;
}

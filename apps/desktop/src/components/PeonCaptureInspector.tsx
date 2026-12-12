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
  switch (state.saveResult) {
    case "busy": return "Another export is finishing. The capture is still available.";
    case "cancelled": return "Export cancelled. The capture is still available.";
    case "destinationUnavailable": return "The private export could not be prepared. The capture is still available.";
    case "captureUnavailable": return "The capture could not be exported.";
    case "saved": return "Capture saved.";
    case "unknown": return "Save could not be confirmed. Check the chosen folder for the export or a temporary copy.";
  }
  switch (state.phase) {
    case "idle": return "Capture one ordinary observation for local evaluation.";
    case "exporting": return "Exporting capture…";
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
      {state.phase === "ready" && state.preview !== null && <button type="button" className="debug-injection-apply"
        onClick={() => owner.current?.save()}>Export exact capture</button>}
      {!canArm && <button type="button" className="debug-injection-apply"
        onClick={() => owner.current?.discard()}>{state.phase === "ready" || state.phase === "exporting" ? "Discard capture" : "Cancel capture"}</button>}
    </div>
    {state.preview !== null && <>
      <p>Automatic screening is incomplete. Keep exported captures private.
        Literal control characters are escaped for display.</p>
      <pre className="peon-capture-preview" aria-label="Exact capture JSON">{state.preview}</pre>
    </>}
  </section>;
}

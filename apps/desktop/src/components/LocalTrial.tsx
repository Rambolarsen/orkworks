import { useState } from "react";
import { advanceTrial, sampleCount, startTrial, type Trial } from "../localTrial.ts";
import Button from "./Button";

export default function LocalTrial() {
  const [run, setRun] = useState<Trial | null>(null);
  return (
    <div className="settings-section" data-sample-trial>
      <h3>Local trial · Development only</h3>
      <p className="settings-section-copy">
        Try sample Taskmaster results for this workspace. No real activity is read or shared.
        Leaving Privacy clears the counts.
      </p>
      {run === null ? (
        <Button size="sm" onClick={() => setRun(startTrial())}>Start sample trial</Button>
      ) : (
        <>
          <div className="settings-section-copy" role="status" aria-atomic="true">
            <strong>{run.completed} completed</strong> of {sampleCount} sample recommendations
            <div>Checks · {run.passed} passed · {run.failed} failed · {run.notRun} not run · {run.missing} missing</div>
            <div>Reviews · {run.reviewed} reviewed · {run.findings} with findings</div>
          </div>
          <div style={{display: "flex", flexWrap: "wrap", gap: 8}}>
            <Button size="sm" disabled={run.completed === sampleCount}
              onClick={() => setRun(current => advanceTrial(current, run))}>
              Add sample completion
            </Button>
            <Button size="sm" onClick={() => setRun(null)}>Stop and clear</Button>
          </div>
        </>
      )}
    </div>
  );
}

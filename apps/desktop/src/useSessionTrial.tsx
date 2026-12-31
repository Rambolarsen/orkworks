import { useLayoutEffect, useRef, useState } from "react";
import Button from "./components/Button";

declare const __ORKLORE_SESSION_TRIAL__: boolean;

// Only the synthetic Electron fixture enables this hook.
export const useSessionTrial = typeof __ORKLORE_SESSION_TRIAL__ !== "undefined" && __ORKLORE_SESSION_TRIAL__
  ? useEnabledTrial
  : () => null;

function Confirmation({ workspace, start }: Readonly<{ workspace: string; start: () => void }>) {
  const [confirmed, setConfirmed] = useState(false);
  return <>
    <p className="settings-section-copy">
      Count newly accepted Taskmaster work and reported checks in memory until you stop or disconnect.
      Closing Settings keeps the trial running. Nothing is shared.
    </p>
    <label style={{ overflowWrap: "anywhere" }}>
      <input type="checkbox" checked={confirmed} onChange={event => setConfirmed(event.target.checked)} />
      I own <bdi>{workspace}</bdi> as a personal repository and I’m its only contributor.
    </label>
    <div><Button size="sm" disabled={!confirmed} onClick={start}>Start session trial</Button></div>
  </>;
}

type Run =
  | { id: string; state: "starting" | "running"; counts: SessionTrialCounts }
  | { id: string; state: "stopping" | "unconfirmed"; counts: null };

function useEnabledTrial(workspace: string | undefined | null, generation: number | null) {
  const active = useRef<string | null>(null);
  const cancelling = useRef<string | null>(null);
  const [run, setRun] = useState<Run | null>(null);
  const [failed, setFailed] = useState(false);

  useLayoutEffect(() => {
    setRun(null);
    setFailed(false);
    if (!workspace || generation === null) return;
    const unsubscribe = window.orkworks.onSessionTrial((id, counts) => {
      if (active.current !== id) return;
      if (counts === null) {
        active.current = null;
        setRun(null);
      } else {
        setRun(previous => previous?.id === id && previous.counts ? { ...previous, counts } : previous);
      }
    });
    return () => {
      unsubscribe();
      const id = active.current;
      active.current = null;
      if (id) void window.orkworks.stopSessionTrial(id).catch(() => {});
    };
  }, [workspace, generation]);

  if (!workspace || generation === null) return null;
  async function start() {
    if (active.current || !workspace) return;
    const id = crypto.randomUUID();
    cancelling.current = null;
    active.current = id;
    setFailed(false);
    setRun({ id, state: "starting", counts: {
      completed: 0, passed: 0, failed: 0, notRun: 0, missing: 0, reviewed: 0, findings: 0,
    } });
    try {
      await window.orkworks.startSessionTrial(workspace, id);
      setRun(previous => previous?.id === id && previous.state === "starting" ? { ...previous, state: "running" } : previous);
    } catch {
      if (active.current !== id || cancelling.current === id) return;
      active.current = null;
      setRun(null);
      setFailed(true);
    }
  }

  async function stop() {
    if (!run || active.current !== run.id || run.state === "stopping") return;
    const { id } = run;
    cancelling.current = id;
    setRun({ id, state: "stopping", counts: null });
    try {
      await window.orkworks.stopSessionTrial(id);
      if (active.current !== id) return;
      active.current = null;
      setRun(null);
    } catch {
      if (active.current === id) setRun({ id, state: "unconfirmed", counts: null });
    }
  }

  const status = {
    starting: "Starting session trial…",
    running: "Session trial running",
    stopping: "Stopping session trial…",
    unconfirmed: "Couldn’t confirm trial stop.",
  };
  const message = run && <span role={run.state === "unconfirmed" ? "alert" : "status"}>{status[run.state]}</span>;
  const stopButton = <Button size="sm" disabled={run?.state === "stopping"} onClick={stop}>Stop and clear</Button>;
  const counts = run?.counts;
  return {
    indicator: run && <div className="titlebar-right">
      {message}
      {stopButton}
    </div>,
    settings: <div className="settings-section" data-session-trial>
      <h3>Session trial · Development only</h3>
      {failed && <p role="alert">Couldn’t start the session trial.</p>}
      {run ? <>
        {message}
        {counts && <div className="settings-section-copy" role="status">
          {counts.completed} completed
          <div>Checks · {counts.passed} passed · {counts.failed} failed · {counts.notRun} not run · {counts.missing} missing</div>
          <div>Reviews · {counts.reviewed} independently reviewed · {counts.findings} with findings</div>
        </div>}
        {stopButton}
      </> : <Confirmation key={JSON.stringify([workspace, generation])} workspace={workspace} start={start} />}
    </div>,
  };
}

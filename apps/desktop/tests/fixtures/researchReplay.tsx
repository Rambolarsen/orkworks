import { useState } from "react";
import WorkflowOverview from "../../src/components/workflow/WorkflowOverview";
import type { Workflow, WorkflowTask } from "../../src/components/workflow/workflowPresentation";
import runs from "../../../../docs/validation/fixtures/research-file-workflow.json";
import "./researchReplay.css";

type Order = keyof typeof runs;
type Frame = (typeof runs)[Order][number];

// Navigation only. The Rust trial checks both sequences against new disposable
// files. No event or UI gesture here can propose, approve or finish a run.
const captions: Record<string, [string, string]> = {
  proposal: ["Proposal", "The parent proposed one read. Without approval, the reservation was refused."],
  approval: ["Approval", "Approval covered one research task. The child had not started yet."],
  reservation: ["Reservation", "The reservation took the only slot before the child started."],
  read: ["File read", "The assigned Codex child read the file once."],
  stale: ["Stale report", "A stale task version caused the report to be refused. Neither version advanced."],
  previous: ["Prior report", "The first run’s report was refused. Its task version matched, but the run and child did not."],
  report: ["Report", "The report matched the file. The parent still needed confirmation that the turn was ready."],
  readiness: ["Turn ready", "The turn ended before the report arrived. The parent still needed the answer."],
  collection: ["Collection", "The original parent received the verified answer. A result was still pending."],
  result: ["Result", "The parent returned the same answer for this task version. The research grant ended."],
  summary: ["Summary", "The parent’s summary cited the original report. Finishing the run still required review."],
  finish: ["Finish", "The reviewed research-only decision closed the run. The child still held its slot."],
  exit: ["Child exit", "The observed exit freed the slot. The recorded result stayed the same."],
};

function childState(frame: Frame): Pick<WorkflowTask, "phase" | "status"> {
  switch (frame.child) {
    case "planned": return { phase: frame.child, status: frame.grant ? "Approved" : "Awaiting approval" };
    case "starting": return { phase: frame.child, status: "Slot reserved" };
    case "session": return { phase: frame.child, status: frame.ready ? "Turn ready" : "Running" };
    case "remembered": return { phase: frame.child, status: "Exited" };
    default: throw new Error("Unknown child state in research preview");
  }
}

function workflow(order: Order, frame: Frame): Workflow {
  const status = frame.finished ? "Research complete" : frame.summary ? "Reviewing the summary"
    : frame.matched ? "Preparing the summary" : frame.grant ? "Coordinating research" : "Awaiting approval";
  return {
    id: "preview-research-" + order,
    goal: "Verify a value with one Codex child",
    status,
    inspectFirstTask: true,
    stages: [{
      id: "research", revision: 1, title: "Read-only research",
      approval: frame.grant ? "Approved for research" : frame.matched ? "Research grant ended" : "Awaiting exact plan approval",
      tasks: [{
        id: "challenge", role: "Research · Codex", label: "Read challenge.txt and report its value",
        ...childState(frame), result: "Unassessed", skills: [],
        research: {
          report: frame.reported ? "Received" : "Waiting",
          readiness: frame.ready ? "Ready" : "Waiting",
          coordination: frame.matched ? "Answer matched" : "Pending",
        },
      }],
    }],
  };
}

export default function ResearchReplay() {
  const [order, setOrder] = useState<Order>("reportFirst");
  const [index, setIndex] = useState(0);
  const frames = runs[order];
  const frame = frames[index];
  const [, description] = captions[frame.event];
  return <>
    <section className="research-replay" data-replay aria-label="Research replay">
      <div className="research-controls">
        <label>Event order
          <select data-order value={order} onChange={event => {
            setOrder(event.target.value as Order);
            setIndex(0);
          }}>
            <option value="reportFirst">Report first</option>
            <option value="readyFirst">Readiness first</option>
          </select>
        </label>
        <div className="research-steps">
          <select aria-label="Replay step" data-checkpoint value={index} onChange={event => setIndex(event.target.selectedIndex)}>
            {frames.map((step, n) => <option key={step.event} value={n}>{n + 1}. {captions[step.event][0]}</option>)}
          </select>
          <button data-previous disabled={index === 0} onClick={() => setIndex(index - 1)}>Previous</button>
          <button data-next disabled={index === frames.length - 1} onClick={() => setIndex(index + 1)}>Next</button>
        </div>
      </div>
      <div aria-hidden="true" className="research-progress">
        {frames.map((step, n) => <span key={step.event} data-current={n === index} data-reached={n <= index} />)}
      </div>
      <div className="research-observation" role="status" aria-atomic="true">
        <p><strong>Step {index + 1} of {frames.length}. </strong>{description}</p>
        <div className="research-counters">
          <span>Run v{frame.run}</span><span>Task v{frame.task}</span>
          <span>Slots held {Number(frame.occupied)} of 1</span>
        </div>
      </div>
    </section>
    <WorkflowOverview workflow={workflow(order, frame)} />
  </>;
}

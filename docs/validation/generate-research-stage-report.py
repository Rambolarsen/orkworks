"""Generate four independent decoded stage-cancellation report witnesses."""
import argparse
from copy import deepcopy
from hashlib import sha256
import json
from pathlib import Path


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()


def digest(domain, value):
    return sha256(domain.encode() + b"\n" + canonical(value)).hexdigest()


def fields(value, names):
    return {name: value[name] for name in names.split()}


def origin(sequence):
    return dict(storageEpoch="f" * 64, commitSequence=str(sequence),
                changeDigest=sha256(f"Unqualified stage report {sequence}".encode()).hexdigest())


def row(table, key, body, sequence, **extra):
    return dict(table=table, key=key, value=dict(schemaVersion=1, body=body,
                **extra, lastCommit=origin(sequence)))


def update(previous, sequence, **changes):
    value = previous["value"]
    return previous | {"value": value | dict(body=value["body"] | changes, lastCommit=origin(sequence))}


def measure(record):
    value = record["value"].copy()
    value.pop("lastCommit")
    if "receipt" in value:
        value["receipt"] = {k: v for k, v in value["receipt"].items() if k != "commit"}
    return dict(chargeBytes=len(canonical(dict(key=record["key"], value=value))),
                wrapperBytes=len(canonical(fields(record, "key value"))))


def decision(before, sequence, label, kind, **specific):
    run = before["run"]["value"]["body"]
    key = dict(kind="ui-decision", run=before["run"]["key"], decisionId=f"{label}-{kind}")
    request = dict(schemaVersion=1, kind=kind, **fields(key, "run decisionId"),
                   expectedRunVersion=run["runVersion"], input=run["currentInput"],
                   reviewContextId=digest("offline stage shown context", [key, run["runVersion"], run["currentInput"]]),
                   sidecarGeneration=run["parentRuntime"]["sidecarGeneration"], **specific)
    read_set = dict(expectedCommit=origin(sequence - 1), run=before["run"],
                    lifecycle=before["selector"], pendingPlan=None,
                    currentPlan=before["plan"] if kind == "cancel-stage" else None)
    body = dict(schemaVersion=1, key=key, request=request, readSet=read_set)
    decision_digest = digest("orkworks.research-lifecycle-decision.v1", body)
    receipt = dict(schemaVersion=1, key=key, decisionDigest=decision_digest,
                   runVersion=run["runVersion"] + 1,
                   planVersion=specific["expectedPlanVersion"] + 1 if kind == "cancel-stage" else None,
                   commit=origin(sequence))
    return row("research_lifecycle_records", key, body, sequence, digest=decision_digest, receipt=receipt)


def cancellation(before, sequence, label):
    plan = before["plan"]
    run = before["run"]["value"]["body"]
    record = decision(before, sequence, label, "cancel-stage", plan=plan["key"],
                      expectedPlanVersion=plan["value"]["body"]["planVersion"],
                      reason="Cancel the approved research stage.")
    ref = dict(key=record["key"], digest=record["value"]["digest"])
    after = before | dict(
        run=update(before["run"], sequence, runVersion=run["runVersion"] + 1, state="paused",
                   currentPlan=None, stageContinueRequired=True, pauseReason="stage_cancelled",
                   resumeTarget="researching"),
        plan=update(plan, sequence, status="cancelled", planVersion=3),
        selector=update(before["selector"], sequence, pendingStageContinue=ref),
        grant="revoked",
    )
    return dict(kind="cancel", before=before, record=record, after=after, measurement=measure(record))


def continuation(before, sequence, label):
    run = before["run"]["value"]["body"]
    record = decision(before, sequence, label, "continue-stage",
                      cancellation=before["selector"]["value"]["body"]["pendingStageContinue"])
    after = before | dict(
        run=update(before["run"], sequence, runVersion=run["runVersion"] + 1,
                   state="blocked" if run["blockers"] else "assessing",
                   stageContinueRequired=False, pauseReason=None, resumeTarget=None),
        selector=update(before["selector"], sequence, pendingStageContinue=None),
    )
    return dict(kind="continue", before=before, record=record, after=after, measurement=measure(record))


def report_step(before, sequence, label, prefix):
    prior_head = before["head"]
    report = prefix["reportAssumption"]["report"].copy()
    report.pop("contentDigest")
    report.update(reportVersion=1 if prior_head is None else 2,
                  uncertainties=[f"Synthetic stage-cancellation report — {label}."])
    report["contentDigest"] = digest("orkworks.research-report.v1", report)
    stream = fields(prefix["chain"]["assignment"]["assignmentIdentity"],
                    "workspaceId runId planId planRevision taskId reservationId childSessionId configurationDigest")
    source = dict(schemaVersion=1, sourceKind="research-report",
                  reportIdentity=dict(workspaceId=stream["workspaceId"], **fields(report,
                      "runId planId planRevision taskId reservationId childSessionId configurationDigest "
                      "sidecarGeneration launchGeneration reportId reportVersion")),
                  sizeBytes=len(canonical(report)), contentDigest=report["contentDigest"])
    request = dict(schemaVersion=1, operation="submitResearchReport" if prior_head is None else "correctResearchReport",
                   stream=stream, expectedTaskVersion=before["task"]["value"]["body"]["taskVersion"],
                   expectedRunVersion=None, expectedReportHead=prior_head, report=report)
    head = fields(report, "reportId reportVersion contentDigest")
    head_row = dict(table="report_heads", key=stream,
                    value=dict(schemaVersion=1, head=head, lastCommit=origin(sequence)))
    receipt_row = dict(table="report_receipts", key=dict(stream=stream, reportVersion=head["reportVersion"]),
                       value=dict(schemaVersion=1, **fields(request,
                                  "operation expectedTaskVersion expectedRunVersion expectedReportHead"),
                                  requestDigest=digest("orkworks.research-report-request.v1", request),
                                  response=dict(schemaVersion=1, acceptedHead=head), lastCommit=origin(sequence)))
    old_input = before["input"]["value"]["body"]
    revision = old_input["inputRevision"] + 1
    records = [r for r in old_input["records"] if r["kind"] != "research-report"]
    records.append(dict(kind="research-report", source=source))
    records.sort(key=lambda r: (r["kind"], canonical(r)))
    new_input = old_input | dict(inputRevision=revision, preparationRevision=revision, records=records)
    new_input.pop("inputDigest")
    new_input["inputDigest"] = digest("orkworks.preparation-input.v1", new_input)
    input_key = fields(new_input, "workspaceId runId preparationRevision inputRevision")
    new_input_row = row("research_control_inputs", input_key, new_input, sequence,
                        producer=prefix["inputs"][1]["value"]["producer"])
    after = before | dict(
        head=head, input=new_input_row,
        run=update(before["run"], sequence, runVersion=before["run"]["value"]["body"]["runVersion"] + 1,
                   currentInput=input_key | fields(new_input, "inputDigest")),
        collection=update(before["collection"], sequence,
                          collectionVersion=before["collection"]["value"]["body"]["collectionVersion"] + 1),
        expectation=update(before["expectation"], sequence, selectedReport=source,
                           expectationVersion=before["expectation"]["value"]["body"]["expectationVersion"] + 1),
    )
    measurements = [measure(r) for r in [head_row, receipt_row, after["input"], after["run"],
                                         after["collection"], after["expectation"]]]
    return dict(kind="report", before=before, after=after,
                publication=dict(request=request, source=source, headRow=head_row,
                                 receiptRow=receipt_row, measurements=measurements))


def packet(raw):
    prefix = json.loads(raw)
    cases = []
    for index, label in enumerate(("first-before", "correction-before", "first-after", "correction-after")):
        correction = index % 2
        rows = {r["table"]: r for r in prefix["views"][2 + correction]["rows"]}
        before = {name: deepcopy(rows[table]) for name, table in (
            ("run", "research_run_controls"), ("plan", "research_plan_controls"),
            ("task", "research_task_controls"), ("bridge", "research_session_states"),
            ("launch", "research_launch_controls"), ("collection", "research_collections"),
            ("expectation", "research_expectations"),
        )}
        base = 80 + index * 10
        run_key = before["run"]["key"]
        if correction:
            blocker = dict(id="capacity-held", kind="capacity-exceeded", task=None,
                           detail="Retain the independent capacity blocker.")
            before["run"] = update(before["run"], base - 2, state="blocked", blockers=[blocker])
        selector = dict(schemaVersion=1, run=run_key, summaryVersion=0, completedResearchPlan=None,
                        currentSummary=None, pendingStageContinue=None, finishDisposition=None)
        before.update(input=prefix["inputs"][correction],
                      selector=row("research_lifecycle_state", run_key, selector, base - 2),
                      head=prefix["reportAssumption"]["head"] if correction else None,
                      grant="active")
        cancel = cancellation(before, base, label)
        order = (report_step, continuation) if index < 2 else (continuation, report_step)
        steps = []
        current = cancel["after"]
        for offset, operation in enumerate(order, start=1):
            step = (operation(current, base + offset, label, prefix) if operation is report_step
                    else operation(current, base + offset, label))
            steps.append(step)
            current = step["after"]
        cases.append(dict(id=label, cancel=cancel, steps=steps))
    return dict(prefixSha256=sha256(raw).hexdigest(), originalAssessment=prefix["inputs"][0], cases=cases)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    source = Path(__file__).with_name("research-prefix-components.json").read_bytes()
    args.output.write_bytes((json.dumps(packet(source), ensure_ascii=False, indent=2) + "\n").encode())

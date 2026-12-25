import type { KnownSessionIds } from "../applicationShellHelpers.ts";
import { isUnverifiedAdvice, unverifiedAdviceWarning } from '../advice.ts';
import { useEffect, useRef, useState } from "react";
import { getAdviceRecommendation as getTaskmasterRecommendation, type WorkflowRecommendation } from "../api.ts";
import { sortedEvidence } from "../taskmaster.ts";

interface EvidenceProps {
  recommendation: WorkflowRecommendation;
  onSelectSession?: (id: string) => void;
  knownSessionIds?: KnownSessionIds;
  refreshing?: boolean;
  evidenceRevision?: number;
}

export function EvidenceSessionLink({ sessionId, label, knownSessionIds, onSelectSession }: {
  sessionId: string;
  label: string;
  knownSessionIds?: KnownSessionIds;
  onSelectSession?: (id: string) => void;
}) {
  if (typeof sessionId !== "string" || !sessionId) return <span>{label} identity unavailable</span>;
  return knownSessionIds?.has(sessionId) && onSelectSession
    ? <button type="button" onClick={() => onSelectSession(sessionId)}>Open {label.toLowerCase()} {sessionId}</button>
    : <span>{label} {sessionId} unavailable</span>;
}

function EvidenceSummary({ recommendation }: { recommendation: WorkflowRecommendation }) {
  const observations = recommendation.evidence.length;
  const repository = recommendation.repositoryEvidence?.length ?? 0;
  const knowledge = recommendation.knowledgeEvidence?.length ?? 0;
  const redacted = recommendation.assessment?.accessRedacted === true;
  const count = (value: number, label: string) => `${value} ${label}${value === 1 ? "" : "s"}`;
  return <div className="recommendation-evidence-summary">
    {redacted && <p role="note">Evidence access changed. Only currently available sources are shown.</p>}
    {observations + repository + knowledge > 0
      ? <p>{[count(observations, "recorded observation"), count(repository, "repository snapshot"), count(knowledge, "Brain guidance reference")].join(" · ")}</p>
      : !redacted && <p>No cited sources reported. Evidence availability is unknown.</p>}
    {observations + repository + knowledge > 0 && <p>Recorded sources are reference evidence, not verification.</p>}
  </div>;
}

function EvidenceRows({ recommendation, onSelectSession, knownSessionIds }: EvidenceProps) {
  return <>
    {recommendation.repositoryEvidence?.map((item) => <div className="recommendation-evidence-row" key={`${item.path}:${item.sha256}`}>
      <strong>{item.path}</strong><span>Repository snapshot · {item.observedAt}</span><p>{item.excerpt}</p>
      <span>Snapshot SHA-256: {item.sha256}</span>
    </div>)}
    {recommendation.knowledgeEvidence?.map((item) => <div className="recommendation-evidence-row" key={`${item.pageId}:${item.sha256}`}>
      <strong>{item.title}</strong><span>Brain guidance · bundle {item.bundleVersion} · {item.status}</span><p>{item.excerpt}</p>
      <span>{item.pageId} · SHA-256: {item.sha256}</span>
    </div>)}
    {sortedEvidence(recommendation.evidence).map((item) => (
      <div className="recommendation-evidence-row" key={item.observationId}>
        <strong>{item.description}</strong>
        <span>Reported observation · {item.source} · {item.observedAt}</span>
        {Number.isFinite(item.confidence) && item.confidence >= 0 && item.confidence <= 1 && <span>Reported confidence · {Math.round(item.confidence * 100)}%</span>}
        {item.problemArea && <span>Problem area · {item.problemArea}</span>}
        <p>{item.evidence}</p>
        <EvidenceSessionLink sessionId={item.sessionId} label="Source session" knownSessionIds={knownSessionIds} onSelectSession={onSelectSession} />
      </div>
    ))}
  </>;
}

interface MemberDetails {
  key: string;
  members: Map<string, WorkflowRecommendation>;
  loading: boolean;
  failed: boolean;
}

export default function RecommendationEvidence({ recommendation, onSelectSession, knownSessionIds, refreshing = false, evidenceRevision = 0 }: EvidenceProps) {
  const [expanded, setExpanded] = useState(false);
  const [retry, setRetry] = useState(0);
  const redacted = recommendation.assessment?.accessRedacted === true;
  const key = JSON.stringify([recommendation.id, recommendation.updatedAt, recommendation.rollupMemberIds, recommendation.workspaceId, redacted, evidenceRevision]);
  const cache = useRef<MemberDetails>({ key: "", members: new Map(), loading: false, failed: false });
  const [details, setDetails] = useState(cache.current);

  useEffect(() => {
    if (cache.current.key !== key || refreshing) {
      cache.current = { key, members: new Map(), loading: false, failed: false };
      setDetails(cache.current);
    }
    const memberIds: string[] = JSON.parse(key)[2];
    if (!expanded || refreshing || redacted || memberIds.length === 0) return;
    const missing = memberIds.filter((id) => !cache.current.members.has(id));
    if (missing.length === 0) return;
    let cancelled = false;
    setDetails({ ...cache.current, loading: true, failed: false });
    void (async () => {
      try {
        const baseUrl = await window.orkworks.getBackendUrl();
        if (cancelled) return;
        const results = await Promise.allSettled(missing.map(async (id) => {
          const member = await getTaskmasterRecommendation(baseUrl, id, recommendation.workspaceId);
          if (member.id !== id || member.rollupMemberIds.length > 0) throw new Error("Invalid family detail");
          return member;
        }));
        if (cancelled) return;
        const members = new Map(cache.current.members);
        for (const result of results) {
          if (result.status === "fulfilled") members.set(result.value.id, result.value);
        }
        cache.current = { key, members, loading: false, failed: results.some((result) => result.status === "rejected") };
      } catch {
        if (cancelled) return;
        cache.current = { ...cache.current, loading: false, failed: true };
      }
      setDetails(cache.current);
    })();
    return () => { cancelled = true; };
  }, [expanded, key, retry, refreshing, redacted]);

  const isRollup = recommendation.rollupMemberIds.length > 0;
  const current = !refreshing && details.key === key ? details : undefined;
  return <>
    {!refreshing && (isRollup && !redacted
      ? <p className="recommendation-evidence-summary">Sources grouped by {recommendation.rollupMemberIds.length} exact families. Open evidence to load their details.</p>
      : <EvidenceSummary recommendation={recommendation} />)}
    <details className="recommendation-evidence" onToggle={(event) => setExpanded(event.currentTarget.open)}>
      <summary>{refreshing ? "Refreshing evidence…" : isRollup && !redacted
        ? `Evidence from ${recommendation.rollupMemberIds.length} exact families`
        : "Evidence sources"}</summary>
    {!refreshing && (isRollup && !redacted ? <>
      {current?.loading && <p role="status">Loading family evidence…</p>}
      {current?.failed && <p className="recommendation-error" role="alert">
        Couldn't load all family evidence. <button type="button" onClick={() => setRetry((value) => value + 1)}>Retry</button>
      </p>}
      {recommendation.rollupMemberIds.map((id) => {
        const member = current?.members.get(id);
        return member ? <section key={id} aria-label={isUnverifiedAdvice(member) ? 'Unverified exact family' : `Exact family: ${member.title}`}>
          {isUnverifiedAdvice(member) && <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>}
          <h4>{member.title}</h4>
          <EvidenceSummary recommendation={member} />
          <EvidenceRows recommendation={member} onSelectSession={onSelectSession} knownSessionIds={knownSessionIds} />
        </section> : null;
      })}
    </> : <EvidenceRows recommendation={recommendation} onSelectSession={onSelectSession} knownSessionIds={knownSessionIds} />)}
    </details>
  </>;
}

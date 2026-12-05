import { adviceIsSupported, isUnverifiedAdvice, unverifiedAdviceWarning } from '../advice.ts';
import { compareReadiness, conceptLabel, readinessQualification, readinessReferenceMatchesSnapshot, recommendationReadinessReference, type ReadinessData, type ReadinessRow, type ReadinessSnapshot, type ReadinessStatus } from '../readiness';
import type { WorkflowRecommendation } from '../api.ts';

export interface ReadinessRecommendationLinks {
  items: readonly WorkflowRecommendation[] | null;
  viewLabel: string;
  onOpen: (id: string) => void;
}
interface Props {
  snapshot: ReadinessSnapshot;
  baseline?: ReadinessSnapshot | null;
  freshness: ReadinessStatus['freshness'];
  recommendationLinks?: ReadinessRecommendationLinks;
}

interface AreaProps {
  row: ReadinessRow;
  prior?: ReadinessRow;
  comparable: boolean;
  evidence: ReadinessData['repositoryEvidence'];
  recommendationLinks?: ReadinessRecommendationLinks;
}
function ReadinessArea({ row, prior, comparable, evidence, recommendationLinks }: Readonly<AreaProps>) {
  const delta = comparable && row.maturity !== null && prior?.maturity != null
    ? row.maturity - prior.maturity : null;
  const citedEvidence = evidence.filter(fact => row.repositoryFactHashes.includes(fact.factId));
  const linked = recommendationLinks?.items?.filter(item => recommendationReadinessReference(item)?.conceptIds.includes(row.conceptId));
  const linkCount = linked === undefined ? 'Linked recommendations unavailable' : `${linked.length} linked recommendation${linked.length === 1 ? '' : 's'} in ${recommendationLinks!.viewLabel}`;
  return <details className="readiness-area">
    <summary><span>{conceptLabel(row.conceptId)}</span><strong>{row.maturity === null ? 'Unassessed' : `${row.maturity} / 4`}</strong>{delta !== null && delta !== 0 && <span>{delta > 0 ? '+' : ''}{delta}</span>}{recommendationLinks && <span className="readiness-area-link-count">{linkCount}</span>}</summary>
    {row.confidence && <p>{row.confidence} confidence{prior?.confidence && prior.confidence !== row.confidence ? ` (previously ${prior.confidence})` : ''}</p>}
    <p>{row.unassessedReason ?? row.rationale}</p>
    {row.limits.length > 0 && <ul>{row.limits.map((limit, index) => <li key={index}>{limit}</li>)}</ul>}
    {row.nextTransition && <p><strong>Next improvement:</strong> {row.nextTransition}</p>}
    {linked && linked.length > 0 && <ul className="readiness-area-links">
      {linked.map(item => <li key={item.id}>
        {isUnverifiedAdvice(item) && <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>}
        <button type="button" data-readiness-recommendation={item.id}
        onClick={() => recommendationLinks!.onOpen(item.id)}>Open {item.title}</button></li>)}
    </ul>}
    <p>Rubric: {row.rubricPageId}</p>
    {citedEvidence.map(fact => <div className="recommendation-evidence-row" key={fact.factId}>
      <strong>{fact.path}</strong><p>{fact.excerpt}</p>
    </div>)}
  </details>;
}

function worktreeStateLabel(dirty: ReadinessData['git']['dirty']) {
  if (dirty === true) return 'uncommitted changes';
  return dirty === false ? 'clean worktree' : 'worktree state unknown';
}

export default function ReadinessSummary({ snapshot, baseline, freshness, recommendationLinks }: Readonly<Props>) {
  if (!adviceIsSupported(snapshot) || (baseline && !adviceIsSupported(baseline))) return <p role="alert">This assessment requires an updated advice protocol.</p>;
  const data = snapshot.data;
  if (snapshot.redacted || !data) return <p>Assessment evidence and scores were redacted after access changed.</p>;
  const links = recommendationLinks && {
    ...recommendationLinks,
    items: recommendationLinks.items?.filter(item => readinessReferenceMatchesSnapshot(item, snapshot)) ?? null,
  };
  const comparison = compareReadiness(snapshot, baseline);
  const selection = data.inferenceIdentity.selection;
  const baselineData = baseline?.data;
  const baselineScore = baselineData?.overallScore ?? null;
  const omissionCount = data.inputManifest?.collector.selectionOmissions?.length ?? 0;
  const nextImprovements = data.concepts
    .filter(row => row.nextTransition || row.unassessedReason)
    .sort((a, b) => (a.maturity ?? -1) - (b.maturity ?? -1))
    .slice(0, 3);

  return <div className="readiness-summary">
    {(isUnverifiedAdvice(snapshot) || isUnverifiedAdvice(baseline)) && <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>}
    <div className="readiness-score" aria-label="Overall agent readiness">
      {data.overallScore === null ? <strong>Partial assessment</strong> : <><strong>{data.overallScore}</strong><span> / 100</span></>}
      {comparison.delta !== null && <span className="readiness-delta">{comparison.delta > 0 ? '+' : ''}{comparison.delta} since baseline</span>}
    </div>
    <p>{data.coverage}/14 areas assessed{data.rawTotal !== null ? ` · ${data.rawTotal}/56 maturity points` : ''}</p>
    {freshness === 'changed' && <p className="readiness-notice">Changes since assessment — rerun to update.</p>}
    {freshness === 'unknown' && <p className="readiness-notice">Currentness could not be verified. This is a saved assessment.</p>}
    <p>Assessed at <time dateTime={snapshot.completedAt}>{new Date(snapshot.completedAt).toLocaleString()}</time> · {data.git.headOid ? `Commit ${data.git.headOid.slice(0, 10)}` : 'No commit available'} · {worktreeStateLabel(data.git.dirty)}</p>
    <p>{data.summary}</p>
    <p className="readiness-notice">{readinessQualification(data)}</p>
    {omissionCount > 0 && <p className="readiness-notice">
      {omissionCount} evidence selection{omissionCount === 1 ? '' : 's'} did not fit this assessment. Unread evidence remains unknown.
    </p>}
    <section aria-label="What to improve next">
      <h4>What to improve next</h4>
      <p>These are evidence and improvement needs from the saved assessment, not confirmed defects. Find next improvement checks current evidence for one actionable fix.</p>
      <ol>{nextImprovements.map(row => <li key={row.conceptId}>
        <strong>{conceptLabel(row.conceptId)}</strong>{row.confidence && <span> · {row.confidence} confidence</span>}
        {row.unassessedReason && <p><strong>Not assessed:</strong> {row.unassessedReason}</p>}
        {row.nextTransition && <p>{row.nextTransition}</p>}
        {row.limits.length > 0 && <ul>{row.limits.map((limit, index) => <li key={index}>{limit}</li>)}</ul>}
      </li>)}</ol>
    </section>
    {baseline && <p>Baseline: {baselineScore === null ? 'Partial/redacted' : `${baselineScore} / 100`} · {new Date(baseline.completedAt).toLocaleString()}{comparison.reason ? ` · ${comparison.reason}` : ''}</p>}
    {data.inputFingerprint && baselineData?.inputFingerprint === data.inputFingerprint && <p>Same assessed inputs — score differences may reflect model variability.</p>}
    <details>
      <summary>Individual scores ({data.concepts.length})</summary>
      {links && <p className="readiness-notice">Links are exact references to this saved assessment from loaded {links.viewLabel} recommendations, not a prediction of score changes or a complete list across all lifecycle views.</p>}
      <div className="readiness-areas">{data.concepts.map(row => <ReadinessArea
        key={row.conceptId} row={row}
        prior={baselineData?.concepts.find(prior => prior.conceptId === row.conceptId)}
        comparable={comparison.delta !== null} evidence={data.repositoryEvidence} recommendationLinks={links}
      />)}</div>
    </details>
    <details>
      <summary>Saved assessment evidence ({data.repositoryEvidence.length})</summary>
      {data.repositoryEvidence.map((fact, index) => <div key={`${fact.path}:${index}`} className="recommendation-evidence-row">
        <strong>{fact.path}</strong><span>Saved excerpt · {fact.observedAt}</span><p>{fact.excerpt}</p>
      </div>)}
    </details>
    <details>
      <summary>Assessment conditions</summary>
      <p>{selection?.provider} / {selection?.model}{selection?.reasoningEffort ? ` · ${selection.reasoningEffort}` : ''} · Brain {data.knowledgeIdentity.version ?? 'saved guidance'}</p>
      <p>Ratings describe available evidence; this assessment did not execute repository commands.</p>
    </details>
  </div>;
}

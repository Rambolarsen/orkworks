import type { WorkflowRecommendation } from '../api';
import { conceptLabel, recommendationReadinessReference, readinessReferenceMatchesSnapshot, type ReadinessSnapshot } from '../readiness';

export default function ReadinessRecommendation({ recommendation, snapshots, onOpen }: {
  recommendation: WorkflowRecommendation;
  snapshots: ReadinessSnapshot[];
  onOpen: (id: string) => void;
}) {
  const reference = recommendationReadinessReference(recommendation);
  if (!reference) return null;
  const source = snapshots.find(snapshot => readinessReferenceMatchesSnapshot(recommendation, snapshot));
  return <div className="recommendation-readiness">
    <p><strong>Readiness capability:</strong> {reference.conceptIds.map(conceptLabel).join(', ')}</p>
    {source ? <button type="button" onClick={() => onOpen(source.id)}>View saved assessment · {new Date(source.completedAt).toLocaleString()}</button>
      : <p>Saved assessment unavailable.</p>}
  </div>;
}

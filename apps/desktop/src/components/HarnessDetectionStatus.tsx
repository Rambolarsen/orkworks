import { useEffect, useState } from "react";
import type { IntegrationStatusResult } from "../harnessTypes";
import { getHarnessDetectionStatus, isHarnessDetected } from "../harnessDetection";

interface HarnessDetectionStatusProps {
  harnessId: string;
  onResult?: (harnessId: string, result: IntegrationStatusResult | null) => void;
  refreshGeneration?: number;
}

/**
 * Always-on "Detected"/"Not detected" indicator for a coding-tool row.
 * Independent of whether the tool is enabled. The row header shows this
 * regardless so the list is scannable at a glance, matching the design handoff.
 */
export default function HarnessDetectionStatus({ harnessId, onResult, refreshGeneration = 0 }: HarnessDetectionStatusProps) {
  const [result, setResult] = useState<IntegrationStatusResult | null>(null);

  useEffect(() => {
    let cancelled = false;
    setResult(null);
    onResult?.(harnessId, null);
    const request = getHarnessDetectionStatus(harnessId);
    request.then((r) => {
      if (!cancelled) {
        setResult(r);
        onResult?.(harnessId, r);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [harnessId, onResult, refreshGeneration]);

  const detected = isHarnessDetected(result ?? undefined);
  let text = "Checking…";
  if (result?.ok) text = detected ? "Detected" : "Not detected";
  else if (result !== null) text = "Unknown";

  return (
    <span
      className="harness-detection-status"
      role="status"
      aria-live="polite"
      aria-label={`Coding tool detection status: ${text}`}
    >
      <span className={`harness-detection-dot${detected ? " harness-detection-dot--ok" : ""}`} />
      <span className="harness-detection-text">{text}</span>
    </span>
  );
}

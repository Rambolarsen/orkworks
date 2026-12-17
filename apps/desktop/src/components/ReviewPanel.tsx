import { createContext, memo, useContext, useEffect, useLayoutEffect, useRef, useState, type ComponentProps } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import type { PlanDocumentKind } from "../api";
import EmptyState from "./EmptyState";
import { normalizeMarkdownLinkDestinations } from "../markdownLinks";
import {
  captureMarkdownAnchor,
  evaluateReviewReturn,
  restoreMarkdownAnchor,
  type ReviewReadingPosition,
} from "../reviewRoundTrip";

export interface ReviewRoundTripBridge {
  attemptKey: number;
  restorePosition: ReviewReadingPosition | null;
  resetNotice: string | null;
  registerCapture: (capture: (() => ReviewReadingPosition | null) | null) => void;
  consumeRestore: () => void;
}

export const ReviewRoundTripContext = createContext<ReviewRoundTripBridge | null>(null);

// A same-document "#fragment" link is safe to leave to the browser's native
// handling (in-page scroll, no navigation event). Anything else — a relative
// path, an absolute path, or a full URL — must not be allowed to navigate
// the renderer directly: Electron's will-navigate guard in
// electron/externalLinks.ts only blocks cross-origin navigation, so a
// same-origin relative link (e.g. to another spec file, common in these
// docs) would otherwise replace the app window instead of doing nothing.
// Route it through the same openExternalLink bridge terminal links use,
// which only ever acts on http(s) URLs and silently no-ops everything else.
function ReviewLink({ href, children }: ComponentProps<"a">) {
  if (href?.startsWith("#")) return <a href={href}>{children}</a>;
  return (
    <a
      href={href}
      onClick={(event) => {
        event.preventDefault();
        if (href) void window.orkworks.openExternalLink(href);
      }}
    >
      {children}
    </a>
  );
}

const markdownComponents: Components = { a: ReviewLink };

interface ReviewPanelProps {
  sessionId: string;
  content: string | null;
  documentIdentity?: {
    kind?: PlanDocumentKind;
    selectionId?: string;
    artifactId: string;
  } | null;
  loading: boolean;
  error: boolean;
  changed: boolean;
  canRequest: boolean;
  availableSteps?: readonly PlanDocumentKind[];
  onSelectStep?: (kind: PlanDocumentKind) => void;
  onRefresh: () => void;
  onRequest: (sessionId: string) => Promise<void>;
}

function ReviewPanel({ sessionId, content, documentIdentity, loading, error, changed, canRequest, availableSteps, onSelectStep, onRefresh, onRequest }: ReviewPanelProps) {
  const roundTrip = useContext(ReviewRoundTripContext);
  const [requesting, setRequesting] = useState(false);
  const [requestError, setRequestError] = useState<string | null>(null);
  const [roundTripNotice, setRoundTripNotice] = useState<string | null>(() => roundTrip?.resetNotice ?? null);
  const pending = useRef(false);
  const contentRef = useRef<HTMLDivElement>(null);
  const handledAttemptRef = useRef<number | null>(null);
  const liveStateRef = useRef({ content, documentIdentity, loading, error });
  liveStateRef.current = { content, documentIdentity, loading, error };

  useEffect(() => {
    if (!roundTrip) return;
    roundTrip.registerCapture(() => {
      const current = liveStateRef.current;
      const scroller = contentRef.current;
      if (!scroller || current.loading || current.error || current.content === null || !current.documentIdentity) {
        return null;
      }
      return {
        kind: current.documentIdentity.kind,
        selectionId: current.documentIdentity.selectionId,
        contentDigest: current.documentIdentity.artifactId,
        anchor: captureMarkdownAnchor(scroller),
      };
    });
    return () => roundTrip.registerCapture(null);
  }, [roundTrip]);

  useLayoutEffect(() => {
    if (!roundTrip) return;
    if (handledAttemptRef.current === roundTrip.attemptKey) return;
    if (loading) return;
    if (error) {
      handledAttemptRef.current = roundTrip.attemptKey;
      if (roundTrip.resetNotice) {
        setRoundTripNotice(roundTrip.resetNotice);
      } else if (roundTrip.restorePosition) {
        setRoundTripNotice("Previously viewed document is no longer available.");
      }
      roundTrip.consumeRestore();
      return;
    }
    if (content === null || !documentIdentity || !contentRef.current) return;
    handledAttemptRef.current = roundTrip.attemptKey;
    if (roundTrip.resetNotice) {
      contentRef.current.scrollTop = 0;
      setRoundTripNotice(roundTrip.resetNotice);
      roundTrip.consumeRestore();
      return;
    }
    if (roundTrip.restorePosition) {
      const decision = evaluateReviewReturn(roundTrip.restorePosition, documentIdentity);
      if (decision.action === "restore") {
        restoreMarkdownAnchor(contentRef.current, roundTrip.restorePosition.anchor);
        setRoundTripNotice(null);
      } else {
        contentRef.current.scrollTop = 0;
        setRoundTripNotice(decision.reason);
      }
      roundTrip.consumeRestore();
    }
  }, [roundTrip, loading, error, content, documentIdentity]);

  const handleRefresh = () => {
    setRoundTripNotice(null);
    onRefresh();
  };
  const requestReview = () => {
    if (pending.current || !canRequest || loading || error || content === null) return;
    pending.current = true;
    setRequesting(true);
    setRequestError(null);
    void onRequest(sessionId).catch(() => {
      setRequestError("Couldn't request independent review. Try again.");
    }).finally(() => { pending.current = false; setRequesting(false); });
  };
  const visibleNotice = roundTripNotice
    ?? (changed && !loading && !error ? "Plan changed. Showing refreshed content." : null);
  const showStepSwitcher = Boolean(
    onSelectStep && availableSteps?.includes("design") && availableSteps.includes("implementation"),
  );
  return <>
    <div className="review-actions">
      {showStepSwitcher && (
        <div className="review-step-switcher" role="group" aria-label="Document step">
          {(["design", "implementation"] as const).map(kind => {
            const active = documentIdentity?.kind === kind;
            return (
              <button
                key={kind}
                type="button"
                data-review-step={kind}
                aria-pressed={active}
                disabled={loading}
                onClick={() => { if (!active) onSelectStep?.(kind); }}
              >
                {kind === "design" ? "Design" : "Plan"}
              </button>
            );
          })}
        </div>
      )}
      <button type="button" data-review-refresh disabled={loading} onClick={handleRefresh}>Refresh plan</button>
      {canRequest && <button type="button" data-review-request disabled={requesting || loading || error || content === null} onClick={requestReview}>
        {requesting ? "Requesting review…" : "Request independent review"}
      </button>}
      {requestError && <span role="alert">{requestError}</span>}
    </div>
    {visibleNotice && !loading && <p className="review-change-notice" role="status">{visibleNotice}</p>}
    {error ? <EmptyState message="This plan is no longer available." action={loading ? undefined : { label: "Retry", onClick: handleRefresh }} />
      : content === null ? <EmptyState message="Loading plan…" /> : (
    <div ref={contentRef} className="review-plan-content" tabIndex={0} role="region" aria-label="Review document">
      <ReactMarkdown remarkPlugins={[remarkGfm]} components={markdownComponents}>{normalizeMarkdownLinkDestinations(content)}</ReactMarkdown>
    </div>
  )}</>;
}

export default memo(ReviewPanel);

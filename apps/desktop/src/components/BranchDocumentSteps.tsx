import { useEffect, useRef, useState } from "react";
import { ChevronRight, FileText, GitBranch, NotebookPen } from "lucide-react";
import type { BranchDocuments, PlanDocumentKind } from "../api";

const sources: Record<string, string> = {
  git_history: "Found in Git history", git_worktree: "Found in worktree changes",
  agent_reported: "Reported by agent", hook_reported: "Reported by coding tool",
  terminal_fallback: "Detected in terminal", user_selected: "Selected by you", legacy: "Saved session document",
};

interface BranchDocumentContentProps {
  sessionId: string;
  documents: BranchDocuments;
  onOpen: (kind: PlanDocumentKind) => void;
  onPreview?: (kind: PlanDocumentKind) => void;
  onUseLatest: (kind: PlanDocumentKind, selectionId?: string) => Promise<void>;
  onReset?: (recoveryId: string) => Promise<void>;
  onRetry?: () => void;
}

type BranchDocumentStepsProps = Omit<BranchDocumentContentProps, "documents"> & {
  documents: BranchDocuments | undefined;
};

function availableSummary(documents: BranchDocuments | undefined): string {
  const hasDesign = documents?.steps.some(step => step.kind === "design" && step.available) ?? false;
  const hasPlan = documents?.steps.some(step => step.kind === "implementation" && step.available) ?? false;
  if (hasDesign && hasPlan) return "Design · Plan available";
  if (hasDesign) return "Design available";
  if (hasPlan) return "Plan available";
  return "Specification and implementation plan";
}

export default function BranchDocumentSteps({ documents, ...props }: BranchDocumentStepsProps) {
  return <details className="branch-documents" aria-label="Design and implementation documents">
    <summary className="session-menu-item">
      <span className="session-menu-icon"><NotebookPen size={16} aria-hidden="true" /></span>
      <span className="session-menu-text">
        <span className="session-menu-label">Design &amp; plan</span>
        <span className="session-menu-description">{availableSummary(documents)}</span>
      </span>
      <ChevronRight className="branch-documents-chevron" size={14} aria-hidden="true" />
    </summary>
    {documents && <BranchDocumentContent {...props} documents={documents} />}
  </details>;
}

function BranchDocumentContent({ sessionId, documents, onOpen, onPreview, onUseLatest, onReset, onRetry }: BranchDocumentContentProps) {
  const [pending, setPending] = useState<PlanDocumentKind | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirmation, setConfirmation] = useState<string | null>(null);
  const [resetPending, setResetPending] = useState(false);
  const resetInFlight = useRef(false);
  const resetButton = useRef<HTMLButtonElement>(null);
  const currentScope = useRef("");
  const scope = `${sessionId}:${documents.branch ?? ""}:${documents.recoveryId ?? ""}`;
  currentScope.current = scope;
  useEffect(() => { setConfirmation(null); setError(null); }, [scope]);
  const cancelReset = () => {
    setConfirmation(null);
    resetButton.current?.focus();
  };
  return <div className="branch-documents-content">
    <div className="branch-documents-meta">
      {documents.branch && <p className="branch-documents-branch"><GitBranch size={14} aria-hidden="true" />{documents.branch}</p>}
      {documents.sharedSessions > 1 && <p className="detail-muted">Shared by {documents.sharedSessions} non-archived sessions</p>}
    </div>
    <ol className="branch-document-steps">
      {(["design", "implementation"] as const).map(kind => {
        const step = documents.steps.find(step => step.kind === kind);
        return <li key={kind}>
          <div className="branch-document-body">
            <button type="button" className="branch-document-open" data-document-kind={kind}
              disabled={!step?.available || resetPending} onClick={() => onOpen(kind)}>
              <FileText size={16} aria-hidden="true" />
              <span className="branch-document-text">
                <span className="branch-document-label">{kind === "design" ? "Design / specification" : "Implementation plan"}</span>
                {step?.title && <strong>{step.title}</strong>}
                <span className="branch-document-state">{step?.available ? "Available · Open document" : step?.pinned ? "Selected document unavailable" : "No document found yet"}</span>
              </span>
              {step?.available && <ChevronRight size={14} aria-hidden="true" />}
            </button>
            {step?.available && onPreview && <button type="button" className="branch-document-preview"
              data-document-preview={kind} disabled={resetPending} onClick={() => onPreview(kind)}>
              Preview beside terminal
            </button>}
            {step?.source && <details className="branch-document-source">
              <summary>{sources[step.source] || "Saved document"}{step.pinned ? " · Pinned" : ""}</summary>
              {step.fileName && <p>{step.fileName}</p>}
            </details>}
            {step?.pinned && <button type="button" className="branch-document-latest" disabled={pending !== null || resetPending}
              onClick={() => {
                if (pending !== null) return;
                setPending(kind); setError(null);
                void onUseLatest(kind, step.selectionId ?? undefined).catch(() => setError("Couldn’t restore the latest document. Try again."))
                  .finally(() => setPending(null));
              }}>{pending === kind ? "Updating…" : "Use latest"}</button>}
          </div>
        </li>;
      })}
    </ol>
    {documents.notice && <p className="branch-document-notice">{documents.notice}</p>}
    {documents.notice && <button type="button" data-document-retry disabled={resetPending} onClick={onRetry}>Try again</button>}
    {documents.recoveryId && <button type="button" data-document-reset ref={resetButton} disabled={resetPending || pending !== null}
      onClick={() => { setError(null); setConfirmation(documents.recoveryId!); }}>Reset saved document choices</button>}
    {confirmation && confirmation === documents.recoveryId && <div role="alertdialog" aria-label="Reset saved document choices" aria-describedby="branch-document-reset-description"
      onKeyDown={event => {
        if (event.key !== "Escape") return;
        event.preventDefault();
        event.stopPropagation();
        if (!resetPending) cancelReset();
      }}>
      <p id="branch-document-reset-description">Reset saved choices for branch <strong>{documents.branch}</strong>? Both document choices and their pins will be cleared for all sessions sharing this branch. The previous record will be preserved. Your documents will remain unchanged.</p>
      <button type="button" data-document-reset-cancel autoFocus disabled={resetPending} onClick={cancelReset}>Cancel</button>
      <button type="button" data-document-reset-confirm disabled={resetPending} onClick={() => {
        if (resetInFlight.current || pending !== null || !onReset) return;
        resetInFlight.current = true; setResetPending(true); setError(null);
        const submittedScope = scope;
        void onReset(confirmation).then(() => {
          if (currentScope.current === submittedScope) setConfirmation(null);
        }).catch(() => {
          if (currentScope.current === submittedScope) {
            setConfirmation(null);
            setError("Couldn’t reset saved choices. Reset may already have applied. Refresh before trying again.");
          }
        }).finally(() => { resetInFlight.current = false; setResetPending(false); });
      }}>{resetPending ? "Resetting…" : "Reset saved document choices"}</button>
    </div>}
    {error && <p role="alert">{error}</p>}
  </div>;
}

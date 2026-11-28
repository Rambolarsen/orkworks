import { useEffect, useRef, useState } from "react";
import { Check, Copy } from "lucide-react";
import type { SessionInfo } from "../api";
import { buildStartupBugReportDraft } from "../startupBugReport";

interface StartupBugReportComposerProps {
  session: SessionInfo;
}

export default function StartupBugReportComposer({ session }: StartupBugReportComposerProps) {
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [generatedDraft, setGeneratedDraft] = useState("");
  const [draftText, setDraftText] = useState("");
  const [copyState, setCopyState] = useState<"idle" | "copied" | "failed">("idle");
  const requestIdRef = useRef(0);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const clearCopyTimer = () => {
    if (copyTimerRef.current) {
      clearTimeout(copyTimerRef.current);
      copyTimerRef.current = null;
    }
  };

  useEffect(() => {
    requestIdRef.current += 1;
    clearCopyTimer();
    setOpen(false);
    setLoading(false);
    setGeneratedDraft("");
    setDraftText("");
    setCopyState("idle");
  }, [session.id, session.startupFailure?.code, session.startupFailure?.occurredAt]);

  useEffect(() => () => {
    requestIdRef.current += 1;
    clearCopyTimer();
  }, []);

  const handleOpen = async () => {
    const nextRequestId = requestIdRef.current + 1;
    requestIdRef.current = nextRequestId;
    setOpen(true);
    setCopyState("idle");
    const fallbackPlatform = window.orkworks?.platform;
    const fetcher = window.orkworks?.prepareStartupBugReport;
    if (!fetcher) {
      const draft = buildStartupBugReportDraft({ session, fallbackPlatform });
      setGeneratedDraft(draft);
      setDraftText(draft);
      setLoading(false);
      return;
    }
    setLoading(true);
    let diagnostics: unknown = null;
    try {
      diagnostics = await fetcher(session.id);
    } catch {
      diagnostics = null;
    }
    if (requestIdRef.current !== nextRequestId) return;
    const draft = buildStartupBugReportDraft({ diagnostics, session, fallbackPlatform });
    setGeneratedDraft(draft);
    setDraftText(draft);
    setLoading(false);
  };

  const handleClose = () => {
    requestIdRef.current += 1;
    clearCopyTimer();
    setOpen(false);
    setLoading(false);
    setCopyState("idle");
  };

  const handleCopy = async () => {
    if (!draftText) return;
    const copyAttemptId = requestIdRef.current;
    clearCopyTimer();
    try {
      await navigator.clipboard.writeText(draftText);
      if (requestIdRef.current !== copyAttemptId) return;
      clearCopyTimer();
      setCopyState("copied");
      copyTimerRef.current = setTimeout(() => {
        copyTimerRef.current = null;
        setCopyState("idle");
      }, 1800);
    } catch {
      if (requestIdRef.current !== copyAttemptId) return;
      clearCopyTimer();
      setCopyState("failed");
    }
  };

  const isEdited = draftText !== generatedDraft;

  return (
    <div className="startup-bug-report">
      {!open ? (
        <div className="startup-bug-report-trigger-row">
          <button
            type="button"
            className="startup-bug-report-button"
            data-prepare-bug-report
            onClick={() => void handleOpen()}
          >
            Prepare bug report
          </button>
        </div>
      ) : (
        <div className="startup-bug-report-panel" data-bug-report-panel>
          <p className="startup-bug-report-hint">
            Review and edit the exact text below before copying. Local paths, prompts, and credentials are excluded automatically.
          </p>
          {loading ? (
            <div className="startup-bug-report-actions">
              <p className="startup-bug-report-loading" data-bug-report-loading>
                Preparing local diagnostics…
              </p>
              <button
                type="button"
                className="startup-bug-report-button"
                data-close-bug-report
                onClick={handleClose}
              >
                Close
              </button>
            </div>
          ) : (
            <>
              <textarea
                className="startup-bug-report-textarea"
                data-bug-report-text
                aria-label="Startup bug report draft"
                rows={14}
                value={draftText}
                onChange={(event) => {
                  setDraftText(event.target.value);
                  if (copyState !== "idle") setCopyState("idle");
                }}
              />
              <div className="startup-bug-report-actions">
                <button
                  type="button"
                  className="startup-bug-report-button startup-bug-report-button--primary"
                  data-copy-bug-report
                  onClick={() => void handleCopy()}
                >
                  {copyState === "copied" ? <Check size={14} aria-hidden="true" /> : <Copy size={14} aria-hidden="true" />}
                  {copyState === "copied" ? "Copied" : "Copy report"}
                </button>
                {isEdited && (
                  <button
                    type="button"
                    className="startup-bug-report-button"
                    data-reset-bug-report
                    onClick={() => {
                      setDraftText(generatedDraft);
                      setCopyState("idle");
                    }}
                  >
                    Reset draft
                  </button>
                )}
                <button
                  type="button"
                  className="startup-bug-report-button"
                  data-close-bug-report
                  onClick={handleClose}
                >
                  Close
                </button>
                {copyState === "failed" && (
                  <span className="startup-bug-report-copy-error" role="alert" data-bug-report-copy-error>
                    Could not copy automatically — select the text above to copy manually.
                  </span>
                )}
              </div>
            </>
          )}
        </div>
      )}
    </div>
  );
}

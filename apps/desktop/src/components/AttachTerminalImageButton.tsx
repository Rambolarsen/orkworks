import { useEffect, useRef, useState } from "react";
import { Paperclip } from "lucide-react";
import { IMAGE_ACCEPT } from "../sessionImages";
import { getTerminal } from "../terminalStore";
import {
  canDeliverLivePaste,
  classifyTerminalDrop,
  encodeLiveImages,
  endLiveImageAttach,
  formatTerminalPaths,
  tryBeginLiveImageAttach,
} from "../terminalDropAndPaste";

export interface AttachTerminalImageButtonProps {
  sessionId: string;
  workspaceIdentity: string;
  disabled?: boolean;
  onError?: (message: string) => void;
}

export default function AttachTerminalImageButton({
  sessionId,
  workspaceIdentity,
  disabled = false,
  onError,
}: AttachTerminalImageButtonProps) {
  const inputRef = useRef<HTMLInputElement>(null);
  const mountedRef = useRef(true);
  const sessionIdRef = useRef(sessionId);
  sessionIdRef.current = sessionId;
  const workspaceIdentityRef = useRef(workspaceIdentity);
  workspaceIdentityRef.current = workspaceIdentity;
  const [busy, setBusy] = useState(false);
  const [announcement, setAnnouncement] = useState("");

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const reportError = (message: string) => {
    if (mountedRef.current) setAnnouncement(message);
    onError?.(message);
  };

  async function handleFiles(files: readonly File[]) {
    if (disabled || !files.length) return;
    const capturedSessionId = sessionIdRef.current;
    const capturedWorkspaceIdentity = workspaceIdentityRef.current;
    const initialHandle = getTerminal(capturedSessionId);
    const interactive =
      initialHandle !== undefined
      && !initialHandle.disposed
      && !initialHandle.ended
      && !initialHandle.unavailable
      && !initialHandle.terminal.options.disableStdin
      && initialHandle.wrapper.isConnected
      && initialHandle.wrapper.style.display !== "none"
      && initialHandle.wrapper.style.visibility !== "hidden";
    if (!interactive) {
      reportError("Terminal is not ready to receive image attachments.");
      return;
    }

    const resolvePath = (file: File) => (
      typeof window.orkworks?.getPathForFile === "function" ? window.orkworks.getPathForFile(file) : ""
    );
    const classified = classifyTerminalDrop(files, resolvePath);
    if (classified.kind === "error") {
      reportError(classified.message);
      return;
    }
    if (classified.kind === "local-paths") {
      try {
        const formatted = formatTerminalPaths(classified.paths, window.orkworks?.platform ?? "linux");
        initialHandle.terminal.focus();
        initialHandle.terminal.paste(formatted);
        if (mountedRef.current) {
          setAnnouncement(
            classified.paths.length === 1
              ? "Attached image path to terminal."
              : `Attached ${classified.paths.length} image paths to terminal.`,
          );
        }
      } catch (error) {
        reportError(error instanceof Error ? error.message : "Could not insert image path.");
      }
      return;
    }

    if (typeof window.orkworks?.attachLiveSessionImages !== "function") {
      reportError("Live terminal image attachments are unavailable.");
      return;
    }
    if (!tryBeginLiveImageAttach(capturedSessionId)) {
      reportError("Still saving the previous image. Try again when it finishes.");
      return;
    }
    try {
      setBusy(true);
      const encoded = await encodeLiveImages(classified.files);
      const backendUrl = await window.orkworks.getBackendUrl();
      const result = await window.orkworks.attachLiveSessionImages(backendUrl, {
        workspacePath: capturedWorkspaceIdentity,
        sessionId: capturedSessionId,
        images: encoded,
      });
      const current = getTerminal(capturedSessionId);
      const allowed = current !== undefined && canDeliverLivePaste({
        mounted: mountedRef.current,
        activeSessionId: sessionIdRef.current,
        capturedSessionId,
        activeWorkspaceIdentity: workspaceIdentityRef.current,
        capturedWorkspaceIdentity,
        starting: false,
        sameHandle: current === initialHandle,
        disposed: current.disposed,
        ended: current.ended,
        unavailable: current.unavailable,
        disableStdin: Boolean(current.terminal.options.disableStdin),
        wrapperConnected: current.wrapper.isConnected,
        wrapperVisible: current.wrapper.style.display !== "none" && current.wrapper.style.visibility !== "hidden",
      });
      if (!allowed) return;
      const formatted = formatTerminalPaths(result.paths, window.orkworks?.platform ?? "linux");
      current.terminal.focus();
      current.terminal.paste(formatted);
      if (mountedRef.current) {
        setAnnouncement(
          result.paths.length === 1
            ? "Attached image path to terminal."
            : `Attached ${result.paths.length} image paths to terminal.`,
        );
      }
    } catch (error) {
      if (
        mountedRef.current
        && sessionIdRef.current === capturedSessionId
        && workspaceIdentityRef.current === capturedWorkspaceIdentity
      ) {
        reportError(error instanceof Error ? error.message : "Could not attach image.");
      }
    } finally {
      endLiveImageAttach(capturedSessionId);
      if (mountedRef.current) setBusy(false);
    }
  }

  return (
    <>
      <button
        type="button"
        data-attach-terminal-image
        aria-label="Attach image"
        title={busy ? "Attaching image…" : "Attach image (PNG, JPEG, or WebP)"}
        disabled={disabled || busy}
        onClick={() => inputRef.current?.click()}
      >
        <Paperclip size={16} aria-hidden="true" />
      </button>
      <input
        ref={inputRef}
        type="file"
        accept={IMAGE_ACCEPT}
        multiple
        tabIndex={-1}
        aria-hidden="true"
        className="sr-only"
        onChange={(event) => {
          const picked = Array.from(event.currentTarget.files ?? []);
          event.currentTarget.value = "";
          void handleFiles(picked);
        }}
      />
      <span className="sr-only" role="status">{announcement}</span>
    </>
  );
}

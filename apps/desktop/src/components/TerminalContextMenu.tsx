import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ClipboardPaste, Copy, TextSelect } from "lucide-react";

export interface TerminalMenuAnchor {
  x: number;
  y: number;
  hasSelection: boolean;
  canPaste: boolean;
}

interface Props {
  anchor: TerminalMenuAnchor;
  onCopy: () => void;
  onPaste?: () => void;
  onSelectAll: () => void;
  onDismiss: () => void;
}

export default function TerminalContextMenu({
  anchor,
  onCopy,
  onPaste,
  onSelectAll,
  onDismiss,
}: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState({ left: anchor.x, top: anchor.y });

  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    const bounds = element.getBoundingClientRect();
    setPosition({
      left: Math.max(8, Math.min(anchor.x, window.innerWidth - bounds.width - 8)),
      top: Math.max(8, Math.min(anchor.y, window.innerHeight - bounds.height - 8)),
    });
    (element.querySelector<HTMLButtonElement>("button:not(:disabled)") ?? element).focus();
    const outside = (event: PointerEvent) => {
      if (!element.contains(event.target as Node)) onDismiss();
    };
    const initialWidth = window.innerWidth;
    const initialHeight = window.innerHeight;
    const dismiss = () => {
      if (window.innerWidth === initialWidth && window.innerHeight === initialHeight) return;
      onDismiss();
    };
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("resize", dismiss);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("resize", dismiss);
    };
  }, [anchor, onDismiss]);

  return createPortal(
    <div
      ref={ref}
      className="session-context-menu terminal-context-menu"
      role="menu"
      aria-label="Terminal actions"
      tabIndex={-1}
      style={{ position: "fixed", ...position }}
      onClick={(event) => event.stopPropagation()}
      onContextMenu={(event) => {
        event.preventDefault();
        event.stopPropagation();
      }}
      onKeyDown={(event) => {
        if (event.key === "Tab") {
          event.preventDefault();
          onDismiss();
          return;
        }
        event.stopPropagation();
        if (event.key === "Escape") {
          event.preventDefault();
          onDismiss();
          return;
        }
        if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
        event.preventDefault();
        const items = [
          ...(ref.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? []),
        ];
        if (!items.length) return;
        const index = items.indexOf(document.activeElement as HTMLButtonElement);
        const next =
          event.key === "Home"
            ? 0
            : event.key === "End"
              ? items.length - 1
              : (index + (event.key === "ArrowUp" ? -1 : 1) + items.length) % items.length;
        items[next].focus();
      }}
    >
      <button
        type="button"
        role="menuitem"
        tabIndex={-1}
        data-terminal-menu-action="copy"
        disabled={!anchor.hasSelection}
        onClick={(event) => {
          event.stopPropagation();
          onCopy();
        }}
      >
        <Copy size={16} aria-hidden="true" />
        <span>Copy</span>
      </button>
      {onPaste && (
        <button
          type="button"
          role="menuitem"
          tabIndex={-1}
          data-terminal-menu-action="paste"
          disabled={!anchor.canPaste}
          onClick={(event) => {
            event.stopPropagation();
            onPaste();
          }}
        >
          <ClipboardPaste size={16} aria-hidden="true" />
          <span>Paste</span>
        </button>
      )}
      <button
        type="button"
        role="menuitem"
        tabIndex={-1}
        data-terminal-menu-action="select-all"
        onClick={(event) => {
          event.stopPropagation();
          onSelectAll();
        }}
      >
        <TextSelect size={16} aria-hidden="true" />
        <span>Select All</span>
      </button>
    </div>,
    document.body,
  );
}

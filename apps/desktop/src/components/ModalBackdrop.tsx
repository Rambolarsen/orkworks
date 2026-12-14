import { useLayoutEffect, useRef, type ReactNode } from "react";

interface ModalBackdropProps {
  className: string;
  labelledBy: string;
  describedBy?: string;
  dismissOnBackdrop?: boolean;
  focusOnOpen?: string;
  returnFocusTo?: HTMLElement;
  onCancel: () => void;
  children: ReactNode;
}

const fallbackSelectors = [
  "[data-shell-settings]",
  ".shell-navigation-menu > summary",
  "[data-shell-create]",
  ".titlebar-open-button",
  "[data-shell-terminal-focus]",
];

export default function ModalBackdrop({ className, labelledBy, describedBy, dismissOnBackdrop, focusOnOpen, returnFocusTo, onCancel, children }: ModalBackdropProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const focusTargets = useRef({ focusOnOpen, returnFocusTo });
  useLayoutEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    const { focusOnOpen, returnFocusTo } = focusTargets.current;
    dialog.showModal();
    if (focusOnOpen) dialog.querySelector<HTMLElement>(focusOnOpen)?.focus();
    return () => {
      dialog.close();
      // Wait for layout switches and a possible handoff to another dialog.
      requestAnimationFrame(() => {
        if (document.querySelector("dialog[open]")) return;
        if (returnFocusTo?.isConnected && returnFocusTo.getClientRects().length > 0 && !returnFocusTo.matches(":disabled")) {
          returnFocusTo.focus({ preventScroll: true });
        }
        if (document.activeElement !== document.body) return;
        for (const selector of fallbackSelectors) {
          const target = [...document.querySelectorAll<HTMLElement>(selector)]
            .find(element => element.getClientRects().length > 0 && !element.matches(":disabled"));
          if (!target) continue;
          target.focus({ preventScroll: true });
          if (document.activeElement === target) return;
        }
      });
    };
  }, []);

  return <dialog ref={ref} className={`modal-backdrop ${className}`}
    aria-labelledby={labelledBy} aria-describedby={describedBy}
    onMouseDown={dismissOnBackdrop ? event => {
      if (event.target === event.currentTarget) {
        event.preventDefault();
        onCancel();
      }
    } : undefined}
    onCancel={event => { event.preventDefault(); onCancel(); }}>
    {children}
  </dialog>;
}

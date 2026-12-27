import { useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { MoreHorizontal } from "lucide-react";
import { useCompactPopover } from "../useCompactPopover";

/** Keep one mounted set of commands so resizing never resets a chooser or a pending confirmation. */
export default function ToolbarCommands({ context, children, panelModes = false }: Readonly<{
  context: ReactNode;
  children: ReactNode;
  panelModes?: boolean;
}>) {
  const label = panelModes ? "More panel views" : "More commands";
  const titleSpace = panelModes ? 100 : 148;
  const row = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const id = useId();
  const focusInline = useRef(false);
  const [collapsed, setCollapsed] = useState(false);
  const [open, setOpen] = useState(false);
  useCompactPopover(collapsed && open, trigger, panel, "end");

  useLayoutEffect(() => {
    const host = row.current!;
    const commands = panel.current!;
    if (!collapsed && focusInline.current) {
      focusInline.current = false;
      commands.querySelector<HTMLButtonElement>("button:enabled")?.focus();
    }
    const measure = () => {
      if (!host.clientWidth) return;
      // Read the natural inline width even when the disclosure is closed.
      if (collapsed) commands.setAttribute("data-measuring", "");
      const width = commands.offsetWidth;
      if (collapsed) commands.removeAttribute("data-measuring");
      // Reserve space for a readable title (including the Recommendations back arrow).
      const overflow = width > 0 && width + titleSpace > host.clientWidth;
      if (overflow === collapsed) return;
      const focused = document.activeElement;
      if (overflow && commands.contains(focused)) setOpen(true);
      if (!overflow) {
        focusInline.current = focused === trigger.current;
        setOpen(false);
      }
      setCollapsed(overflow);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(host);
    // Session state can add, remove or relabel commands without resizing the toolbar.
    const changes = new MutationObserver(measure);
    changes.observe(commands, { childList: true, subtree: true, characterData: true });
    return () => { observer.disconnect(); changes.disconnect(); };
  }, [collapsed, titleSpace]);

  useLayoutEffect(() => {
    if (!open) return;
    const dismiss = (event: Event) => {
      if (event.target instanceof Element && event.target.closest("[data-resume-warning]")) return;
      if (!panel.current?.contains(event.target as Node) && !trigger.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", dismiss);
    document.addEventListener("focusin", dismiss);
    return () => {
      document.removeEventListener("pointerdown", dismiss);
      document.removeEventListener("focusin", dismiss);
    };
  }, [open]);

  return <div className="shell-toolbar-primary" ref={row} onKeyDown={event => {
    if (!open || event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    setOpen(false);
    trigger.current?.focus();
  }}>
    {context}
    {collapsed && <button type="button" ref={trigger} data-toolbar-more={!panelModes || undefined}
      data-panel-more={panelModes || undefined} aria-label={label} title={label}
      aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)}>
      <MoreHorizontal size={17} aria-hidden="true" />
    </button>}
    <div ref={panel} id={id} className="shell-toolbar-commands" data-overflow={collapsed || undefined}
      hidden={collapsed && !open} onClick={event => {
        if (open && (event.target as Element).closest("[data-shell-command], [data-shell-mode]")) setOpen(false);
      }}>
      {children}
    </div>
  </div>;
}

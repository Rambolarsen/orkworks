import { useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { MoreHorizontal } from "lucide-react";
import { useCompactPopover } from "../useCompactPopover";

// Leave room for the title or the controls that stay in the row.
const toolbarVariants = {
  commands: { label: "More commands", reserve: 148 },
  panel: { label: "More panel views", reserve: 100 },
  counts: { label: "Live session counts", reserve: 310 },
};

/** Keep one mounted set of commands so resizing never resets a chooser or a pending confirmation. */
export default function ToolbarCommands({ context, children, variant = "commands" }: Readonly<{
  context: ReactNode;
  children: ReactNode;
  variant?: keyof typeof toolbarVariants;
}>) {
  const { label, reserve } = toolbarVariants[variant];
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
      const target = variant === "counts" ? host.querySelector("select") : commands.querySelector<HTMLButtonElement>("button:enabled");
      target?.focus();
    }
    const measure = () => {
      if (!host.clientWidth) return;
      // Read the natural inline width even when the disclosure is closed.
      if (collapsed) commands.setAttribute("data-measuring", "");
      const width = commands.offsetWidth;
      if (collapsed) commands.removeAttribute("data-measuring");
      const overflow = width > 0 && width + reserve > host.clientWidth;
      if (overflow === collapsed) return;
      const focused = document.activeElement;
      if (overflow && commands.contains(focused)) setOpen(true);
      if (!overflow) {
        focusInline.current = focused === trigger.current || focused === commands;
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
  }, [collapsed, reserve, variant]);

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
    {collapsed && <button type="button" ref={trigger} data-toolbar-more={variant === "commands" || undefined}
      data-panel-more={variant === "panel" || undefined} data-counts-more={variant === "counts" || undefined}
      aria-label={label} title={label}
      aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)}>
      <MoreHorizontal size={17} aria-hidden="true" />
    </button>}
    <div ref={panel} id={id} className="shell-toolbar-commands" data-overflow={collapsed || undefined}
      tabIndex={variant === "counts" && collapsed ? 0 : undefined}
      hidden={collapsed && !open} onClick={event => {
        if (open && (event.target as Element).closest("[data-shell-command], [data-shell-mode]")) setOpen(false);
      }}>
      {children}
    </div>
  </div>;
}

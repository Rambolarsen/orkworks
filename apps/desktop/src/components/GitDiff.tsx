import { useMemo, useRef, useState } from "react";
import { parseGitPatch, splitDiffRows, tokenizeDiffLine, type DiffLine } from "../gitDiff";

const batchSize = 1000;
const contextMarker = { sign: " ", label: "" };
const changeMarkers: Partial<Record<DiffLine["kind"], typeof contextMarker>> = {
  addition: { sign: "+", label: "Added: " },
  deletion: { sign: "−", label: "Removed: " },
};

export default function GitDiff({
  patch,
  path,
  mode,
  minVisibleRows = batchSize,
  onVisibleRowsChange,
}: {
  patch: string;
  path: string;
  mode: "unified" | "split";
  minVisibleRows?: number;
  onVisibleRowsChange?: (rows: number) => void;
}) {
  const [visibleRows, setVisibleRows] = useState(() => Math.max(batchSize, minVisibleRows));
  const effectiveVisibleRows = Math.max(visibleRows, minVisibleRows);
  const diffRegion = useRef<HTMLDivElement>(null);
  const lines = useMemo(() => parseGitPatch(patch), [patch]);
  const split = useMemo(() => mode === "split" ? splitDiffRows(lines) : [], [lines, mode]);
  const code = (line: DiffLine) => <code>{tokenizeDiffLine(line.text).map((token, i) =>
    <span key={i} className={`git-token-${token.kind}`}>{token.text}</span>)}</code>;
  const lineContent = (line: DiffLine) => {
    const marker = changeMarkers[line.kind] ?? contextMarker;
    return <>
      <span className="git-diff-sign" aria-hidden="true">{marker.sign}</span>
      <span className="sr-only">{marker.label}</span>
      {code(line)}
    </>;
  };
  const number = (value: number | null) => <span className="git-diff-number" aria-hidden="true">{value}</span>;
  const annotation = (line: DiffLine, key: number) => <div key={key} data-diff-row={key} className={`git-diff-annotation git-diff-${line.kind}`}><code>{line.text}</code></div>;
  const cell = (line: DiffLine | null, side: "left" | "right", note?: string) => <div className={`git-diff-cell git-diff-${line?.kind ?? "empty"}`}>
    {number(line?.[side === "left" ? "oldLine" : "newLine"] ?? null)}
    {line && lineContent(line)}
    {note && <span className="git-diff-note">{note}</span>}
  </div>;
  const rowCount = mode === "unified" ? lines.length : split.length;
  if (!patch) return null;
  return <><div className={`git-changes-patch git-diff--${mode}`} ref={diffRegion} tabIndex={0} role="region" aria-label={`${mode === "split" ? "Split" : "Unified"} diff for ${path}`}>
    {mode === "split" && <div className="git-diff-sides"><span>Before</span><span>After</span></div>}
    {mode === "unified" ? lines.slice(0, effectiveVisibleRows).map((line, i) => line.kind === "metadata" || line.kind === "hunk" ? annotation(line, i) :
      <div key={i} data-diff-row={i} className={`git-diff-line git-diff-${line.kind}`}>
        {number(line.oldLine)}{number(line.newLine)}{lineContent(line)}
      </div>) : split.slice(0, effectiveVisibleRows).map((row, i) => row.full ? annotation(row.full, i) :
      <div className="git-diff-pair" key={i} data-diff-row={i}>{cell(row.left, "left", row.leftNote)}{cell(row.right, "right", row.rightNote)}</div>)}
  </div>{rowCount > effectiveVisibleRows && <div className="git-diff-more">
    <p role="status">Showing {effectiveVisibleRows.toLocaleString("en-US")} of {rowCount.toLocaleString("en-US")} diff rows.</p>
    <button type="button" data-diff-more onClick={event => {
      if (rowCount - effectiveVisibleRows <= batchSize && event.currentTarget === document.activeElement) {
        diffRegion.current?.focus({ preventScroll: true });
      }
      const next = effectiveVisibleRows + batchSize;
      setVisibleRows(next);
      onVisibleRowsChange?.(next);
    }}>Show next {Math.min(batchSize, rowCount - effectiveVisibleRows).toLocaleString("en-US")}</button>
  </div>}</>;
}

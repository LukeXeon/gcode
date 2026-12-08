import { memo, useMemo, useState } from "react";
import { AnsiUp } from "ansi_up";

import { parseUnifiedDiff, type DiffLine } from "../lib/diff";
import { cn } from "../lib/utils";

interface SplitRow {
  kind: "hunk" | "meta" | "pair";
  text?: string;
  left?: DiffLine | null;
  right?: DiffLine | null;
}

function buildSplitRows(lines: DiffLine[]): SplitRow[] {
  const rows: SplitRow[] = [];
  let i = 0;
  while (i < lines.length) {
    const l = lines[i];
    if (l.kind === "hunk" || l.kind === "meta") {
      rows.push({ kind: l.kind, text: l.text });
      i++;
      continue;
    }
    if (l.kind === "ctx") {
      rows.push({ kind: "pair", left: l, right: l });
      i++;
      continue;
    }
    // Pair consecutive deletions with consecutive additions side-by-side.
    const dels: DiffLine[] = [];
    const adds: DiffLine[] = [];
    while (i < lines.length && lines[i].kind === "del") {
      dels.push(lines[i++]);
    }
    while (i < lines.length && lines[i].kind === "add") {
      adds.push(lines[i++]);
    }
    const n = Math.max(dels.length, adds.length);
    for (let k = 0; k < n; k++) {
      rows.push({ kind: "pair", left: dels[k] ?? null, right: adds[k] ?? null });
    }
  }
  return rows;
}

export const DiffView = memo(function DiffView({
  diff,
  maxLines = 400,
  className,
  allowSplit = false,
}: {
  diff: string;
  maxLines?: number;
  className?: string;
  allowSplit?: boolean;
}) {
  const [mode, setMode] = useState<"unified" | "split">("unified");
  const files = useMemo(() => parseUnifiedDiff(diff), [diff]);
  const lines = useMemo(() => files.flatMap((f) => f.lines), [files]);
  const shown = useMemo(() => lines.slice(0, maxLines), [lines, maxLines]);
  const splitRows = useMemo(() => (mode === "split" ? buildSplitRows(shown) : []), [mode, shown]);

  if (lines.length === 0) return <div className="px-3 py-2 text-[12px] text-subtle">（没有差异）</div>;

  return (
    <div className={cn("selectable overflow-x-auto font-mono text-[11.5px] leading-[1.6]", className)}>
      {allowSplit && (
        <div className="mb-1 flex justify-end px-2">
          <div className="inline-flex rounded-md border border-line bg-sunken p-0.5 font-sans text-[11px]">
            <button
              type="button"
              onClick={() => setMode("unified")}
              className={cn("rounded px-2 py-0.5", mode === "unified" ? "bg-elev text-fg shadow-xs" : "text-muted hover:text-fg")}
            >
              统一
            </button>
            <button
              type="button"
              onClick={() => setMode("split")}
              className={cn("rounded px-2 py-0.5", mode === "split" ? "bg-elev text-fg shadow-xs" : "text-muted hover:text-fg")}
            >
              并排
            </button>
          </div>
        </div>
      )}
      {mode === "unified" ? (
        <table className="w-full border-collapse">
          <tbody>
            {shown.map((l, i) => {
              if (l.kind === "hunk") {
                return (
                  <tr key={i} className="bg-accent-soft text-accent">
                    <td colSpan={3} className="px-3 py-0.5">
                      {l.text}
                    </td>
                  </tr>
                );
              }
              if (l.kind === "meta") {
                return (
                  <tr key={i} className="text-subtle">
                    <td colSpan={3} className="px-3">
                      {l.text}
                    </td>
                  </tr>
                );
              }
              const bg = l.kind === "add" ? "bg-add-line" : l.kind === "del" ? "bg-del-line" : "";
              const fg = l.kind === "add" ? "text-add" : l.kind === "del" ? "text-del" : "";
              return (
                <tr key={i} className={bg}>
                  <td className="w-10 select-none pr-1 text-right align-top text-subtle/70">{l.oldNo ?? ""}</td>
                  <td className="w-10 select-none pr-2 text-right align-top text-subtle/70">{l.newNo ?? ""}</td>
                  <td className={cn("whitespace-pre pr-3", fg)}>
                    <span className="select-none pr-1 opacity-60">{l.kind === "add" ? "+" : l.kind === "del" ? "-" : " "}</span>
                    {l.text}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      ) : (
        <table className="w-full table-fixed border-collapse">
          <tbody>
            {splitRows.map((r, i) => {
              if (r.kind === "hunk") {
                return (
                  <tr key={i} className="bg-accent-soft text-accent">
                    <td colSpan={4} className="px-3 py-0.5">
                      {r.text}
                    </td>
                  </tr>
                );
              }
              if (r.kind === "meta") {
                return (
                  <tr key={i} className="text-subtle">
                    <td colSpan={4} className="px-3">
                      {r.text}
                    </td>
                  </tr>
                );
              }
              const leftBg = r.left?.kind === "del" ? "bg-del-line" : !r.left ? "bg-sunken/40" : "";
              const leftFg = r.left?.kind === "del" ? "text-del" : "";
              const rightBg = r.right?.kind === "add" ? "bg-add-line" : !r.right ? "bg-sunken/40" : "";
              const rightFg = r.right?.kind === "add" ? "text-add" : "";
              return (
                <tr key={i}>
                  <td className={cn("w-9 select-none pr-1.5 text-right align-top text-subtle/70", leftBg)}>{r.left?.oldNo ?? ""}</td>
                  <td className={cn("w-1/2 overflow-hidden whitespace-pre-wrap break-all border-r border-line pr-2 align-top", leftBg, leftFg)}>
                    {r.left?.text ?? ""}
                  </td>
                  <td className={cn("w-9 select-none pr-1.5 text-right align-top text-subtle/70", rightBg)}>{r.right?.newNo ?? ""}</td>
                  <td className={cn("w-1/2 overflow-hidden whitespace-pre-wrap break-all pr-2 align-top", rightBg, rightFg)}>
                    {r.right?.text ?? ""}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
      {lines.length > maxLines && <div className="px-3 py-1 text-subtle">…还有 {lines.length - maxLines} 行</div>}
    </div>
  );
});

export const AnsiOutput = memo(function AnsiOutput({ text, className }: { text: string; className?: string }) {
  const html = useMemo(() => {
    const ansi = new AnsiUp();
    ansi.use_classes = false;
    return ansi.ansi_to_html(text.replace(/\r(?!\n)/g, "\n"));
  }, [text]);
  return <div className={cn("ansi-out selectable", className)} dangerouslySetInnerHTML={{ __html: html }} />;
});

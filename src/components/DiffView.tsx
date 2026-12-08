import { memo, useMemo } from "react";
import { AnsiUp } from "ansi_up";

import { parseUnifiedDiff } from "../lib/diff";
import { cn } from "../lib/utils";

export const DiffView = memo(function DiffView({ diff, maxLines = 400, className }: { diff: string; maxLines?: number; className?: string }) {
  const files = useMemo(() => parseUnifiedDiff(diff), [diff]);
  const lines = files.flatMap((f) => f.lines);
  if (lines.length === 0) return <div className="px-3 py-2 text-[12px] text-subtle">（没有差异）</div>;
  const shown = lines.slice(0, maxLines);
  return (
    <div className={cn("selectable overflow-x-auto font-mono text-[11.5px] leading-[1.6]", className)}>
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
      {lines.length > maxLines && <div className="px-3 py-1 text-subtle">…还有 {lines.length - maxLines} 行</div>}
    </div>
  );
});

const ansi = new AnsiUp();
ansi.use_classes = false;

export const AnsiOutput = memo(function AnsiOutput({ text, className }: { text: string; className?: string }) {
  const html = useMemo(() => ansi.ansi_to_html(text.replace(/\r(?!\n)/g, "\n")), [text]);
  return <div className={cn("ansi-out selectable", className)} dangerouslySetInnerHTML={{ __html: html }} />;
});

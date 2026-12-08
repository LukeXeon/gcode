import { memo, useEffect, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { Check, Copy } from "lucide-react";

import { highlight, normalizeLang } from "../lib/highlight";
import { openPath } from "../lib/ipc";
import { cn } from "../lib/utils";

export function CopyButton({ text, className }: { text: string; className?: string }) {
  const [done, setDone] = useState(false);
  return (
    <button
      type="button"
      title="复制"
      className={cn("inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-subtle hover:bg-hover hover:text-fg", className)}
      onClick={() => {
        void navigator.clipboard.writeText(text).then(() => {
          setDone(true);
          setTimeout(() => setDone(false), 1200);
        });
      }}
    >
      {done ? <Check className="size-3" /> : <Copy className="size-3" />}
      {done ? "已复制" : "复制"}
    </button>
  );
}

export const CodeBlock = memo(function CodeBlock({ code, lang }: { code: string; lang?: string }) {
  const [html, setHtml] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    void highlight(code, lang).then((h) => alive && setHtml(h));
    return () => {
      alive = false;
    };
  }, [code, lang]);
  const l = normalizeLang(lang);
  return (
    <div className="group my-2 overflow-hidden rounded-lg border border-line bg-code">
      <div className="flex items-center justify-between border-b border-line px-2.5 py-1">
        <span className="font-mono text-[11px] text-subtle">{l === "plaintext" ? "text" : l}</span>
        <CopyButton text={code} className="opacity-0 transition-opacity group-hover:opacity-100" />
      </div>
      {html ? (
        <div className="selectable" dangerouslySetInnerHTML={{ __html: html }} />
      ) : (
        <pre className="m-0 overflow-x-auto px-3 py-2.5 font-mono text-[12px] leading-[1.55]">{code}</pre>
      )}
    </div>
  );
});

export const Markdown = memo(function Markdown({ text, streaming }: { text: string; streaming?: boolean }) {
  return (
    <div className={cn("prose-gc selectable", streaming && "gc-caret")}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        components={{
          pre: ({ children }) => <>{children}</>,
          code: ({ className, children }) => {
            const m = /language-([\w+#.-]+)/.exec(className ?? "");
            const text = String(children ?? "");
            const block = m || text.includes("\n");
            if (!block) return <code>{children}</code>;
            return <CodeBlock code={text.replace(/\n$/, "")} lang={m?.[1]} />;
          },
          a: ({ href, children }) => (
            <a
              href={href}
              onClick={(e) => {
                e.preventDefault();
                if (href) void openPath(href);
              }}
            >
              {children}
            </a>
          ),
        }}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
});

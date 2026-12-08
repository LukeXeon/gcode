import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  AlertTriangle,
  ArrowDown,
  Ban,
  Check,
  ChevronRight,
  CircleAlert,
  Copy,
  FilePen,
  FilePlus,
  FileText,
  FolderSearch,
  FolderTree,
  Info,
  ListChecks,
  RefreshCw,
  RotateCcw,
  Search,
  ShieldAlert,
  Sparkles,
  Square,
  Terminal,
  X,
} from "lucide-react";
import { toast } from "sonner";

import type { ApprovalView } from "../bindings/ApprovalView";
import type { ImageAttachment } from "../bindings/ImageAttachment";
import type { SessionInfo } from "../bindings/SessionInfo";
import type { ToolCallView } from "../bindings/ToolCallView";
import type { TurnInfo } from "../bindings/TurnInfo";
import { diffStats } from "../lib/diff";
import { clock, duration, isActive, relPath, TURN_STATUS_LABEL } from "../lib/format";
import { api, errorText } from "../lib/ipc";
import { cn, mod } from "../lib/utils";
import { sendMessage, setUi, useApp } from "../store/app";
import { AnsiOutput, DiffView } from "./DiffView";
import { Markdown } from "./Markdown";
import { Button, Confirm, Pill, Spinner } from "./ui";

const TOOL_ICON: Record<string, typeof FileText> = {
  read: FileText,
  write: FilePlus,
  edit: FilePen,
  multi_edit: FilePen,
  glob: FolderSearch,
  grep: Search,
  ls: FolderTree,
  bash: Terminal,
  bash_output: Terminal,
  bash_kill: Square,
  todo_write: ListChecks,
};

function StatusIcon({ status }: { status: ToolCallView["status"] }) {
  switch (status) {
    case "running":
      return <Spinner />;
    case "background":
      return <span className="size-2 rounded-full bg-accent gc-pulse" title="后台运行中" />;
    case "done":
      return <Check className="size-3.5 text-ok" />;
    case "error":
      return <X className="size-3.5 text-danger" />;
    case "denied":
      return <Ban className="size-3.5 text-warn" />;
  }
}

const ToolCard = memo(function ToolCard({ v, workspace, home, jobRunning }: { v: ToolCallView; workspace: string; home: string; jobRunning: boolean }) {
  const [open, setOpen] = useState(false);
  const Icon = TOOL_ICON[v.tool] ?? Sparkles;
  const isEdit = v.tool === "edit" || v.tool === "write" || v.tool === "multi_edit";
  const stats = v.diff ? diffStats(v.diff) : null;
  const cmd = v.tool === "bash" ? String((v.args as Record<string, unknown>).command ?? "") : null;
  const hasBody = Boolean(v.diff || v.output || cmd);
  const effectiveStatus: ToolCallView["status"] =
    v.status === "background" && !jobRunning ? (v.exitCode !== null && v.exitCode !== 0 ? "error" : "done") : v.status;
  return (
    <div className={cn("rounded-lg border border-line bg-panel", effectiveStatus === "error" && "border-danger/30")}>
      <button
        type="button"
        disabled={!hasBody}
        onClick={() => setOpen((o) => !o)}
        className="flex w-full items-center gap-2 px-2.5 py-1.5 text-left disabled:cursor-default"
      >
        <Icon className="size-3.5 shrink-0 text-muted" />
        <span className="min-w-0 flex-1 truncate text-[12.5px]">{v.summary}</span>
        {stats && (stats.additions > 0 || stats.deletions > 0) && (
          <span className="font-mono text-[11px]">
            <span className="text-add">+{stats.additions}</span> <span className="text-del">-{stats.deletions}</span>
          </span>
        )}
        {v.exitCode !== null && v.exitCode !== 0 && <Pill tone="danger">退出码 {v.exitCode}</Pill>}
        {effectiveStatus === "background" && v.jobId && (
          <span
            role="link"
            onClick={(e) => {
              e.stopPropagation();
              setUi({ right: true, rightTab: "terminal", selectedJob: v.jobId });
            }}
            className="text-[11px] text-accent hover:underline"
          >
            后台 · {v.jobId}
          </span>
        )}
        {v.durationMs !== null && effectiveStatus !== "running" && <span className="text-[11px] text-subtle">{duration(v.durationMs)}</span>}
        <StatusIcon status={effectiveStatus} />
        {hasBody && <ChevronRight className={cn("size-3.5 text-subtle transition-transform", open && "rotate-90")} />}
      </button>
      {cmd && !open && (
        <div className="selectable truncate border-t border-line px-2.5 py-1 font-mono text-[11.5px] text-muted">$ {cmd.split("\n")[0]}</div>
      )}
      {open && (
        <div className="border-t border-line">
          {cmd && <pre className="selectable m-0 whitespace-pre-wrap break-all px-2.5 py-1.5 font-mono text-[11.5px] text-muted">$ {cmd}</pre>}
          {isEdit && v.filePath && (
            <div className="px-2.5 pt-1.5 font-mono text-[11px] text-subtle">{relPath(v.filePath, workspace, home)}</div>
          )}
          {v.diff && <DiffView diff={v.diff} className="max-h-[420px] overflow-y-auto py-1" />}
          {v.output && (
            <div className="max-h-[360px] overflow-y-auto border-t border-line bg-sunken px-2.5 py-1.5">
              <AnsiOutput text={v.output} />
            </div>
          )}
        </div>
      )}
    </div>
  );
});

function ApprovalCard({ v, workspace, home }: { v: ApprovalView; workspace: string; home: string }) {
  const [feedback, setFeedback] = useState("");
  const [denying, setDenying] = useState(false);
  const [busy, setBusy] = useState(false);
  const respond = async (decision: "allow" | "allowAlways" | "deny", buttonIndex?: number) => {
    setBusy(true);
    try {
      await api.respondApproval({ approvalId: v.approvalId, decision, feedback: decision === "deny" ? feedback : undefined, buttonIndex });
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  useEffect(() => {
    if (v.state !== "pending" || v.tool === "external") return;
    const h = (e: KeyboardEvent) => {
      if (mod(e) && e.key === "Enter") {
        const ta = document.activeElement as HTMLTextAreaElement | null;
        if (ta?.tagName === "TEXTAREA" && ta.value.trim()) return;
        e.preventDefault();
        void respond("allow");
      }
    };
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [v.state, v.approvalId]);

  if (v.state !== "pending") {
    const label = {
      allowed: v.decidedBy === "user" ? "你已允许" : "已自动允许",
      denied: v.decidedBy === "user" ? "你已拒绝" : "已自动拒绝",
      expired: "已失效",
      pending: "",
    }[v.state];
    return (
      <div className="flex items-center gap-2 rounded-lg border border-line px-2.5 py-1.5 text-[12px] text-muted">
        {v.state === "allowed" ? <Check className="size-3.5 text-ok" /> : v.state === "denied" ? <Ban className="size-3.5 text-warn" /> : <CircleAlert className="size-3.5" />}
        <span className="truncate">
          {label} · {v.title}
          {v.command ? `：${v.command.split("\n")[0]}` : v.filePath ? `：${relPath(v.filePath, workspace, home)}` : ""}
        </span>
      </div>
    );
  }

  return (
    <div id={`approval-${v.approvalId}`} className="overflow-hidden rounded-lg border border-warn/50 bg-warn-soft/40 shadow-sm">
      <div className="flex items-center gap-2 px-3 py-2">
        <ShieldAlert className="size-4 text-warn" />
        <span className="text-[13px] font-semibold">{v.tool === "external" ? v.title : `需要你批准：${v.title}`}</span>
        {v.dangerous && <Pill tone="danger">高风险</Pill>}
        {v.outsideWorkspace && <Pill tone="warn">工作区外</Pill>}
      </div>
      <div className="space-y-2 px-3 pb-2">
        {v.command && (
          <pre className="selectable m-0 max-h-48 overflow-auto whitespace-pre-wrap break-all rounded-md border border-line bg-bg px-2.5 py-1.5 font-mono text-[12px]">
            $ {v.command}
          </pre>
        )}
        {v.filePath && <div className="font-mono text-[12px] text-muted">{relPath(v.filePath, workspace, home)}</div>}
        {v.previewDiff && (
          <div className="max-h-80 overflow-y-auto rounded-md border border-line bg-bg">
            <DiffView diff={v.previewDiff} />
          </div>
        )}
        {(v.tool === "external" || (!v.command && !v.previewDiff)) && v.details && (
          <pre className="selectable m-0 max-h-48 overflow-auto whitespace-pre-wrap break-all rounded-md border border-line bg-bg px-2.5 py-1.5 font-mono text-[11.5px] text-muted">
            {v.details}
          </pre>
        )}
        {denying && (
          <textarea
            autoFocus
            value={feedback}
            onChange={(e) => setFeedback(e.target.value)}
            placeholder="可选：告诉 Gemini 为什么拒绝、应该怎么做（会在这一轮结束后发送）"
            className="h-16 w-full resize-none rounded-md border border-line-strong bg-bg px-2 py-1.5 text-[12.5px] outline-none focus:border-accent"
          />
        )}
      </div>
      <div className="flex flex-wrap items-center gap-2 border-t border-warn/30 bg-bg/60 px-3 py-2">
        {v.tool === "external" ? (
          v.buttons.map((b, i) => (
            <Button key={b} size="sm" variant={i === v.buttons.length - 1 ? "primary" : "secondary"} loading={busy} onClick={() => respond("allow", i)}>
              {b}
            </Button>
          ))
        ) : (
          <>
            <Button size="sm" variant="primary" loading={busy} onClick={() => respond("allow")}>
              允许 <span className="opacity-70">⌘↩</span>
            </Button>
            {v.suggestedRule && (
              <Button size="sm" disabled={busy} onClick={() => respond("allowAlways")} title={`写入项目规则 .gcode/settings.json：${v.suggestedRule}`}>
                本项目始终允许 <code className="font-mono text-[11px] text-muted">{v.suggestedRule}</code>
              </Button>
            )}
            {denying ? (
              <Button size="sm" variant="danger" disabled={busy} onClick={() => respond("deny")}>
                确认拒绝
              </Button>
            ) : (
              <Button size="sm" variant="ghost" disabled={busy} onClick={() => setDenying(true)}>
                拒绝…
              </Button>
            )}
          </>
        )}
      </div>
    </div>
  );
}

function ProgressLine({ title, steps, active }: { title: string | null; steps: string[]; active: boolean }) {
  const [open, setOpen] = useState(false);
  const last = steps[steps.length - 1];
  return (
    <div className="text-[12px] text-subtle">
      <button type="button" onClick={() => setOpen((o) => !o)} className="flex max-w-full items-center gap-1.5 hover:text-muted">
        <Sparkles className={cn("size-3.5 shrink-0", active && "text-accent gc-pulse")} />
        <span className="truncate">
          Gemini：{title ?? "处理中"}
          {last && !open ? ` · ${last}` : ""}
        </span>
        {steps.length > 0 && <ChevronRight className={cn("size-3 shrink-0 transition-transform", open && "rotate-90")} />}
      </button>
      {open && (
        <ul className="ml-5 mt-1 space-y-0.5 border-l border-line pl-3">
          {steps.map((s, i) => (
            <li key={i} className="selectable">
              {s}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function Notice({ level, text }: { level: "info" | "warning" | "error"; text: string }) {
  const Icon = level === "error" ? CircleAlert : level === "warning" ? AlertTriangle : Info;
  return (
    <div
      className={cn(
        "flex items-start gap-2 rounded-lg px-3 py-1.5 text-[12.5px]",
        level === "error" && "bg-danger-soft text-danger",
        level === "warning" && "bg-warn-soft text-warn",
        level === "info" && "bg-sunken text-muted",
      )}
    >
      <Icon className="mt-0.5 size-3.5 shrink-0" />
      <span className="selectable whitespace-pre-wrap">{text}</span>
    </div>
  );
}

function AssistantBlock({ markdown, streaming }: { markdown: string; streaming: boolean }) {
  const [copied, setCopied] = useState(false);
  const copy = () => {
    void navigator.clipboard.writeText(markdown).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  };
  return (
    <div className="group py-1">
      <Markdown text={markdown} streaming={streaming} />
      {!streaming && markdown.trim().length > 0 && (
        <div className="mt-1 flex items-center gap-1 opacity-0 transition-opacity group-hover:opacity-100">
          <button
            type="button"
            onClick={copy}
            className="flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-subtle hover:bg-hover hover:text-fg"
            title="复制 Markdown 原文"
          >
            {copied ? <Check className="size-3 text-ok" /> : <Copy className="size-3" />}
            {copied ? "已复制" : "复制"}
          </button>
        </div>
      )}
    </div>
  );
}

function TurnDivider({
  turn,
  toolCount,
  onRewind,
  onRetry,
}: {
  turn: TurnInfo;
  toolCount: number;
  onRewind: () => void;
  onRetry?: () => void;
}) {
  const active = isActive(turn.status);
  const end = turn.endedAt ?? (active ? Date.now() : null);
  const canRetry = !active && (turn.status === "error" || turn.status === "stopped" || turn.status === "interrupted") && Boolean(turn.userText.trim());
  return (
    <div className="group flex items-center gap-2 pt-5 text-[11px] text-subtle">
      <span className="font-medium">#{turn.index}</span>
      <span>{clock(turn.startedAt)}</span>
      {turn.model && <span>· {turn.model}</span>}
      <span
        className={cn(
          turn.status === "error" && "text-danger",
          turn.status === "awaitingApproval" && "text-warn",
          (turn.status === "running" || turn.status === "sending") && "text-accent",
        )}
      >
        · {TURN_STATUS_LABEL[turn.status]}
      </span>
      {toolCount > 0 && <span>· {toolCount} 次工具</span>}
      {end && !active && <span>· {duration(end - turn.startedAt)}</span>}
      {turn.rewound && <Pill>已回滚</Pill>}
      <div className="h-px flex-1 bg-line" />
      {canRetry && onRetry && (
        <button type="button" onClick={onRetry} className="flex items-center gap-1 opacity-0 transition-opacity hover:text-fg group-hover:opacity-100" title="重新发送这一轮消息">
          <RefreshCw className="size-3" /> 重试
        </button>
      )}
      {!turn.rewound && !active && (
        <button type="button" onClick={onRewind} className="flex items-center gap-1 opacity-0 transition-opacity hover:text-fg group-hover:opacity-100" title="把文件恢复到这一轮开始之前">
          <RotateCcw className="size-3" /> 回滚到此轮之前
        </button>
      )}
    </div>
  );
}

const MAX_ATTACHMENT_CACHE = 60;
const attachmentDataCache = new Map<string, string>();

function cacheAttachment(path: string, url: string) {
  if (attachmentDataCache.size >= MAX_ATTACHMENT_CACHE) {
    const oldest = attachmentDataCache.keys().next().value;
    if (oldest !== undefined) attachmentDataCache.delete(oldest);
  }
  attachmentDataCache.set(path, url);
}

function AttachmentThumb({ img, onPreview }: { img: ImageAttachment; onPreview: (src: string, name: string) => void }) {
  const [src, setSrc] = useState<string | null>(() => attachmentDataCache.get(img.path) ?? null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const cached = attachmentDataCache.get(img.path);
    if (cached) {
      setSrc(cached);
      return;
    }
    let alive = true;
    void api
      .readAttachmentDataUrl(img.path)
      .then((url) => {
        if (!alive) return;
        if (url) {
          cacheAttachment(img.path, url);
          setSrc(url);
        } else {
          setFailed(true);
        }
      })
      .catch(() => {
        if (alive) setFailed(true);
      });
    return () => {
      alive = false;
    };
  }, [img.path]);

  if (failed) {
    return (
      <div className="flex h-20 w-24 items-center justify-center rounded-lg border border-line bg-sunken px-2 text-center text-[11px] text-subtle" title={img.path}>
        {img.name}
      </div>
    );
  }
  if (!src) {
    return <div className="h-24 w-24 animate-pulse rounded-lg border border-line bg-sunken" />;
  }
  return (
    <button
      type="button"
      onClick={() => onPreview(src, img.name)}
      title={img.name}
      className="group relative overflow-hidden rounded-lg border border-line-strong bg-sunken transition-transform hover:scale-[1.01]"
    >
      <img src={src} alt={img.name} className="max-h-44 max-w-[240px] object-cover" />
    </button>
  );
}

function UserBubble({
  text,
  images,
  onPreview,
}: {
  text: string;
  images?: ImageAttachment[];
  onPreview: (src: string, name: string) => void;
}) {
  const hasImages = Boolean(images && images.length > 0);
  return (
    <div className="flex justify-end">
      <div className="max-w-[85%] space-y-2 rounded-2xl rounded-tr-md bg-accent-soft px-3.5 py-2 text-[13.5px] leading-relaxed">
        {hasImages && (
          <div className="flex flex-wrap gap-2">
            {images!.map((img) => (
              <AttachmentThumb key={img.path} img={img} onPreview={onPreview} />
            ))}
          </div>
        )}
        {text && <div className="selectable whitespace-pre-wrap break-words">{text}</div>}
      </div>
    </div>
  );
}

function VirtualBlocks({ blocks, scroller }: { blocks: ReactNode[]; scroller: React.RefObject<HTMLDivElement | null> }) {
  const virtualizer = useVirtualizer({
    count: blocks.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => 220,
    overscan: 6,
  });
  return (
    <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
      {virtualizer.getVirtualItems().map((v) => (
        <div
          key={v.key}
          data-index={v.index}
          ref={virtualizer.measureElement}
          style={{ position: "absolute", top: 0, left: 0, width: "100%", transform: `translateY(${v.start}px)` }}
        >
          {blocks[v.index]}
        </div>
      ))}
    </div>
  );
}

export function Timeline({ session }: { session: SessionInfo }) {
  const data = useApp((s) => s.data[session.id]);
  const home = useApp((s) => s.homeDir);
  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const [showJump, setShowJump] = useState(false);
  const [rewindTurn, setRewindTurn] = useState<TurnInfo | null>(null);
  const [previewImg, setPreviewImg] = useState<{ src: string; name: string } | null>(null);

  useEffect(() => {
    if (!previewImg) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setPreviewImg(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [previewImg]);

  const turns = useMemo(() => new Map((data?.turns ?? []).map((t) => [t.id, t])), [data?.turns]);
  const queuedTurnIds = useMemo(
    () => new Set((data?.turns ?? []).filter((t) => t.status === "queued").map((t) => t.id)),
    [data?.turns],
  );
  const runningJobs = useMemo(
    () => new Set((data?.jobs ?? []).filter((j) => j.status === "running").map((j) => j.jobId)),
    [data?.jobs],
  );
  const items = data?.items ?? [];
  const visibleItems = useMemo(
    () => items.filter((it) => it.turnId === null || !queuedTurnIds.has(it.turnId)),
    [items, queuedTurnIds],
  );
  const toolCounts = useMemo(() => {
    const m = new Map<number, number>();
    for (const it of visibleItems) {
      if (it.turnId !== null && it.data.type === "toolCall") {
        m.set(it.turnId, (m.get(it.turnId) ?? 0) + 1);
      }
    }
    return m;
  }, [visibleItems]);
  const lastActiveTurn = useMemo(
    () => [...(data?.turns ?? [])].reverse().find((t) => isActive(t.status) && t.status !== "queued"),
    [data?.turns],
  );

  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [visibleItems, data?.turns]);

  useEffect(() => {
    stick.current = true;
    const el = scroller.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [session.id]);

  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    const near = el.scrollHeight - el.scrollTop - el.clientHeight < 140;
    stick.current = near;
    setShowJump(!near);
  };

  // Group items by turnId so that a turn's items stay together even if a queued turn was
  // inserted earlier, and queued turns are excluded (they live pinned above the Composer).
  const turnItemMap = new Map<number, typeof visibleItems>();
  const slots: Array<{ kind: "turn"; turnId: number } | { kind: "loose"; item: (typeof visibleItems)[number] }> = [];
  for (const it of visibleItems) {
    if (it.turnId === null) {
      slots.push({ kind: "loose", item: it });
    } else {
      let list = turnItemMap.get(it.turnId);
      if (!list) {
        list = [];
        turnItemMap.set(it.turnId, list);
        slots.push({ kind: "turn", turnId: it.turnId });
      }
      list.push(it);
    }
  }

  const renderItem = (it: (typeof visibleItems)[number], active: boolean): ReactNode => {
    const d = it.data;
    switch (d.type) {
      case "userMessage":
        return <UserBubble key={it.id} text={d.text} images={d.images} onPreview={(src, name) => setPreviewImg({ src, name })} />;
      case "assistantMessage":
        return <AssistantBlock key={it.id} markdown={d.markdown} streaming={d.partial && active} />;
      case "progress":
        return <ProgressLine key={it.id} title={d.title} steps={d.steps} active={active} />;
      case "toolCall":
        return (
          <ToolCard
            key={it.id}
            v={d}
            workspace={session.workspace}
            home={home}
            jobRunning={Boolean(d.jobId && runningJobs.has(d.jobId))}
          />
        );
      case "approval":
        return <ApprovalCard key={it.id} v={d} workspace={session.workspace} home={home} />;
      case "notice":
        return <Notice key={it.id} level={d.level} text={d.text} />;
    }
  };

  const blocks: ReactNode[] = slots.map((slot, idx) => {
    if (slot.kind === "loose") {
      return (
        <div key={`l${slot.item.id}`} className="space-y-2.5">
          {renderItem(slot.item, false)}
        </div>
      );
    }
    const t = turns.get(slot.turnId);
    const active = t ? isActive(t.status) : false;
    const list = turnItemMap.get(slot.turnId) ?? [];
    return (
      <div key={`t${slot.turnId}-${idx}`} className={cn("space-y-2.5", t?.rewound && "opacity-45")}>
        {t && (
          <TurnDivider
            key={`d${t.id}`}
            turn={t}
            toolCount={toolCounts.get(t.id) ?? 0}
            onRewind={() => setRewindTurn(t)}
            onRetry={() => void sendMessage(session.id, t.userText)}
          />
        )}
        {list.map((it) => renderItem(it, active))}
      </div>
    );
  });

  const waiting = lastActiveTurn?.status === "sending";

  return (
    <div className="relative min-h-0 flex-1">
      <div ref={scroller} onScroll={onScroll} className="h-full overflow-y-auto">
        <div className="mx-auto max-w-[860px] px-6 pb-8 pt-2">
          {!data?.loaded ? (
            <div className="flex h-40 items-center justify-center">
              <Spinner />
            </div>
          ) : visibleItems.length === 0 ? (
            <EmptySession session={session} />
          ) : visibleItems.length >= 40 && blocks.length >= 10 ? (
            <VirtualBlocks blocks={blocks} scroller={scroller} />
          ) : (
            blocks
          )}
          {waiting && (
            <div className="mt-3 flex items-center gap-2 text-[12px] text-subtle">
              <Spinner /> 正在交给 Gemini…
            </div>
          )}
        </div>
      </div>
      {showJump && (
        <button
          type="button"
          onClick={() => {
            const el = scroller.current;
            if (el) el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
          }}
          className="absolute bottom-3 left-1/2 flex -translate-x-1/2 items-center gap-1 rounded-full border border-line-strong bg-elev px-3 py-1 text-[12px] shadow-lg hover:bg-hover"
        >
          <ArrowDown className="size-3.5" /> 回到底部
        </button>
      )}
      <Confirm
        open={rewindTurn !== null}
        onClose={() => setRewindTurn(null)}
        title={`回滚到第 ${rewindTurn?.index ?? ""} 轮之前`}
        danger
        confirmText="回滚"
        body="GCode 会把这一轮及之后由工具修改过的文件恢复到这一轮开始之前的内容，并在下一条消息里告诉 Gemini。通过 bash 命令产生的改动无法自动恢复。"
        onConfirm={async () => {
          if (!rewindTurn) return;
          try {
            const r = await api.rewind(session.id, rewindTurn.id);
            toast.success(r.length ? `已恢复 ${r.length} 个文件` : "没有需要恢复的文件");
          } catch (e) {
            toast.error(errorText(e));
            throw e;
          }
        }}
      />
      {previewImg && (
        <div
          onClick={() => setPreviewImg(null)}
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-6 backdrop-blur-[2px]"
        >
          <div onClick={(e) => e.stopPropagation()} className="relative max-h-[90vh] max-w-[90vw]">
            <img src={previewImg.src} alt={previewImg.name} className="max-h-[85vh] max-w-[88vw] rounded-lg object-contain shadow-2xl" />
            <button
              type="button"
              title="关闭（Esc）"
              onClick={() => setPreviewImg(null)}
              className="absolute -right-3 -top-3 flex size-7 items-center justify-center rounded-full bg-elev text-fg shadow-lg hover:bg-hover"
            >
              <X className="size-4" />
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function EmptySession({ session }: { session: SessionInfo }) {
  const examples = ["阅读这个项目，告诉我它的结构和主要模块", "找出并修复 TypeScript 类型错误", "为最近改动的函数补充单元测试", "运行测试，修复失败的用例"];
  return (
    <div className="flex flex-col items-center pt-[14vh] text-center">
      <div className="mb-1 text-[15px] font-semibold">开始一个任务</div>
      <div className="mb-5 text-[12.5px] text-subtle">
        GCode 会在 Gemini 的任务模式里执行，文件读写和命令在本机 <span className="font-mono">{session.workspace}</span> 中进行。
      </div>
      <div className="grid w-full max-w-[560px] grid-cols-2 gap-2">
        {examples.map((e) => (
          <button
            key={e}
            type="button"
            onClick={() => useApp.setState((s) => ({ drafts: { ...s.drafts, [session.id]: e }, ui: { ...s.ui, focusComposer: Date.now() } }))}
            className="rounded-lg border border-line px-3 py-2 text-left text-[12.5px] text-muted hover:bg-hover hover:text-fg"
          >
            {e}
          </button>
        ))}
      </div>
    </div>
  );
}

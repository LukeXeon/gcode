import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ArrowUp, AtSign, Bot, Shield, ShieldAlert, Square, ShieldCheck, ShieldOff, ClipboardList } from "lucide-react";
import { toast } from "sonner";

import type { PermissionMode } from "../bindings/PermissionMode";
import type { SessionInfo } from "../bindings/SessionInfo";
import { isActive, MODE_HINT, MODE_LABEL, MODES } from "../lib/format";
import { api, errorText } from "../lib/ipc";
import { cn, mod } from "../lib/utils";
import { EMPTY_LIST, sendMessage, setDraft, setUi, updateSession, useApp } from "../store/app";
import { Select } from "./ui";

export const MODE_ICON: Record<PermissionMode, typeof Shield> = {
  ask: Shield,
  acceptEdits: ShieldCheck,
  plan: ClipboardList,
  bypass: ShieldOff,
};

interface Suggestion {
  key: string;
  label: string;
  hint?: string;
  apply: () => void;
}

export function ModeSelect({ session, side = "top" }: { session: SessionInfo; side?: "top" | "bottom" }) {
  const Icon = MODE_ICON[session.mode];
  return (
    <Select<PermissionMode>
      value={session.mode}
      side={side}
      title="权限模式"
      icon={<Icon className={cn("size-3.5", session.mode === "bypass" && "text-danger")} />}
      className={cn(session.mode === "bypass" && "text-danger hover:text-danger")}
      options={MODES.map((m) => ({ value: m, label: MODE_LABEL[m], hint: MODE_HINT[m] }))}
      onChange={(mode) => void updateSession({ id: session.id, mode })}
    />
  );
}

export function ModelSelect({ session, side = "top" }: { session: SessionInfo; side?: "top" | "bottom" }) {
  const models = useApp((s) => s.gemini?.models ?? EMPTY_LIST);
  const current = useApp((s) => s.gemini?.currentModel ?? null);
  const def = useApp((s) => s.settings?.defaultModel ?? null);
  const options = [
    { value: "__default__", label: `默认${def ? `（${def}）` : current ? `（当前 ${current}）` : ""}`, hint: "使用设置里的默认模型，未设置时沿用 Gemini 当前模型" },
    ...models.map((m) => ({ value: m, label: m })),
  ];
  return (
    <Select<string>
      value={session.model ?? "__default__"}
      side={side}
      title="Gemini 模型（任务模式）"
      icon={<Bot className="size-3.5" />}
      renderLabel={(v) => (v === "__default__" ? (def ?? current ?? "模型") : v)}
      options={options}
      onChange={(v) => void updateSession(v === "__default__" ? { id: session.id, clearModel: true } : { id: session.id, model: v })}
    />
  );
}

export function Composer({ session }: { session: SessionInfo }) {
  const draft = useApp((s) => s.drafts[session.id] ?? "");
  const focusTick = useApp((s) => s.ui.focusComposer);
  const data = useApp((s) => s.data[session.id]);
  const models = useApp((s) => s.gemini?.models ?? EMPTY_LIST);
  const ready = useApp((s) => s.gemini?.phase === "ready" || s.gemini?.phase === "busy");
  const ta = useRef<HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const [caret, setCaret] = useState(0);
  const [sugs, setSugs] = useState<Suggestion[]>([]);
  const [sel, setSel] = useState(0);

  const activeTurn = useMemo(() => [...(data?.turns ?? [])].reverse().find((t) => isActive(t.status) && t.status !== "queued"), [data?.turns]);
  const queued = (data?.turns ?? []).filter((t) => t.status === "queued").length;
  const pending = (data?.items ?? []).filter((i) => i.data.type === "approval" && i.data.state === "pending");

  useEffect(() => {
    ta.current?.focus();
  }, [focusTick, session.id]);

  useLayoutEffect(() => {
    const el = ta.current;
    if (!el) return;
    el.style.height = "0px";
    el.style.height = `${Math.min(260, Math.max(44, el.scrollHeight))}px`;
  }, [draft]);

  const replaceToken = (start: number, end: number, text: string) => {
    const next = draft.slice(0, start) + text + draft.slice(end);
    setDraft(session.id, next);
    setSugs([]);
    requestAnimationFrame(() => {
      const el = ta.current;
      if (el) {
        el.focus();
        const p = start + text.length;
        el.setSelectionRange(p, p);
        setCaret(p);
      }
    });
  };

  const runCommand = (fn: () => void | Promise<void>) => {
    setDraft(session.id, "");
    setSugs([]);
    void Promise.resolve(fn()).catch((e) => toast.error(errorText(e)));
  };

  // Compute suggestions for the token at the caret.
  useEffect(() => {
    let alive = true;
    const before = draft.slice(0, caret);
    const slash = /^\/(\S*)$/.exec(before);
    if (slash) {
      const q = slash[1].toLowerCase();
      const cmds: Suggestion[] = [
        { key: "new", label: "/new", hint: "新建会话", apply: () => runCommand(() => setUi({ dialog: "newSession" })) },
        { key: "stop", label: "/stop", hint: "停止当前轮次", apply: () => runCommand(() => api.stop(session.id).then(() => undefined)) },
        { key: "settings", label: "/settings", hint: "打开设置", apply: () => runCommand(() => setUi({ dialog: "settings" })) },
        {
          key: "rewind",
          label: "/rewind",
          hint: "撤销最后一轮的文件改动",
          apply: () =>
            runCommand(async () => {
              const last = [...(data?.turns ?? [])].reverse().find((t) => !t.rewound && !isActive(t.status));
              if (!last) throw new Error("没有可以回滚的轮次");
              const r = await api.rewind(session.id, last.id);
              toast.success(`已回滚第 ${last.index} 轮，恢复了 ${r.length} 个文件`);
            }),
        },
        ...MODES.map((m) => ({
          key: `mode-${m}`,
          label: `/mode ${m}`,
          hint: `权限模式：${MODE_LABEL[m]}`,
          apply: () => runCommand(() => updateSession({ id: session.id, mode: m }).then(() => undefined)),
        })),
        ...models.map((m) => ({
          key: `model-${m}`,
          label: `/model ${m}`,
          hint: "切换模型",
          apply: () => runCommand(() => updateSession({ id: session.id, model: m }).then(() => undefined)),
        })),
      ];
      setSugs(cmds.filter((c) => c.label.slice(1).toLowerCase().replace(" ", "").includes(q.replace(" ", ""))));
      setSel(0);
      return;
    }
    const at = /(^|\s)@([^\s@]*)$/.exec(before);
    if (at) {
      const q = at[2];
      const start = caret - q.length - 1;
      const t = setTimeout(() => {
        void api.searchFiles(session.workspace, q, 30).then((files) => {
          if (!alive) return;
          setSugs(files.map((f) => ({ key: f, label: f, apply: () => replaceToken(start, caret, `@${f} `) })));
          setSel(0);
        });
      }, 80);
      return () => {
        alive = false;
        clearTimeout(t);
      };
    }
    setSugs([]);
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [draft, caret, session.id, models.join(",")]);

  const submit = () => {
    if (!draft.trim()) return;
    void sendMessage(session.id, draft);
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (composing.current || e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (sugs.length > 0) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setSel((s) => (s + 1) % sugs.length);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setSel((s) => (s - 1 + sugs.length) % sugs.length);
        return;
      }
      if (e.key === "Enter" || e.key === "Tab") {
        e.preventDefault();
        sugs[sel]?.apply();
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setSugs([]);
        return;
      }
    }
    if (e.key === "Enter" && !e.shiftKey && !mod(e)) {
      e.preventDefault();
      submit();
    }
    if (e.key === "." && mod(e) && activeTurn) {
      e.preventDefault();
      void api.stop(session.id).catch((err) => toast.error(errorText(err)));
    }
  };

  return (
    <div className="mx-auto w-full max-w-[860px] px-6 pb-4">
      {pending.length > 0 && (
        <button
          type="button"
          onClick={() => {
            const first = pending[0];
            if (first.data.type === "approval") document.getElementById(`approval-${first.data.approvalId}`)?.scrollIntoView({ behavior: "smooth", block: "center" });
          }}
          className="mb-2 flex w-full items-center gap-2 rounded-lg border border-warn/40 bg-warn-soft px-3 py-1.5 text-left text-[12.5px] text-warn"
        >
          <ShieldAlert className="size-4" />
          有 {pending.length} 个操作等待你批准，点击查看
        </button>
      )}
      <div className="relative rounded-xl border border-line-strong bg-elev shadow-sm focus-within:border-accent/60">
        {sugs.length > 0 && (
          <div className="absolute bottom-full left-0 mb-1.5 max-h-72 w-full overflow-y-auto rounded-lg border border-line-strong bg-elev p-1 shadow-xl">
            {sugs.map((s, i) => (
              <button
                key={s.key}
                type="button"
                onMouseDown={(e) => {
                  e.preventDefault();
                  s.apply();
                }}
                onMouseEnter={() => setSel(i)}
                className={cn("flex w-full items-center gap-2 rounded-md px-2 py-1 text-left", i === sel && "bg-active")}
              >
                {s.label.startsWith("/") ? null : <AtSign className="size-3.5 text-subtle" />}
                <span className="truncate font-mono text-[12px]">{s.label}</span>
                {s.hint && <span className="ml-auto shrink-0 text-[11.5px] text-subtle">{s.hint}</span>}
              </button>
            ))}
          </div>
        )}
        <textarea
          ref={ta}
          value={draft}
          rows={1}
          spellCheck={false}
          placeholder={ready ? "描述你要完成的编码任务…  （@ 引用文件，/ 命令，Shift+Enter 换行）" : "Gemini 尚未就绪，消息会在就绪后发送失败，请先查看底部状态栏"}
          onChange={(e) => {
            setDraft(session.id, e.target.value);
            setCaret(e.target.selectionStart);
          }}
          onSelect={(e) => setCaret((e.target as HTMLTextAreaElement).selectionStart)}
          onCompositionStart={() => (composing.current = true)}
          onCompositionEnd={() => (composing.current = false)}
          onKeyDown={onKeyDown}
          className="block w-full resize-none bg-transparent px-3.5 pt-3 pb-1 text-[13.5px] leading-relaxed outline-none placeholder:text-subtle"
        />
        <div className="flex items-center gap-1 px-2 pb-2">
          <ModeSelect session={session} />
          <ModelSelect session={session} />
          {queued > 0 && <span className="ml-1 text-[11.5px] text-subtle">已排队 {queued} 条</span>}
          <div className="flex-1" />
          {activeTurn ? (
            <button
              type="button"
              title="停止（⌘.）"
              onClick={() => void api.stop(session.id).catch((e) => toast.error(errorText(e)))}
              className="flex size-7 items-center justify-center rounded-lg bg-fg text-bg hover:opacity-85"
            >
              <Square className="size-3 fill-current" />
            </button>
          ) : null}
          <button
            type="button"
            title="发送（Enter）"
            disabled={!draft.trim()}
            onClick={submit}
            className="flex size-7 items-center justify-center rounded-lg bg-accent text-accent-fg hover:brightness-110 disabled:opacity-35"
          >
            <ArrowUp className="size-4" />
          </button>
        </div>
      </div>
    </div>
  );
}

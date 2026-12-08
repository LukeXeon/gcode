import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ArrowUp, AtSign, Bot, Clock, CornerDownRight, CornerUpLeft, ImagePlus, Shield, ShieldAlert, Square, ShieldCheck, ShieldOff, ClipboardList, X } from "lucide-react";
import { toast } from "sonner";

import type { PermissionMode } from "../bindings/PermissionMode";
import type { SessionInfo } from "../bindings/SessionInfo";
import { isActive, MODE_HINT, MODE_LABEL, MODES } from "../lib/format";
import { api, errorText } from "../lib/ipc";
import { cn, mod } from "../lib/utils";
import {
  addDraftImages,
  cancelQueuedTurn,
  EMPTY_LIST,
  removeDraftImage,
  sendMessage,
  setDraft,
  setUi,
  updateSession,
  useApp,
  type DraftImage,
} from "../store/app";
import { Select } from "./ui";

const MAX_IMAGES = 8;
const MAX_IMAGE_BYTES = 8 * 1024 * 1024;
const ALLOWED_MIMES = new Set(["image/png", "image/jpeg", "image/jpg", "image/gif", "image/webp"]);

function inferMime(file: File): string | null {
  const t = file.type.toLowerCase();
  if (ALLOWED_MIMES.has(t)) return t === "image/jpg" ? "image/jpeg" : t;
  const ext = file.name.split(".").pop()?.toLowerCase() ?? "";
  if (ext === "png") return "image/png";
  if (ext === "jpg" || ext === "jpeg") return "image/jpeg";
  if (ext === "gif") return "image/gif";
  if (ext === "webp") return "image/webp";
  return null;
}

function readImageFile(file: File): Promise<DraftImage> {
  return new Promise((resolve, reject) => {
    const mime = inferMime(file);
    if (!mime) {
      reject(new Error(`不支持的图片格式：${file.name || file.type || "未知"}（支持 PNG/JPG/GIF/WebP）`));
      return;
    }
    if (file.size > MAX_IMAGE_BYTES) {
      reject(new Error(`图片“${file.name || "粘贴的图片"}”超过 8 MB 限制`));
      return;
    }
    const reader = new FileReader();
    reader.onerror = () => reject(new Error("读取图片失败"));
    reader.onload = () => {
      const dataUrl = typeof reader.result === "string" ? reader.result : "";
      const comma = dataUrl.indexOf(",");
      if (comma < 0) {
        reject(new Error("图片编码失败"));
        return;
      }
      const ext = mime === "image/jpeg" ? "jpg" : mime.split("/")[1] || "png";
      resolve({
        id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
        name: file.name && file.name.trim() ? file.name : `pasted-image.${ext}`,
        mimeType: mime,
        dataBase64: dataUrl.slice(comma + 1),
        previewUrl: dataUrl,
        sizeBytes: file.size,
      });
    };
    reader.readAsDataURL(file);
  });
}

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
  const images = useApp((s) => s.draftImages[session.id] ?? EMPTY_LIST);
  const focusTick = useApp((s) => s.ui.focusComposer);
  const data = useApp((s) => s.data[session.id]);
  const models = useApp((s) => s.gemini?.models ?? EMPTY_LIST);
  const ready = useApp((s) => s.gemini?.phase === "ready" || s.gemini?.phase === "busy");
  const ta = useRef<HTMLTextAreaElement>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const composing = useRef(false);
  const [caret, setCaret] = useState(0);
  const [sugs, setSugs] = useState<Suggestion[]>([]);
  const [sel, setSel] = useState(0);
  const [dragging, setDragging] = useState(false);
  const histIdx = useRef<number>(-1);
  const savedBeforeHist = useRef<string>("");

  const history = useMemo(
    () => (data?.turns ?? []).map((t) => t.userText.trim()).filter(Boolean),
    [data?.turns],
  );
  const activeTurn = useMemo(() => [...(data?.turns ?? [])].reverse().find((t) => isActive(t.status) && t.status !== "queued"), [data?.turns]);
  const queuedTurns = useMemo(() => (data?.turns ?? []).filter((t) => t.status === "queued"), [data?.turns]);
  const queuedImageCounts = useMemo(() => {
    const m = new Map<number, number>();
    if (queuedTurns.length === 0) return m;
    const ids = new Set(queuedTurns.map((t) => t.id));
    for (const it of data?.items ?? []) {
      if (it.turnId !== null && ids.has(it.turnId) && it.data.type === "userMessage" && it.data.images?.length) {
        m.set(it.turnId, it.data.images.length);
      }
    }
    return m;
  }, [data?.items, queuedTurns]);
  const pending = (data?.items ?? []).filter((i) => i.data.type === "approval" && i.data.state === "pending");

  useEffect(() => {
    histIdx.current = -1;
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
        { key: "git", label: "/git", hint: "查看工作区 Git 改动", apply: () => runCommand(() => setUi({ right: true, rightTab: "git" })) },
        { key: "changes", label: "/changes", hint: "查看本会话改动", apply: () => runCommand(() => setUi({ right: true, rightTab: "changes" })) },
        { key: "plan", label: "/plan", hint: "查看任务计划", apply: () => runCommand(() => setUi({ right: true, rightTab: "plan" })) },
        { key: "terminal", label: "/terminal", hint: "查看后台终端", apply: () => runCommand(() => setUi({ right: true, rightTab: "terminal" })) },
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

  const appendImageFiles = async (files: File[]) => {
    if (files.length === 0) return;
    const room = MAX_IMAGES - images.length;
    if (room <= 0) {
      toast.error(`单条消息最多附带 ${MAX_IMAGES} 张图片`);
      return;
    }
    const picked = files.slice(0, room);
    if (files.length > room) {
      toast.warning(`已截断为最多 ${MAX_IMAGES} 张图片`);
    }
    const added: DraftImage[] = [];
    for (const f of picked) {
      try {
        added.push(await readImageFile(f));
      } catch (err) {
        toast.error(errorText(err));
      }
    }
    if (added.length > 0) {
      addDraftImages(session.id, added);
    }
  };

  const onPaste = (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const dt = e.clipboardData;
    if (!dt) return;
    const imgFiles: File[] = [];
    for (const item of Array.from(dt.items)) {
      if (item.kind === "file" && item.type.startsWith("image/")) {
        const f = item.getAsFile();
        if (f) imgFiles.push(f);
      }
    }
    if (imgFiles.length === 0 && dt.files.length > 0) {
      for (const f of Array.from(dt.files)) {
        if (inferMime(f)) imgFiles.push(f);
      }
    }
    if (imgFiles.length > 0) {
      e.preventDefault();
      void appendImageFiles(imgFiles);
    }
  };

  const onDragOver = (e: React.DragEvent<HTMLDivElement>) => {
    if (e.dataTransfer.types.includes("Files")) {
      e.preventDefault();
      if (!dragging) setDragging(true);
    }
  };

  const onDragLeave = (e: React.DragEvent<HTMLDivElement>) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
      setDragging(false);
    }
  };

  const onDrop = (e: React.DragEvent<HTMLDivElement>) => {
    setDragging(false);
    const files = Array.from(e.dataTransfer.files).filter((f) => inferMime(f) !== null);
    if (files.length > 0) {
      e.preventDefault();
      void appendImageFiles(files);
    }
  };

  const submit = () => {
    if (!draft.trim() && images.length === 0) return;
    histIdx.current = -1;
    void sendMessage(session.id, draft, images);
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
    // Prompt history navigation (Codex / OpenCode / shell-like ↑ / ↓ when on first/last line).
    if (e.key === "ArrowUp" && !e.shiftKey && !mod(e) && history.length > 0) {
      const el = e.currentTarget;
      const onFirstLine = !draft.slice(0, el.selectionStart).includes("\n");
      if (onFirstLine && (draft === "" || el.selectionStart === 0 || histIdx.current >= 0)) {
        e.preventDefault();
        if (histIdx.current < 0) {
          savedBeforeHist.current = draft;
          histIdx.current = history.length - 1;
        } else if (histIdx.current > 0) {
          histIdx.current -= 1;
        }
        const next = history[histIdx.current] ?? "";
        setDraft(session.id, next);
        requestAnimationFrame(() => el.setSelectionRange(next.length, next.length));
        return;
      }
    }
    if (e.key === "ArrowDown" && !e.shiftKey && !mod(e) && histIdx.current >= 0) {
      const el = e.currentTarget;
      const onLastLine = !draft.slice(el.selectionEnd).includes("\n");
      if (onLastLine) {
        e.preventDefault();
        if (histIdx.current < history.length - 1) {
          histIdx.current += 1;
          const next = history[histIdx.current] ?? "";
          setDraft(session.id, next);
          requestAnimationFrame(() => el.setSelectionRange(next.length, next.length));
        } else {
          histIdx.current = -1;
          const prev = savedBeforeHist.current;
          setDraft(session.id, prev);
          requestAnimationFrame(() => el.setSelectionRange(prev.length, prev.length));
        }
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
      {queuedTurns.length > 0 && (
        <div className="mb-2 overflow-hidden rounded-xl border border-line-strong bg-panel/90">
          <div className="flex items-center gap-1.5 border-b border-line px-3 py-1.5 text-[11.5px] text-subtle">
            <Clock className="size-3.5 text-accent" />
            <span className="font-medium text-muted">排队中（{queuedTurns.length}）</span>
            <span>· 上一轮结束后按顺序发送</span>
          </div>
          <div className="divide-y divide-line">
            {queuedTurns.map((t) => {
              const imgCount = queuedImageCounts.get(t.id) ?? 0;
              const preview = t.userText.trim() || (imgCount > 0 ? `[${imgCount} 张图片]` : "");
              return (
                <div key={t.id} className="group flex items-center gap-2 px-3 py-1.5 text-[12.5px]">
                  <CornerDownRight className="size-3.5 shrink-0 text-subtle" />
                  <span className="min-w-0 flex-1 truncate text-fg" title={t.userText}>
                    {preview}
                  </span>
                  {imgCount > 0 && t.userText.trim() && (
                    <span className="shrink-0 rounded bg-sunken px-1.5 py-0.5 text-[10.5px] text-subtle">图片 ×{imgCount}</span>
                  )}
                  <button
                    type="button"
                    title="撤回到输入框编辑"
                    onClick={async () => {
                      const ok = await cancelQueuedTurn(session.id, t.id);
                      if (ok && t.userText) {
                        const next = draft.trim() ? `${t.userText}\n${draft}` : t.userText;
                        setDraft(session.id, next);
                        requestAnimationFrame(() => ta.current?.focus());
                      }
                    }}
                    className="rounded p-1 text-subtle opacity-70 transition-opacity hover:bg-hover hover:text-fg group-hover:opacity-100"
                  >
                    <CornerUpLeft className="size-3.5" />
                  </button>
                  <button
                    type="button"
                    title="取消排队"
                    onClick={() => void cancelQueuedTurn(session.id, t.id)}
                    className="rounded p-1 text-subtle opacity-70 transition-opacity hover:bg-hover hover:text-danger group-hover:opacity-100"
                  >
                    <X className="size-3.5" />
                  </button>
                </div>
              );
            })}
          </div>
        </div>
      )}
      <div
        onDragOver={onDragOver}
        onDragLeave={onDragLeave}
        onDrop={onDrop}
        className={cn(
          "relative rounded-xl border border-line-strong bg-elev shadow-sm transition-colors focus-within:border-accent/60",
          dragging && "border-accent bg-accent-soft/20",
        )}
      >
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
        {images.length > 0 && (
          <div className="flex flex-wrap gap-2 px-3 pt-3">
            {images.map((img) => (
              <div key={img.id} className="group relative size-16 overflow-hidden rounded-lg border border-line-strong bg-sunken">
                <img src={img.previewUrl} alt={img.name} title={img.name} className="size-full object-cover" />
                <button
                  type="button"
                  title="移除图片"
                  onClick={() => removeDraftImage(session.id, img.id)}
                  className="absolute right-0.5 top-0.5 flex size-4.5 items-center justify-center rounded-full bg-black/65 text-white opacity-0 transition-opacity hover:bg-black/85 group-hover:opacity-100"
                >
                  <X className="size-3" />
                </button>
              </div>
            ))}
          </div>
        )}
        <textarea
          ref={ta}
          value={draft}
          rows={1}
          spellCheck={false}
          placeholder={ready ? "描述你要完成的编码任务…  （@ 引用文件，/ 命令，可直接粘贴图片，Shift+Enter 换行）" : "Gemini 尚未就绪，消息会在就绪后发送失败，请先查看底部状态栏"}
          onChange={(e) => {
            setDraft(session.id, e.target.value);
            setCaret(e.target.selectionStart);
          }}
          onSelect={(e) => setCaret((e.target as HTMLTextAreaElement).selectionStart)}
          onPaste={onPaste}
          onCompositionStart={() => (composing.current = true)}
          onCompositionEnd={() => (composing.current = false)}
          onKeyDown={onKeyDown}
          className="block w-full resize-none bg-transparent px-3.5 pt-3 pb-1 text-[13.5px] leading-relaxed outline-none placeholder:text-subtle"
        />
        <input
          ref={fileInput}
          type="file"
          accept="image/png,image/jpeg,image/gif,image/webp"
          multiple
          className="hidden"
          onChange={(e) => {
            const picked = Array.from(e.target.files ?? []);
            e.target.value = "";
            void appendImageFiles(picked);
          }}
        />
        <div className="flex items-center gap-1 px-2 pb-2">
          <ModeSelect session={session} />
          <ModelSelect session={session} />
          <button
            type="button"
            title="添加图片（也支持直接粘贴或拖拽）"
            onClick={() => fileInput.current?.click()}
            className="flex h-7 items-center gap-1 rounded-md px-2 text-[12px] text-muted transition-colors hover:bg-hover hover:text-fg"
          >
            <ImagePlus className="size-3.5" />
          </button>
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
            disabled={!draft.trim() && images.length === 0}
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

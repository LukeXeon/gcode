import { useMemo, useRef, useState } from "react";
import { Archive, ArchiveRestore, ChevronDown, ChevronRight, Download, FolderOpen, MoreHorizontal, Pencil, Plus, RefreshCw, Search, Settings2, Trash2 } from "lucide-react";
import { toast } from "sonner";

import type { GeminiChatEntry } from "../bindings/GeminiChatEntry";
import type { SessionInfo } from "../bindings/SessionInfo";
import { baseName, relTime, tildify } from "../lib/format";
import { api, errorText, pickDirectory } from "../lib/ipc";
import { cn } from "../lib/utils";
import { deleteSession, selectSession, setUi, sortedSessions, updateSession, useApp } from "../store/app";
import { Confirm, IconButton, MenuItem, MenuSep, Popover, Spinner } from "./ui";

function StatusDot({ s }: { s: SessionInfo }) {
  const c =
    s.status === "running"
      ? "bg-accent gc-pulse"
      : s.status === "awaitingApproval"
        ? "bg-warn"
        : s.status === "error"
          ? "bg-danger"
          : "bg-line-strong";
  const title = { running: "运行中", awaitingApproval: "等待批准", error: "出错", idle: "空闲" }[s.status];
  return <span title={title} className={cn("size-2 shrink-0 rounded-full", c)} />;
}

function SessionRow({ s, active, index }: { s: SessionInfo; active: boolean; index: number }) {
  const [menu, setMenu] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [title, setTitle] = useState(s.title);
  const [confirmDel, setConfirmDel] = useState(false);
  const [alsoGemini, setAlsoGemini] = useState(false);
  const more = useRef<HTMLButtonElement>(null);
  const commitRename = () => {
    setRenaming(false);
    if (title.trim() && title.trim() !== s.title) void updateSession({ id: s.id, title: title.trim() });
    else setTitle(s.title);
  };
  return (
    <>
      <div
        role="button"
        tabIndex={0}
        onClick={() => void selectSession(s.id)}
        onDoubleClick={() => {
          setTitle(s.title);
          setRenaming(true);
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          setMenu(true);
        }}
        className={cn(
          "group flex cursor-default items-center gap-2 rounded-md px-2 py-1.5 hover:bg-hover",
          active && "bg-active hover:bg-active",
        )}
      >
        <StatusDot s={s} />
        <div className="min-w-0 flex-1">
          {renaming ? (
            <input
              autoFocus
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              onBlur={commitRename}
              onKeyDown={(e) => {
                if (e.key === "Enter") commitRename();
                if (e.key === "Escape") {
                  setTitle(s.title);
                  setRenaming(false);
                }
              }}
              onClick={(e) => e.stopPropagation()}
              className="w-full rounded border border-accent bg-bg px-1 text-[13px] outline-none"
            />
          ) : (
            <div className={cn("truncate text-[13px]", s.archived && "text-subtle line-through")}>{s.title}</div>
          )}
          <div className="flex items-center gap-1 truncate text-[11px] text-subtle">
            <span>{relTime(s.updatedAt)}</span>
            {s.pendingApprovals > 0 && <span className="text-warn">· {s.pendingApprovals} 待批准</span>}
            {s.model && <span>· {s.model}</span>}
            {index < 9 && <span className="ml-auto opacity-0 group-hover:opacity-100">⌘{index + 1}</span>}
          </div>
        </div>
        <button
          ref={more}
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            setMenu(true);
          }}
          className="rounded p-0.5 text-subtle opacity-0 hover:bg-hover hover:text-fg group-hover:opacity-100"
        >
          <MoreHorizontal className="size-3.5" />
        </button>
      </div>
      <Popover anchor={more.current} open={menu} onClose={() => setMenu(false)} align="end">
        <MenuItem
          icon={<Pencil className="size-3.5" />}
          onClick={() => {
            setMenu(false);
            setTitle(s.title);
            setRenaming(true);
          }}
        >
          重命名
        </MenuItem>
        <MenuItem
          icon={s.archived ? <ArchiveRestore className="size-3.5" /> : <Archive className="size-3.5" />}
          onClick={() => {
            setMenu(false);
            void updateSession({ id: s.id, archived: !s.archived });
          }}
        >
          {s.archived ? "取消归档" : "归档"}
        </MenuItem>
        <MenuSep />
        <MenuItem
          danger
          icon={<Trash2 className="size-3.5" />}
          onClick={() => {
            setMenu(false);
            setConfirmDel(true);
          }}
        >
          删除…
        </MenuItem>
      </Popover>
      <Confirm
        open={confirmDel}
        onClose={() => setConfirmDel(false)}
        title="删除会话"
        danger
        confirmText="删除"
        body={`删除「${s.title}」的 GCode 记录（时间线、检查点）。工作区里的文件不会被删除。`}
        onConfirm={() => deleteSession(s.id, alsoGemini && Boolean(s.geminiChatId))}
      >
        {s.geminiChatId && (
          <label className="flex items-center gap-2 text-[12.5px] text-fg">
            <input type="checkbox" checked={alsoGemini} onChange={(e) => setAlsoGemini(e.target.checked)} />
            同时删除 Gemini 里的这段对话
          </label>
        )}
      </Confirm>
    </>
  );
}

function GeminiHistory() {
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [chats, setChats] = useState<GeminiChatEntry[] | null>(null);
  const [importing, setImporting] = useState<string | null>(null);
  const load = async () => {
    setLoading(true);
    try {
      setChats(await api.listGeminiChats());
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setLoading(false);
    }
  };
  const doImport = async (c: GeminiChatEntry) => {
    const ws = await pickDirectory();
    if (!ws) return;
    setImporting(c.chatId);
    try {
      const s = await api.importGeminiChat(c.chatId, ws);
      await selectSession(s.id);
      await load();
      toast.success("已导入");
    } catch (e) {
      toast.error(`导入失败：${errorText(e)}`);
    } finally {
      setImporting(null);
    }
  };
  return (
    <div className="border-t border-line pt-1">
      <div className="flex items-center px-2">
        <button
          type="button"
          onClick={() => {
            setOpen((o) => !o);
            if (!open && !chats) void load();
          }}
          className="flex flex-1 items-center gap-1 py-1 text-[11.5px] font-medium text-subtle hover:text-fg"
        >
          {open ? <ChevronDown className="size-3" /> : <ChevronRight className="size-3" />}
          Gemini 历史
        </button>
        {open && (
          <IconButton label="刷新" onClick={() => void load()} className="size-5">
            {loading ? <Spinner className="size-3" /> : <RefreshCw className="size-3" />}
          </IconButton>
        )}
      </div>
      {open && (
        <div className="max-h-56 overflow-y-auto px-1 pb-1">
          {chats === null && loading && <div className="px-2 py-1 text-[12px] text-subtle">加载中…</div>}
          {chats?.length === 0 && <div className="px-2 py-1 text-[12px] text-subtle">没有对话</div>}
          {chats?.map((c) => (
            <div key={c.chatId} className="group flex items-center gap-1.5 rounded-md px-2 py-1 hover:bg-hover">
              <span className="min-w-0 flex-1 truncate text-[12px] text-muted" title={c.title}>
                {c.title}
              </span>
              {c.badge && <span className="shrink-0 text-[10.5px] text-subtle">{c.badge}</span>}
              {c.boundSessionId ? (
                <button type="button" className="shrink-0 text-[11px] text-accent" onClick={() => void selectSession(c.boundSessionId!)}>
                  打开
                </button>
              ) : (
                <button
                  type="button"
                  title="导入为 GCode 会话"
                  disabled={importing !== null}
                  onClick={() => void doImport(c)}
                  className="shrink-0 text-subtle opacity-0 hover:text-fg group-hover:opacity-100"
                >
                  {importing === c.chatId ? <Spinner className="size-3" /> : <Download className="size-3.5" />}
                </button>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

export function Sidebar() {
  const sessions = useApp((s) => s.sessions);
  const currentId = useApp((s) => s.currentId);
  const home = useApp((s) => s.homeDir);
  const [q, setQ] = useState("");
  const [showArchived, setShowArchived] = useState(false);

  const list = useMemo(() => sortedSessions(sessions, showArchived), [sessions, showArchived]);
  const filtered = q.trim() ? list.filter((s) => (s.title + " " + s.workspace).toLowerCase().includes(q.trim().toLowerCase())) : list;
  const groups = useMemo(() => {
    const m = new Map<string, SessionInfo[]>();
    for (const s of filtered) {
      const arr = m.get(s.workspace) ?? [];
      arr.push(s);
      m.set(s.workspace, arr);
    }
    return [...m.entries()];
  }, [filtered]);
  const hasArchived = Object.values(sessions).some((s) => s.archived);

  return (
    <div className="flex h-full flex-col bg-panel">
      <div data-tauri-drag-region className="h-[38px] shrink-0" />
      <div className="flex items-center gap-1 px-2 pb-2">
        <button
          type="button"
          onClick={() => setUi({ dialog: "newSession" })}
          className="flex h-7.5 flex-1 items-center gap-1.5 rounded-md border border-line-strong bg-elev px-2.5 text-[13px] font-medium hover:bg-hover"
        >
          <Plus className="size-4" /> 新建会话
          <span className="ml-auto text-[11px] text-subtle">⌘N</span>
        </button>
      </div>
      <div className="px-2 pb-1.5">
        <div className="flex h-7 items-center gap-1.5 rounded-md bg-sunken px-2">
          <Search className="size-3.5 text-subtle" />
          <input
            value={q}
            onChange={(e) => setQ(e.target.value)}
            placeholder="搜索会话"
            className="min-w-0 flex-1 bg-transparent text-[12.5px] outline-none placeholder:text-subtle"
          />
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-1.5">
        {groups.length === 0 && (
          <div className="px-3 py-6 text-center text-[12px] text-subtle">{q ? "没有匹配的会话" : "还没有会话"}</div>
        )}
        {groups.map(([ws, items]) => (
          <div key={ws} className="mb-2">
            <div className="flex items-center gap-1 px-2 pb-0.5 pt-1.5 text-[11.5px] font-medium text-subtle" title={tildify(ws, home)}>
              <FolderOpen className="size-3" />
              <span className="truncate">{baseName(ws)}</span>
            </div>
            {items.map((s) => (
              <SessionRow key={s.id} s={s} active={s.id === currentId} index={list.findIndex((x) => x.id === s.id)} />
            ))}
          </div>
        ))}
        {hasArchived && (
          <button type="button" onClick={() => setShowArchived((v) => !v)} className="mb-2 px-2 text-[11.5px] text-subtle hover:text-fg">
            {showArchived ? "隐藏已归档" : "显示已归档"}
          </button>
        )}
      </div>
      <GeminiHistory />
      <div className="flex items-center gap-1 border-t border-line px-2 py-1.5">
        <IconButton label="设置（⌘,）" onClick={() => setUi({ dialog: "settings", settingsTab: "general" })}>
          <Settings2 className="size-4" />
        </IconButton>
        <div className="flex-1" />
        <span className="text-[11px] text-subtle">GCode</span>
      </div>
    </div>
  );
}

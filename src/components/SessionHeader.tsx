import { useEffect, useState } from "react";
import { AlertTriangle, FolderOpen, GitBranch, PanelLeft, PanelRight } from "lucide-react";

import type { SessionInfo } from "../bindings/SessionInfo";
import { tildify } from "../lib/format";
import { revealInFinder } from "../lib/ipc";
import { refreshGitStatus, setUi, updateSession, useApp } from "../store/app";
import { IconButton } from "./ui";

export function SessionHeader({ session }: { session: SessionInfo }) {
  const home = useApp((s) => s.homeDir);
  const ui = useApp((s) => s.ui);
  const git = useApp((s) => s.gitStatus[session.workspace]);
  const [editing, setEditing] = useState(false);
  const [title, setTitle] = useState(session.title);
  useEffect(() => {
    setEditing(false);
    setTitle(session.title);
  }, [session.id, session.title]);
  const commit = () => {
    setEditing(false);
    if (title.trim() && title.trim() !== session.title) void updateSession({ id: session.id, title: title.trim() });
  };
  return (
    <div className="shrink-0">
      <div data-tauri-drag-region className="flex h-[38px] items-center gap-2 pr-2" style={{ paddingLeft: ui.sidebar ? 12 : 84 }}>
        {!ui.sidebar && (
          <IconButton label="显示侧栏（⌘B）" onClick={() => setUi({ sidebar: true })}>
            <PanelLeft className="size-4" />
          </IconButton>
        )}
        {editing ? (
          <input
            autoFocus
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            onBlur={commit}
            onKeyDown={(e) => {
              if (e.key === "Enter") commit();
              if (e.key === "Escape") setEditing(false);
            }}
            className="h-6 min-w-0 max-w-[360px] flex-1 rounded border border-accent bg-bg px-1.5 text-[13px] font-semibold outline-none"
          />
        ) : (
          <div
            className="min-w-0 truncate text-[13px] font-semibold"
            title="双击重命名"
            onDoubleClick={() => {
              setTitle(session.title);
              setEditing(true);
            }}
          >
            {session.title}
          </div>
        )}
        <button
          type="button"
          onClick={() => void revealInFinder(session.workspace)}
          title={`在 Finder 中显示：${session.workspace}`}
          className="flex min-w-0 items-center gap-1 rounded px-1 font-mono text-[11.5px] text-subtle hover:bg-hover hover:text-fg"
        >
          <FolderOpen className="size-3 shrink-0" />
          <span className="truncate">{tildify(session.workspace, home)}</span>
        </button>
        {git?.isRepo && git.branch && (
          <button
            type="button"
            onClick={() => {
              setUi({ right: true, rightTab: "git" });
              void refreshGitStatus(session.workspace);
            }}
            title={`Git 分支：${git.branch}${git.files.length > 0 ? `（${git.files.length} 项未提交改动）` : "（工作区干净）"}`}
            className="flex shrink-0 items-center gap-1 rounded bg-sunken px-1.5 py-0.5 font-mono text-[11px] text-muted hover:bg-hover hover:text-fg"
          >
            <GitBranch className="size-3 text-subtle" />
            <span className="max-w-[140px] truncate">{git.branch}</span>
            {git.files.length > 0 && <span className="text-accent">· {git.files.length}</span>}
            {git.ahead > 0 && <span className="text-ok">↑{git.ahead}</span>}
            {git.behind > 0 && <span className="text-warn">↓{git.behind}</span>}
          </button>
        )}
        <div data-tauri-drag-region className="h-full flex-1" />
        <IconButton label="右栏（⌘J）" active={ui.right} onClick={() => setUi({ right: !ui.right })}>
          <PanelRight className="size-4" />
        </IconButton>
      </div>
      {session.mode === "bypass" && (
        <div className="flex items-center gap-2 bg-danger-soft px-4 py-1 text-[12px] text-danger">
          <AlertTriangle className="size-3.5" />
          Bypass 模式：所有文件修改和命令都会自动允许，GCode 会替你点确认。请只在可信的工作区里使用。
        </div>
      )}
    </div>
  );
}

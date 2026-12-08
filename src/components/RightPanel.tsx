import { useEffect, useState } from "react";
import { ArrowLeft, Circle, CircleCheck, CircleDot, FileMinus, FilePen, FilePlus, Square, Undo2 } from "lucide-react";
import { toast } from "sonner";
import { useShallow } from "zustand/react/shallow";

import type { ChangedFile } from "../bindings/ChangedFile";
import type { SessionInfo } from "../bindings/SessionInfo";
import { clock, relPath } from "../lib/format";
import { api, errorText, openPath } from "../lib/ipc";
import { cn } from "../lib/utils";
import { EMPTY_LIST, EMPTY_MAP, setUi, useApp, type RightTab } from "../store/app";
import { AnsiOutput, DiffView } from "./DiffView";
import { Button, Confirm, IconButton, Pill, Spinner, Tabs } from "./ui";

function ChangeIcon({ kind }: { kind: ChangedFile["kind"] }) {
  if (kind === "added") return <FilePlus className="size-3.5 text-ok" />;
  if (kind === "deleted") return <FileMinus className="size-3.5 text-danger" />;
  return <FilePen className="size-3.5 text-accent" />;
}

function Changes({ session }: { session: SessionInfo }) {
  const files = useApp((s) => s.data[session.id]?.changedFiles ?? EMPTY_LIST);
  const selected = useApp((s) => s.ui.selectedFile);
  const home = useApp((s) => s.homeDir);
  const [diff, setDiff] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [revert, setRevert] = useState<string | null>(null);

  useEffect(() => {
    if (!selected) return;
    let alive = true;
    setLoading(true);
    api
      .fileDiff(session.id, selected)
      .then((d) => alive && setDiff(d))
      .catch((e) => toast.error(errorText(e)))
      .finally(() => alive && setLoading(false));
    return () => {
      alive = false;
    };
  }, [selected, session.id, files]);

  if (selected) {
    const f = files.find((x) => x.path === selected);
    return (
      <div className="flex h-full flex-col">
        <div className="flex items-center gap-1 border-b border-line px-2 py-1">
          <IconButton label="返回" onClick={() => setUi({ selectedFile: null })}>
            <ArrowLeft className="size-4" />
          </IconButton>
          <button type="button" onClick={() => void openPath(selected)} className="min-w-0 flex-1 truncate text-left font-mono text-[12px] hover:underline" title="用默认程序打开">
            {relPath(selected, session.workspace, home)}
          </button>
          {f && (
            <Button size="sm" variant="ghost" onClick={() => setRevert(selected)}>
              <Undo2 className="size-3.5" /> 撤销
            </Button>
          )}
        </div>
        <div className="min-h-0 flex-1 overflow-auto">{loading ? <div className="p-4"><Spinner /></div> : <DiffView diff={diff ?? ""} maxLines={4000} className="py-1" />}</div>
        <RevertConfirm session={session} path={revert} onClose={() => setRevert(null)} />
      </div>
    );
  }

  return (
    <div className="h-full overflow-y-auto p-1.5">
      {files.length === 0 ? (
        <div className="px-3 py-8 text-center text-[12px] text-subtle">本会话还没有修改文件</div>
      ) : (
        <>
          <div className="px-2 pb-1 text-[11.5px] text-subtle">
            {files.length} 个文件 · <span className="text-add">+{files.reduce((a, f) => a + f.additions, 0)}</span>{" "}
            <span className="text-del">-{files.reduce((a, f) => a + f.deletions, 0)}</span>
          </div>
          {files.map((f) => (
            <div key={f.path} className="group flex items-center gap-2 rounded-md px-2 py-1 hover:bg-hover">
              <ChangeIcon kind={f.kind} />
              <button type="button" onClick={() => setUi({ selectedFile: f.path })} className="min-w-0 flex-1 truncate text-left font-mono text-[12px]" title={f.path}>
                {relPath(f.path, session.workspace, home)}
              </button>
              <span className="font-mono text-[11px]">
                <span className="text-add">+{f.additions}</span> <span className="text-del">-{f.deletions}</span>
              </span>
              <IconButton label="撤销此文件的改动" className="size-5 opacity-0 group-hover:opacity-100" onClick={() => setRevert(f.path)}>
                <Undo2 className="size-3.5" />
              </IconButton>
            </div>
          ))}
        </>
      )}
      <RevertConfirm session={session} path={revert} onClose={() => setRevert(null)} />
    </div>
  );
}

function RevertConfirm({ session, path, onClose }: { session: SessionInfo; path: string | null; onClose: () => void }) {
  const home = useApp((s) => s.homeDir);
  return (
    <Confirm
      open={path !== null}
      onClose={onClose}
      title="撤销这个文件的改动"
      danger
      confirmText="撤销"
      body={path ? `把 ${relPath(path, session.workspace, home)} 恢复到本会话第一次修改它之前的内容。` : ""}
      onConfirm={async () => {
        if (!path) return;
        try {
          await api.revertFile(session.id, path);
          setUi({ selectedFile: null });
          toast.success("已撤销");
        } catch (e) {
          toast.error(errorText(e));
          throw e;
        }
      }}
    />
  );
}

function Plan({ session }: { session: SessionInfo }) {
  const todos = useApp((s) => s.data[session.id]?.todos ?? EMPTY_LIST);
  if (todos.length === 0) return <div className="px-3 py-8 text-center text-[12px] text-subtle">模型还没有制定计划（多步骤任务时会用 todo_write 更新这里）</div>;
  const done = todos.filter((t) => t.status === "completed").length;
  return (
    <div className="h-full overflow-y-auto p-3">
      <div className="mb-2 flex items-center gap-2 text-[11.5px] text-subtle">
        <div className="h-1 flex-1 overflow-hidden rounded bg-sunken">
          <div className="h-full bg-ok transition-[width]" style={{ width: `${(done / todos.length) * 100}%` }} />
        </div>
        {done}/{todos.length}
      </div>
      <ul className="space-y-1.5">
        {todos.map((t, i) => (
          <li key={i} className="flex items-start gap-2 text-[12.5px]">
            {t.status === "completed" ? (
              <CircleCheck className="mt-0.5 size-3.5 shrink-0 text-ok" />
            ) : t.status === "inProgress" ? (
              <CircleDot className="mt-0.5 size-3.5 shrink-0 text-accent gc-pulse" />
            ) : (
              <Circle className="mt-0.5 size-3.5 shrink-0 text-subtle" />
            )}
            <span className={cn("selectable", t.status === "completed" && "text-subtle line-through", t.status === "inProgress" && "font-medium")}>{t.content}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

function TerminalTab({ session }: { session: SessionInfo }) {
  const jobs = useApp((s) => s.data[session.id]?.jobs ?? EMPTY_LIST);
  const outputs = useApp((s) => s.data[session.id]?.jobOutput ?? EMPTY_MAP);
  const selected = useApp((s) => s.ui.selectedJob);
  const [base, setBase] = useState<Record<string, string>>({});
  const job = jobs.find((j) => j.jobId === selected) ?? jobs[jobs.length - 1];

  useEffect(() => {
    if (!job) return;
    let alive = true;
    void api.jobOutput(session.id, job.jobId).then((o) => {
      if (alive) {
        setBase((b) => ({ ...b, [job.jobId]: o }));
        useApp.setState((s) => {
          const d = s.data[session.id];
          if (!d) return {};
          return { data: { ...s.data, [session.id]: { ...d, jobOutput: { ...d.jobOutput, [job.jobId]: "" } } } };
        });
      }
    });
    return () => {
      alive = false;
    };
  }, [job?.jobId, session.id]);

  if (jobs.length === 0) return <div className="px-3 py-8 text-center text-[12px] text-subtle">还没有运行过命令</div>;
  const text = job ? (base[job.jobId] ?? "") + (outputs[job.jobId] ?? "") : "";
  return (
    <div className="flex h-full flex-col">
      <div className="flex max-h-36 shrink-0 flex-col overflow-y-auto border-b border-line p-1">
        {[...jobs].reverse().map((j) => (
          <button
            key={j.jobId}
            type="button"
            onClick={() => setUi({ selectedJob: j.jobId })}
            className={cn("flex items-center gap-2 rounded px-2 py-1 text-left hover:bg-hover", job?.jobId === j.jobId && "bg-active")}
          >
            <span className={cn("size-1.5 shrink-0 rounded-full", j.status === "running" ? "bg-accent gc-pulse" : j.exitCode === 0 ? "bg-ok" : "bg-danger")} />
            <span className="min-w-0 flex-1 truncate font-mono text-[11.5px]">{j.command.split("\n")[0]}</span>
            <span className="text-[10.5px] text-subtle">{clock(j.startedAt)}</span>
          </button>
        ))}
      </div>
      {job && (
        <>
          <div className="flex items-center gap-2 px-2 py-1 text-[11px] text-subtle">
            <span className="font-mono">{job.jobId}</span>
            {job.status === "running" ? <Pill tone="accent">运行中</Pill> : <Pill tone={job.exitCode === 0 ? "ok" : "danger"}>{job.status === "timedOut" ? "超时" : job.status === "killed" ? "已结束" : `退出码 ${job.exitCode}`}</Pill>}
            <span className="truncate font-mono">{job.cwd}</span>
            <div className="flex-1" />
            {job.status === "running" && (
              <Button size="sm" variant="ghost" onClick={() => void api.killJob(session.id, job.jobId).catch((e) => toast.error(errorText(e)))}>
                <Square className="size-3" /> 结束
              </Button>
            )}
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto bg-sunken px-2.5 py-1.5">
            <AnsiOutput text={text || "（暂无输出）"} />
          </div>
        </>
      )}
    </div>
  );
}

export function RightPanel({ session }: { session: SessionInfo }) {
  const tab = useApp((s) => s.ui.rightTab);
  const counts = useApp(
    useShallow((s) => {
      const d = s.data[session.id];
      return { files: d?.changedFiles.length ?? 0, todos: d?.todos.filter((t) => t.status !== "completed").length ?? 0, jobs: d?.jobs.filter((j) => j.status === "running").length ?? 0 };
    }),
  );
  const label = (t: string, n: number) => (
    <span className="flex items-center gap-1">
      {t}
      {n > 0 && <span className="rounded bg-sunken px-1 text-[10.5px] text-subtle">{n}</span>}
    </span>
  );
  return (
    <div className="flex h-full flex-col border-l border-line bg-bg">
      <div data-tauri-drag-region className="flex h-[38px] shrink-0 items-center px-2">
        <Tabs<RightTab>
          value={tab}
          onChange={(v) => setUi({ rightTab: v })}
          tabs={[
            { value: "changes", label: label("改动", counts.files) },
            { value: "plan", label: label("计划", counts.todos) },
            { value: "terminal", label: label("终端", counts.jobs) },
          ]}
        />
      </div>
      <div className="min-h-0 flex-1 border-t border-line">
        {tab === "changes" && <Changes session={session} />}
        {tab === "plan" && <Plan session={session} />}
        {tab === "terminal" && <TerminalTab session={session} />}
      </div>
    </div>
  );
}

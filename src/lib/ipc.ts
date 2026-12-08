// Typed wrappers around Tauri commands and events (see docs/IPC.md).
// Outside Tauri (browser preview, vitest) everything falls back to an in-memory mock.

import type { ApprovalDecision } from "../bindings/ApprovalDecision";
import type { Bootstrap } from "../bindings/Bootstrap";
import type { ChangedFilesEvent } from "../bindings/ChangedFilesEvent";
import type { GeminiChatEntry } from "../bindings/GeminiChatEntry";
import type { GeminiStatus } from "../bindings/GeminiStatus";
import type { GitStatusInfo } from "../bindings/GitStatusInfo";
import type { ImageInput } from "../bindings/ImageInput";
import type { JobInfo } from "../bindings/JobInfo";
import type { JobOutputEvent } from "../bindings/JobOutputEvent";
import type { JobsEvent } from "../bindings/JobsEvent";
import type { PermissionMode } from "../bindings/PermissionMode";
import type { SelfTestItem } from "../bindings/SelfTestItem";
import type { SessionInfo } from "../bindings/SessionInfo";
import type { SessionTimeline } from "../bindings/SessionTimeline";
import type { Settings } from "../bindings/Settings";
import type { TimelineItem } from "../bindings/TimelineItem";
import type { TodosEvent } from "../bindings/TodosEvent";
import type { TurnInfo } from "../bindings/TurnInfo";
import { mockInvoke, mockListen } from "./mock";

type Unlisten = () => void;

export const inTauri = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!inTauri()) return mockInvoke<T>(cmd, args);
  const core = await import("@tauri-apps/api/core");
  return core.invoke<T>(cmd, args);
}

async function listen<T>(event: string, cb: (payload: T) => void): Promise<Unlisten> {
  if (!inTauri()) return mockListen<T>(event, cb);
  const ev = await import("@tauri-apps/api/event");
  return ev.listen<T>(event, (e) => cb(e.payload));
}

export const api = {
  bootstrap: () => invoke<Bootstrap>("get_bootstrap"),
  listSessions: () => invoke<SessionInfo[]>("list_sessions"),
  createSession: (a: { workspace: string; title?: string; mode?: PermissionMode; model?: string }) =>
    invoke<SessionInfo>("create_session", a),
  updateSession: (a: {
    id: string;
    title?: string;
    mode?: PermissionMode;
    model?: string;
    clearModel?: boolean;
    archived?: boolean;
  }) => invoke<SessionInfo>("update_session", a),
  deleteSession: (id: string, deleteGeminiChat: boolean) =>
    invoke<null>("delete_session", { id, deleteGeminiChat }),
  timeline: (sessionId: string) => invoke<SessionTimeline>("get_timeline", { sessionId }),
  send: (sessionId: string, text: string, images?: ImageInput[]) =>
    invoke<TurnInfo>("send_message", { sessionId, text, images: images && images.length > 0 ? images : undefined }),
  cancelQueuedTurn: (sessionId: string, turnId: number) =>
    invoke<null>("cancel_queued_turn", { sessionId, turnId }),
  readAttachmentDataUrl: (path: string) => invoke<string>("read_attachment_data_url", { path }),
  stop: (sessionId: string) => invoke<null>("stop_turn", { sessionId }),
  respondApproval: (a: {
    approvalId: string;
    decision: ApprovalDecision;
    feedback?: string;
    buttonIndex?: number;
  }) => invoke<null>("respond_approval", a),
  rewind: (sessionId: string, turnId: number) => invoke<string[]>("rewind", { sessionId, turnId }),
  revertFile: (sessionId: string, path: string) => invoke<null>("revert_file", { sessionId, path }),
  fileDiff: (sessionId: string, path: string) => invoke<string>("get_file_diff", { sessionId, path }),
  searchFiles: (workspace: string, query: string, limit = 30) =>
    invoke<string[]>("search_files", { workspace, query, limit }),
  gitStatus: (workspace: string) => invoke<GitStatusInfo>("get_git_status", { workspace }),
  gitDiff: (workspace: string, path: string, untracked = false) =>
    invoke<string>("get_git_diff", { workspace, path, untracked }),
  gitStage: (workspace: string, path: string) => invoke<null>("git_stage_file", { workspace, path }),
  gitUnstage: (workspace: string, path: string) => invoke<null>("git_unstage_file", { workspace, path }),
  gitDiscard: (workspace: string, path: string, untracked: boolean) =>
    invoke<null>("git_discard_file", { workspace, path, untracked }),
  gitCommit: (workspace: string, message: string) => invoke<string>("git_commit_staged", { workspace, message }),
  runCommand: (sessionId: string, command: string) => invoke<JobInfo>("run_shell_command", { sessionId, command }),
  getSettings: () => invoke<Settings>("get_settings"),
  updateSettings: (settings: Settings) => invoke<Settings>("update_settings", { settings }),
  showGemini: (show: boolean) => invoke<null>("gemini_show_window", { show }),
  restartGemini: () => invoke<null>("gemini_restart"),
  refreshModels: () => invoke<string[]>("gemini_refresh_models"),
  listGeminiChats: () => invoke<GeminiChatEntry[]>("list_gemini_chats"),
  importGeminiChat: (chatId: string, workspace: string) =>
    invoke<SessionInfo>("import_gemini_chat", { chatId, workspace }),
  selftest: () => invoke<SelfTestItem[]>("run_selftest"),
  openAccessibility: () => invoke<null>("open_accessibility_settings"),
  killJob: (sessionId: string, jobId: string) => invoke<null>("kill_job", { sessionId, jobId }),
  jobOutput: (sessionId: string, jobId: string) => invoke<string>("get_job_output", { sessionId, jobId }),
};

export const events = {
  sessionUpdated: (cb: (s: SessionInfo) => void) => listen("gcode://session-updated", cb),
  sessionRemoved: (cb: (p: { id: string }) => void) => listen("gcode://session-removed", cb),
  turnUpdated: (cb: (t: TurnInfo) => void) => listen("gcode://turn-updated", cb),
  turnRemoved: (cb: (p: { sessionId: string; turnId: number }) => void) => listen("gcode://turn-removed", cb),
  itemUpserted: (cb: (i: TimelineItem) => void) => listen("gcode://item-upserted", cb),
  todos: (cb: (e: TodosEvent) => void) => listen("gcode://todos", cb),
  jobs: (cb: (e: JobsEvent) => void) => listen("gcode://jobs", cb),
  jobOutput: (cb: (e: JobOutputEvent) => void) => listen("gcode://job-output", cb),
  changedFiles: (cb: (e: ChangedFilesEvent) => void) => listen("gcode://changed-files", cb),
  geminiStatus: (cb: (s: GeminiStatus) => void) => listen("gcode://gemini-status", cb),
};

export async function pickDirectory(defaultPath?: string): Promise<string | null> {
  if (!inTauri()) return "/tmp/demo-workspace";
  const { open } = await import("@tauri-apps/plugin-dialog");
  const r = await open({ directory: true, multiple: false, defaultPath, title: "选择工作区目录" });
  return typeof r === "string" ? r : null;
}

export async function revealInFinder(path: string): Promise<void> {
  if (!inTauri()) return;
  const { revealItemInDir } = await import("@tauri-apps/plugin-opener");
  await revealItemInDir(path);
}

export async function openPath(path: string): Promise<void> {
  if (!inTauri()) return;
  const { openPath } = await import("@tauri-apps/plugin-opener");
  await openPath(path);
}

export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  try {
    return JSON.stringify(e);
  } catch {
    return String(e);
  }
}

import { create } from "zustand";
import { toast } from "sonner";

import type { ChangedFile } from "../bindings/ChangedFile";
import type { GeminiStatus } from "../bindings/GeminiStatus";
import type { GitStatusInfo } from "../bindings/GitStatusInfo";
import type { ImageInput } from "../bindings/ImageInput";
import type { JobInfo } from "../bindings/JobInfo";
import type { PermissionMode } from "../bindings/PermissionMode";
import type { SessionInfo } from "../bindings/SessionInfo";
import type { SessionTimeline } from "../bindings/SessionTimeline";
import type { Settings } from "../bindings/Settings";
import type { TimelineItem } from "../bindings/TimelineItem";
import type { TodoItem } from "../bindings/TodoItem";
import type { TurnInfo } from "../bindings/TurnInfo";
import { api, errorText, events } from "../lib/ipc";

export interface SessionData {
  loaded: boolean;
  turns: TurnInfo[];
  items: TimelineItem[];
  todos: TodoItem[];
  jobs: JobInfo[];
  changedFiles: ChangedFile[];
  jobOutput: Record<string, string>;
}

export type RightTab = "changes" | "git" | "plan" | "terminal";
export type Dialog = null | "newSession" | "settings" | "palette";

export interface UiState {
  sidebar: boolean;
  right: boolean;
  rightTab: RightTab;
  dialog: Dialog;
  settingsTab: "general" | "permissions" | "gemini" | "about";
  selectedJob: string | null;
  selectedFile: string | null;
  focusComposer: number;
}

export interface DraftImage {
  id: string;
  name: string;
  mimeType: string;
  dataBase64: string;
  previewUrl: string;
  sizeBytes: number;
}

export interface AppState {
  ready: boolean;
  bootError: string | null;
  version: string;
  homeDir: string;
  settings: Settings | null;
  gemini: GeminiStatus | null;
  sessions: Record<string, SessionInfo>;
  currentId: string | null;
  data: Record<string, SessionData>;
  drafts: Record<string, string>;
  draftImages: Record<string, DraftImage[]>;
  gitStatus: Record<string, GitStatusInfo>;
  ui: UiState;
}

// Stable fallbacks for selectors: a fresh [] or {} per call would re-render forever.
export const EMPTY_LIST: never[] = [];
export const EMPTY_MAP: Record<string, never> = {};

export const emptyData = (): SessionData => ({
  loaded: false,
  turns: [],
  items: [],
  todos: [],
  jobs: [],
  changedFiles: [],
  jobOutput: {},
});

// ---------------------------------------------------------------------------
// Pure reducers (unit-tested)

export function upsertItem(items: TimelineItem[], item: TimelineItem): TimelineItem[] {
  const idx = items.findIndex((i) => i.id === item.id);
  if (idx >= 0) {
    const next = items.slice();
    next[idx] = item;
    return next;
  }
  if (items.length === 0 || items[items.length - 1].id < item.id) return [...items, item];
  return [...items, item].sort((a, b) => a.id - b.id);
}

export function upsertTurn(turns: TurnInfo[], turn: TurnInfo): TurnInfo[] {
  const idx = turns.findIndex((t) => t.id === turn.id);
  if (idx >= 0) {
    const next = turns.slice();
    next[idx] = turn;
    return next;
  }
  return [...turns, turn].sort((a, b) => a.index - b.index);
}

export function appendOutput(prev: string | undefined, chunk: string, cap = 400_000): string {
  const s = (prev ?? "") + chunk;
  return s.length > cap ? s.slice(s.length - cap) : s;
}

export function fromTimeline(t: SessionTimeline): SessionData {
  return {
    loaded: true,
    turns: [...t.turns].sort((a, b) => a.index - b.index),
    items: [...t.items].sort((a, b) => a.id - b.id),
    todos: t.todos,
    jobs: t.jobs,
    changedFiles: t.changedFiles,
    jobOutput: {},
  };
}

export function sortedSessions(sessions: Record<string, SessionInfo>, includeArchived = false): SessionInfo[] {
  return Object.values(sessions)
    .filter((s) => includeArchived || !s.archived)
    .sort((a, b) => b.updatedAt - a.updatedAt);
}

// ---------------------------------------------------------------------------

export const useApp = create<AppState>(() => ({
  ready: false,
  bootError: null,
  version: "",
  homeDir: "",
  settings: null,
  gemini: null,
  sessions: {},
  currentId: null,
  data: {},
  drafts: {},
  draftImages: {},
  gitStatus: {},
  ui: {
    sidebar: true,
    right: true,
    rightTab: "changes",
    dialog: null,
    settingsTab: "general",
    selectedJob: null,
    selectedFile: null,
    focusComposer: 0,
  },
}));

const set = useApp.setState;
const get = useApp.getState;

function patchData(sid: string, f: (d: SessionData) => Partial<SessionData>) {
  set((s) => {
    const cur = s.data[sid] ?? emptyData();
    return { data: { ...s.data, [sid]: { ...cur, ...f(cur) } } };
  });
}

export function setUi(p: Partial<UiState>) {
  set((s) => ({ ui: { ...s.ui, ...p } }));
}

export function setDraft(sid: string, text: string) {
  set((s) => ({ drafts: { ...s.drafts, [sid]: text } }));
}

export function addDraftImages(sid: string, imgs: DraftImage[]) {
  if (imgs.length === 0) return;
  set((s) => ({ draftImages: { ...s.draftImages, [sid]: [...(s.draftImages[sid] ?? []), ...imgs] } }));
}

export function removeDraftImage(sid: string, id: string) {
  set((s) => ({
    draftImages: {
      ...s.draftImages,
      [sid]: (s.draftImages[sid] ?? []).filter((img) => img.id !== id),
    },
  }));
}

export function setDraftImages(sid: string, imgs: DraftImage[]) {
  set((s) => ({ draftImages: { ...s.draftImages, [sid]: imgs } }));
}

export async function refreshGitStatus(workspace: string): Promise<void> {
  if (!workspace) return;
  try {
    const info = await api.gitStatus(workspace);
    set((s) => ({ gitStatus: { ...s.gitStatus, [workspace]: info } }));
  } catch {
    // Ignore transient git lookup failures.
  }
}

function fail(prefix: string) {
  return (e: unknown) => {
    toast.error(`${prefix}：${errorText(e)}`);
    throw e;
  };
}

let subscribed = false;

export async function init(): Promise<void> {
  if (!subscribed) {
    subscribed = true;
    await Promise.all([
      events.sessionUpdated((s) => set((st) => ({ sessions: { ...st.sessions, [s.id]: s } }))),
      events.sessionRemoved(({ id }) =>
        set((st) => {
          const sessions = { ...st.sessions };
          delete sessions[id];
          const data = { ...st.data };
          delete data[id];
          const currentId = st.currentId === id ? (sortedSessions(sessions)[0]?.id ?? null) : st.currentId;
          return { sessions, data, currentId };
        }),
      ),
      events.turnUpdated((t) => {
        patchData(t.sessionId, (d) => ({ turns: upsertTurn(d.turns, t) }));
        if (t.status === "done" || t.status === "stopped" || t.status === "error") {
          const ws = get().sessions[t.sessionId]?.workspace;
          if (ws) void refreshGitStatus(ws);
        }
      }),
      events.turnRemoved(({ sessionId, turnId }) =>
        patchData(sessionId, (d) => ({
          turns: d.turns.filter((t) => t.id !== turnId),
          items: d.items.filter((i) => i.turnId !== turnId),
        })),
      ),
      events.itemUpserted((i) => patchData(i.sessionId, (d) => ({ items: upsertItem(d.items, i) }))),
      events.todos((e) => patchData(e.sessionId, () => ({ todos: e.todos }))),
      events.jobs((e) => patchData(e.sessionId, () => ({ jobs: e.jobs }))),
      events.jobOutput((e) =>
        patchData(e.sessionId, (d) => ({ jobOutput: { ...d.jobOutput, [e.jobId]: appendOutput(d.jobOutput[e.jobId], e.chunk) } })),
      ),
      events.changedFiles((e) => {
        patchData(e.sessionId, () => ({ changedFiles: e.files }));
        const ws = get().sessions[e.sessionId]?.workspace;
        if (ws) void refreshGitStatus(ws);
      }),
      events.geminiStatus((g) => set({ gemini: g })),
    ]);
  }
  try {
    const b = await api.bootstrap();
    const sessions: Record<string, SessionInfo> = {};
    for (const s of b.sessions) sessions[s.id] = s;
    const first = sortedSessions(sessions)[0]?.id ?? null;
    set({ ready: true, version: b.version, homeDir: b.homeDir, settings: b.settings, gemini: b.gemini, sessions, currentId: first });
    if (first) {
      await loadTimeline(first);
      const ws = sessions[first]?.workspace;
      if (ws) void refreshGitStatus(ws);
    }
  } catch (e) {
    set({ ready: true, bootError: errorText(e) });
  }
}

export async function loadTimeline(sid: string): Promise<void> {
  try {
    const t = await api.timeline(sid);
    set((s) => ({
      sessions: { ...s.sessions, [sid]: t.session },
      data: { ...s.data, [sid]: { ...fromTimeline(t), jobOutput: s.data[sid]?.jobOutput ?? {} } },
    }));
  } catch (e) {
    toast.error(`加载会话失败：${errorText(e)}`);
  }
}

export async function selectSession(sid: string | null): Promise<void> {
  set({ currentId: sid });
  setUi({ selectedFile: null, selectedJob: null });
  if (sid && !get().data[sid]?.loaded) await loadTimeline(sid);
  const ws = sid ? get().sessions[sid]?.workspace : undefined;
  if (ws) void refreshGitStatus(ws);
  setUi({ focusComposer: Date.now() });
}

export async function createSession(a: { workspace: string; title?: string; mode?: PermissionMode; model?: string }) {
  const s = await api.createSession(a).catch(fail("创建会话失败"));
  set((st) => ({ sessions: { ...st.sessions, [s.id]: s }, data: { ...st.data, [s.id]: { ...emptyData(), loaded: true } } }));
  const settings = await api.getSettings().catch(() => null);
  if (settings) set({ settings });
  await selectSession(s.id);
  return s;
}

export async function updateSession(a: Parameters<typeof api.updateSession>[0]) {
  const s = await api.updateSession(a).catch(fail("更新会话失败"));
  set((st) => ({ sessions: { ...st.sessions, [s.id]: s } }));
  return s;
}

export async function deleteSession(id: string, deleteGeminiChat: boolean) {
  await api.deleteSession(id, deleteGeminiChat).catch(fail("删除会话失败"));
}

export async function sendMessage(sid: string, text: string, images: DraftImage[] = []) {
  const t = text.trim();
  if (!t && images.length === 0) return;
  setDraft(sid, "");
  if (images.length > 0) setDraftImages(sid, []);
  const payload: ImageInput[] = images.map((img) => ({
    dataBase64: img.dataBase64,
    mimeType: img.mimeType,
    name: img.name,
  }));
  try {
    const turn = await api.send(sid, t, payload);
    patchData(sid, (d) => ({ turns: upsertTurn(d.turns, turn) }));
  } catch (e) {
    setDraft(sid, text);
    if (images.length > 0) setDraftImages(sid, images);
    toast.error(`发送失败：${errorText(e)}`);
  }
}

export async function cancelQueuedTurn(sid: string, turnId: number): Promise<boolean> {
  try {
    await api.cancelQueuedTurn(sid, turnId);
    patchData(sid, (d) => ({
      turns: d.turns.filter((t) => t.id !== turnId),
      items: d.items.filter((i) => i.turnId !== turnId),
    }));
    return true;
  } catch (e) {
    toast.error(`取消排队失败：${errorText(e)}`);
    return false;
  }
}

export async function saveSettings(s: Settings) {
  const saved = await api.updateSettings(s).catch(fail("保存设置失败"));
  set({ settings: saved });
  return saved;
}

export function currentSession(st: AppState = get()): SessionInfo | null {
  return st.currentId ? (st.sessions[st.currentId] ?? null) : null;
}

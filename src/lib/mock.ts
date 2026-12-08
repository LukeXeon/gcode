// In-memory backend used when the UI runs outside Tauri (vite preview, vitest).

import type { Bootstrap } from "../bindings/Bootstrap";
import type { GeminiStatus } from "../bindings/GeminiStatus";
import type { SessionInfo } from "../bindings/SessionInfo";
import type { SessionTimeline } from "../bindings/SessionTimeline";
import type { Settings } from "../bindings/Settings";
import type { TimelineItem } from "../bindings/TimelineItem";
import type { TurnInfo } from "../bindings/TurnInfo";

type Listener = (payload: unknown) => void;
const listeners = new Map<string, Set<Listener>>();

export function mockEmit(event: string, payload: unknown) {
  listeners.get(event)?.forEach((l) => l(payload));
}

export async function mockListen<T>(event: string, cb: (p: T) => void): Promise<() => void> {
  const set = listeners.get(event) ?? new Set<Listener>();
  set.add(cb as Listener);
  listeners.set(event, set);
  return () => set.delete(cb as Listener);
}

const now = Date.now();

const settings: Settings = {
  defaultMode: "ask",
  defaultModel: null,
  mcpPort: 47821,
  quitGeminiOnExit: true,
  keepGeminiHidden: true,
  theme: "system",
  notifyOnDone: true,
  notifyOnApproval: true,
  recentWorkspaces: ["/tmp/demo-workspace"],
  permissions: { allow: [], deny: [], ask: [] },
  bashTimeoutSecs: 600,
  customInstructions: "",
};

const gemini: GeminiStatus = {
  phase: "ready",
  message: null,
  installed: true,
  version: "1.153.4.1690",
  running: true,
  hidden: true,
  axTrusted: true,
  taskModeAvailable: true,
  quota: "ok",
  models: ["Neon", "Carbon", "Hydrogen"],
  currentModel: "Neon",
  showWindow: false,
  mcpPort: 47821,
  mcpCalls: 12,
  lastMcpCallAt: now - 5000,
  uiLanguage: "zh_CN",
  selftest: [],
};

const session: SessionInfo = {
  id: "s_demo01",
  title: "修复登录页的表单校验",
  workspace: "/tmp/demo-workspace",
  geminiChatId: "c_0000000000000001",
  model: "Neon",
  mode: "ask",
  status: "awaitingApproval",
  createdAt: now - 3_600_000,
  updatedAt: now - 60_000,
  archived: false,
  pendingApprovals: 1,
  turnCount: 1,
};

const turn: TurnInfo = {
  id: 1,
  sessionId: session.id,
  index: 1,
  userText: "登录页的邮箱校验有问题，帮我修一下并补测试",
  status: "awaitingApproval",
  model: "Neon",
  startedAt: now - 120_000,
  endedAt: null,
  finalMarkdown: null,
  geminiTitle: null,
  error: null,
  rewound: false,
};

const diff = `--- a/src/login.ts
+++ b/src/login.ts
@@ -1,5 +1,6 @@
 export function validEmail(s: string) {
-  return s.includes("@");
+  const re = /^[^\\s@]+@[^\\s@]+\\.[^\\s@]+$/;
+  return re.test(s.trim());
 }

 export const x = 1;
`;

const items: TimelineItem[] = [
  { id: 1, sessionId: session.id, turnId: 1, createdAt: now - 120_000, data: { type: "userMessage", text: turn.userText } },
  {
    id: 2,
    sessionId: session.id,
    turnId: 1,
    createdAt: now - 110_000,
    data: { type: "progress", title: "正在深入思考", steps: ["扩展工具配置", "Running MCP tool"] },
  },
  {
    id: 3,
    sessionId: session.id,
    turnId: 1,
    createdAt: now - 100_000,
    data: {
      type: "toolCall",
      callId: "a",
      tool: "read",
      args: { file_path: "/tmp/demo-workspace/src/login.ts" },
      status: "done",
      summary: "读取 src/login.ts（42 行）",
      output: null,
      diff: null,
      exitCode: null,
      jobId: null,
      filePath: "/tmp/demo-workspace/src/login.ts",
      durationMs: 12,
    },
  },
  {
    id: 4,
    sessionId: session.id,
    turnId: 1,
    createdAt: now - 90_000,
    data: {
      type: "toolCall",
      callId: "b",
      tool: "edit",
      args: { file_path: "/tmp/demo-workspace/src/login.ts" },
      status: "done",
      summary: "编辑 src/login.ts（+2 -1）",
      output: null,
      diff,
      exitCode: null,
      jobId: null,
      filePath: "/tmp/demo-workspace/src/login.ts",
      durationMs: 20,
    },
  },
  {
    id: 5,
    sessionId: session.id,
    turnId: 1,
    createdAt: now - 80_000,
    data: {
      type: "approval",
      approvalId: "ap1",
      tool: "bash",
      title: "运行命令",
      details: "Command: npm test\nSid: s_demo01",
      args: { command: "npm test" },
      command: "npm test",
      filePath: null,
      previewDiff: null,
      outsideWorkspace: false,
      dangerous: false,
      buttons: [],
      state: "pending",
      decidedBy: null,
      suggestedRule: "Bash(npm test:*)",
    },
  },
];

const timeline: SessionTimeline = {
  session,
  turns: [turn],
  items,
  todos: [
    { content: "定位邮箱校验逻辑", status: "completed" },
    { content: "修正正则并补测试", status: "inProgress" },
    { content: "运行测试", status: "pending" },
  ],
  jobs: [],
  changedFiles: [{ path: "/tmp/demo-workspace/src/login.ts", kind: "modified", additions: 2, deletions: 1, lastTurnId: 1 }],
};

let nextId = 100;

export async function mockInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const a = args ?? {};
  switch (cmd) {
    case "get_bootstrap":
      return { version: "1.0.0", settings, sessions: [session], gemini, homeDir: "/Users/demo" } satisfies Bootstrap as T;
    case "list_sessions":
      return [session] as T;
    case "get_timeline":
      return timeline as T;
    case "get_settings":
      return settings as T;
    case "update_settings":
      return a.settings as T;
    case "create_session":
      return { ...session, id: `s_${nextId++}`, title: (a.title as string) || "新会话", workspace: a.workspace as string, turnCount: 0, status: "idle", pendingApprovals: 0 } as T;
    case "update_session":
      return { ...session, ...(a as object) } as T;
    case "send_message":
      return { ...turn, id: nextId++, userText: a.text as string, status: "queued" } as T;
    case "cancel_queued_turn":
      return null as T;
    case "read_attachment_data_url":
      return "" as T;
    case "search_files":
      return ["src/login.ts", "src/login.test.ts", "package.json"].filter((f) => f.includes(String(a.query ?? ""))) as T;
    case "get_file_diff":
      return diff as T;
    case "get_git_status":
      return {
        isRepo: true,
        branch: "main",
        ahead: 0,
        behind: 0,
        files: [{ path: "src/login.ts", status: " M", staged: false, untracked: false }],
        worktrees: [{ path: "/tmp/demo-workspace", branch: "main", head: "394d402" }],
      } as T;
    case "get_git_diff":
      return diff as T;
    case "git_stage_file":
    case "git_unstage_file":
    case "git_discard_file":
      return null as T;
    case "git_commit_staged":
      return "[main abc1234] mock commit" as T;
    case "run_shell_command":
      return {
        jobId: `j${nextId++}`,
        sessionId: a.sessionId as string,
        command: a.command as string,
        cwd: "/tmp/demo-workspace",
        status: "exited",
        exitCode: 0,
        startedAt: Date.now(),
        endedAt: Date.now(),
        outputBytes: 0,
      } as T;
    case "list_gemini_chats":
      return [{ chatId: "c_1", title: "示例 Gemini 对话", badge: null, boundSessionId: null }] as T;
    case "run_selftest":
      return [{ name: "辅助功能权限", ok: true, detail: "已授权" }] as T;
    case "gemini_refresh_models":
      return gemini.models as T;
    case "rewind":
      return [] as T;
    default:
      return null as T;
  }
}

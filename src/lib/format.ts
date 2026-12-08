import type { PermissionMode } from "../bindings/PermissionMode";
import type { TurnStatus } from "../bindings/TurnStatus";

export function relTime(ms: number, now = Date.now()): string {
  const d = Math.max(0, now - ms);
  const s = Math.floor(d / 1000);
  if (s < 45) return "刚刚";
  const m = Math.floor(s / 60);
  if (m < 60) return `${Math.max(1, m)} 分钟前`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h} 小时前`;
  const days = Math.floor(h / 24);
  if (days < 7) return `${days} 天前`;
  const dt = new Date(ms);
  return `${dt.getMonth() + 1}月${dt.getDate()}日`;
}

export function clock(ms: number): string {
  const d = new Date(ms);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

export function duration(ms: number): string {
  if (ms < 1000) return `${ms}ms`;
  const s = ms / 1000;
  if (s < 60) return `${s.toFixed(s < 10 ? 1 : 0)}s`;
  const m = Math.floor(s / 60);
  const rest = Math.round(s % 60);
  return `${m}m${rest ? ` ${rest}s` : ""}`;
}

export function baseName(p: string): string {
  const t = p.replace(/\/+$/, "");
  return t.slice(t.lastIndexOf("/") + 1) || t;
}

export function relPath(p: string, root: string, home?: string): string {
  if (root && (p === root || p.startsWith(root.endsWith("/") ? root : root + "/"))) {
    return p.slice(root.length).replace(/^\//, "") || ".";
  }
  if (home && p.startsWith(home + "/")) return "~/" + p.slice(home.length + 1);
  return p;
}

export function tildify(p: string, home?: string): string {
  if (home && (p === home || p.startsWith(home + "/"))) return "~" + p.slice(home.length);
  return p;
}

export const MODE_LABEL: Record<PermissionMode, string> = {
  ask: "询问",
  acceptEdits: "自动接受编辑",
  plan: "规划（只读）",
  bypass: "Bypass",
};

export const MODE_HINT: Record<PermissionMode, string> = {
  ask: "读取自动进行；修改文件和运行命令前询问你",
  acceptEdits: "工作区内的修改自动接受；命令仍会询问",
  plan: "只读：模型只分析和制定计划，不做修改",
  bypass: "全部自动允许，GCode 会替你点确认",
};

export const MODES: PermissionMode[] = ["ask", "acceptEdits", "plan", "bypass"];

export const TURN_STATUS_LABEL: Record<TurnStatus, string> = {
  queued: "排队中",
  sending: "发送中",
  running: "运行中",
  awaitingApproval: "等待批准",
  done: "完成",
  stopped: "已停止",
  error: "出错",
  interrupted: "已中断",
};

export function isActive(s: TurnStatus): boolean {
  return s === "queued" || s === "sending" || s === "running" || s === "awaitingApproval";
}

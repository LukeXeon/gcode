import { Bot, Eye, EyeOff, Gauge, Plug, RotateCw } from "lucide-react";
import { toast } from "sonner";

import type { DriverPhase } from "../bindings/DriverPhase";
import { relTime } from "../lib/format";
import { api, errorText } from "../lib/ipc";
import { cn } from "../lib/utils";
import { setUi, useApp } from "../store/app";

export const PHASE_LABEL: Record<DriverPhase, string> = {
  starting: "正在准备",
  needsAccessibility: "需要辅助功能权限",
  geminiMissing: "未安装 Gemini",
  launching: "正在启动 Gemini",
  needsLogin: "Gemini 未登录",
  ready: "就绪",
  busy: "正在操作 Gemini",
  error: "出错",
};

export function StatusBar() {
  const g = useApp((s) => s.gemini);
  if (!g) return null;
  const tone = g.phase === "ready" || g.phase === "busy" ? "ok" : g.phase === "error" || g.phase === "geminiMissing" ? "danger" : "warn";
  return (
    <div className="flex h-6 shrink-0 items-center gap-3 border-t border-line bg-panel px-3 text-[11px] text-subtle">
      <button
        type="button"
        onClick={() => setUi({ dialog: "settings", settingsTab: "gemini" })}
        className="flex items-center gap-1.5 hover:text-fg"
        title={g.message ?? undefined}
      >
        <span className={cn("size-1.5 rounded-full", tone === "ok" ? "bg-ok" : tone === "danger" ? "bg-danger" : "bg-warn gc-pulse")} />
        Gemini {g.version ?? ""} · {PHASE_LABEL[g.phase]}
        {g.message && g.phase !== "ready" && <span className="max-w-[320px] truncate">· {g.message}</span>}
      </button>
      {g.quota !== "ok" && g.quota !== "unknown" && (
        <span className={cn("flex items-center gap-1", g.quota === "exhausted" ? "text-danger" : "text-warn")}>
          <Gauge className="size-3" />
          {g.quota === "exhausted" ? "任务额度已用完" : "任务额度即将用完"}
        </span>
      )}
      <span className="flex items-center gap-1" title="GCode MCP 服务">
        <Plug className="size-3" /> MCP :{g.mcpPort} · {g.mcpCalls} 次调用{g.lastMcpCallAt ? ` · 最近 ${relTime(g.lastMcpCallAt)}` : ""}
      </span>
      {g.currentModel && (
        <span className="flex items-center gap-1">
          <Bot className="size-3" /> {g.currentModel}
        </span>
      )}
      <div className="flex-1" />
      <button
        type="button"
        onClick={() => void api.showGemini(!g.showWindow).catch((e) => toast.error(errorText(e)))}
        className="flex items-center gap-1 hover:text-fg"
        title="显示或隐藏 Gemini 窗口（用于登录或排查问题）"
      >
        {g.showWindow ? <EyeOff className="size-3" /> : <Eye className="size-3" />}
        {g.showWindow ? "隐藏 Gemini" : "显示 Gemini"}
      </button>
      <button type="button" onClick={() => void api.restartGemini()} className="flex items-center gap-1 hover:text-fg" title="重启 Gemini">
        <RotateCw className="size-3" /> 重启
      </button>
    </div>
  );
}

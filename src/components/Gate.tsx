import { CheckCircle2, Clock, Download, Eye, FolderOpen, KeyRound, Loader2, LogIn, RotateCw, ShieldAlert, Sparkles, TriangleAlert } from "lucide-react";
import { toast } from "sonner";

import type { GeminiStatus } from "../bindings/GeminiStatus";
import { baseName, tildify } from "../lib/format";
import { api, errorText, pickDirectory } from "../lib/ipc";
import { createSession, setUi, useApp } from "../store/app";
import { Button } from "./ui";

/** Blocking guidance when Gemini cannot be driven yet. Returns null when ready. */
export function GeminiGate({ g }: { g: GeminiStatus }) {
  const card = (icon: React.ReactNode, title: string, body: React.ReactNode, actions?: React.ReactNode) => (
    <div className="flex h-full items-center justify-center p-8">
      <div className="w-full max-w-[460px] rounded-2xl border border-line bg-panel p-6 text-center shadow-sm">
        <div className="mb-3 flex justify-center">{icon}</div>
        <div className="mb-1.5 text-[15px] font-semibold">{title}</div>
        <div className="mb-4 text-[12.5px] leading-relaxed text-muted">{body}</div>
        {actions && <div className="flex flex-wrap justify-center gap-2">{actions}</div>}
      </div>
    </div>
  );
  switch (g.phase) {
    case "needsAccessibility":
      return card(
        <KeyRound className="size-8 text-warn" />,
        "需要“辅助功能”权限",
        <>
          GCode 通过 macOS 辅助功能在后台操作 Gemini（填写任务、点确认）。请在 <b>系统设置 › 隐私与安全性 › 辅助功能</b> 中打开 <b>GCode</b> 的开关。授权后这里会自动继续，无需重启。
        </>,
        <Button variant="primary" onClick={() => void api.openAccessibility()}>
          打开系统设置
        </Button>,
      );
    case "geminiMissing":
      return card(
        <Download className="size-8 text-danger" />,
        "没有找到 Gemini 桌面版",
        "GCode 需要已安装并登录的 Gemini（macOS 版），用它的任务模式额度来执行编码任务。安装后这里会自动继续。",
      );
    case "needsLogin":
      return card(
        <LogIn className="size-8 text-accent" />,
        "Gemini 尚未登录",
        "请在 Gemini 窗口里用你的 Google 账号登录（需要可用任务模式的套餐）。登录完成后点“我已登录”，GCode 会重新隐藏 Gemini 窗口。",
        <>
          <Button variant="primary" onClick={() => void api.showGemini(true)}>
            <Eye className="size-3.5" /> 显示 Gemini 窗口
          </Button>
          <Button
            onClick={async () => {
              await api.showGemini(false);
              await api.restartGemini();
            }}
          >
            我已登录
          </Button>
        </>,
      );
    case "error":
      return card(
        <TriangleAlert className="size-8 text-danger" />,
        "无法驱动 Gemini",
        <span className="selectable">{g.message ?? "未知错误"}</span>,
        <>
          <Button variant="primary" onClick={() => void api.restartGemini()}>
            <RotateCw className="size-3.5" /> 重启 Gemini
          </Button>
          <Button onClick={() => void api.showGemini(true)}>
            <Eye className="size-3.5" /> 显示 Gemini 窗口
          </Button>
          <Button variant="ghost" onClick={() => setUi({ dialog: "settings", settingsTab: "gemini" })}>
            运行自检
          </Button>
        </>,
      );
    default:
      return null;
  }
}

export function StartingBanner({ g }: { g: GeminiStatus }) {
  if (g.phase !== "starting" && g.phase !== "launching") return null;
  return (
    <div className="flex items-center gap-2 border-b border-line bg-accent-soft px-4 py-1.5 text-[12px] text-accent">
      <Loader2 className="size-3.5 animate-spin" />
      {g.message ?? "正在准备 Gemini…"}
    </div>
  );
}

export function Welcome() {
  const settings = useApp((s) => s.settings);
  const home = useApp((s) => s.homeDir);
  const g = useApp((s) => s.gemini);
  const open = async (ws?: string) => {
    const dir = ws ?? (await pickDirectory());
    if (!dir) return;
    try {
      await createSession({ workspace: dir });
    } catch (e) {
      toast.error(errorText(e));
    }
  };
  return (
    <div className="flex h-full items-center justify-center overflow-y-auto p-8">
      <div className="w-full max-w-[560px]">
        <div className="mb-6 flex items-center gap-3">
          <div className="flex size-11 items-center justify-center rounded-xl bg-accent text-accent-fg">
            <Sparkles className="size-6" />
          </div>
          <div>
            <div className="text-[18px] font-semibold">GCode</div>
            <div className="text-[12.5px] text-muted">在本机写代码的 Agent，背后由 Gemini 任务模式驱动</div>
          </div>
        </div>
        <Button variant="primary" className="mb-5 h-9 w-full text-[13.5px]" onClick={() => void open()}>
          <FolderOpen className="size-4" /> 选择工作区，开始新会话
        </Button>
        {settings && settings.recentWorkspaces.length > 0 && (
          <div className="mb-6">
            <div className="mb-1.5 flex items-center gap-1 text-[11.5px] font-medium text-subtle">
              <Clock className="size-3" /> 最近的工作区
            </div>
            <div className="overflow-hidden rounded-lg border border-line">
              {settings.recentWorkspaces.slice(0, 6).map((w) => (
                <button key={w} type="button" onClick={() => void open(w)} className="flex w-full items-center gap-2 border-b border-line px-3 py-2 text-left last:border-b-0 hover:bg-hover">
                  <FolderOpen className="size-3.5 text-subtle" />
                  <span className="text-[13px]">{baseName(w)}</span>
                  <span className="ml-auto truncate font-mono text-[11px] text-subtle">{tildify(w, home)}</span>
                </button>
              ))}
            </div>
          </div>
        )}
        <div className="space-y-2 rounded-lg bg-panel p-4 text-[12px] leading-relaxed text-muted">
          <div className="flex gap-2">
            <CheckCircle2 className="mt-0.5 size-3.5 shrink-0 text-ok" />
            额度：使用 Gemini App 的任务模式额度，不消耗 Antigravity 额度。
          </div>
          <div className="flex gap-2">
            <CheckCircle2 className="mt-0.5 size-3.5 shrink-0 text-ok" />
            工具：读写文件、搜索、运行命令都在本机由 GCode 执行，Gemini 通过本地 MCP 调用。
          </div>
          <div className="flex gap-2">
            <ShieldAlert className="mt-0.5 size-3.5 shrink-0 text-warn" />
            权限：默认“询问”模式，修改文件和运行命令前会请你批准；可在输入框左下角切换。
          </div>
          {g && (
            <div className="pt-1 text-[11.5px] text-subtle">
              Gemini {g.version ?? "未知版本"} · 模型：{g.models.length ? g.models.join("、") : "读取中"}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

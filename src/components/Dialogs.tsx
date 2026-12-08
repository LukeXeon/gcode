import { useEffect, useState } from "react";
import { Command } from "cmdk";
import { Check, FolderOpen, Plus, RefreshCw, Trash2, X } from "lucide-react";
import { toast } from "sonner";

import type { PermissionMode } from "../bindings/PermissionMode";
import type { SelfTestItem } from "../bindings/SelfTestItem";
import type { Settings } from "../bindings/Settings";
import type { ThemePref } from "../bindings/ThemePref";
import { baseName, MODE_HINT, MODE_LABEL, MODES, tildify } from "../lib/format";
import { api, errorText, pickDirectory } from "../lib/ipc";
import { cn } from "../lib/utils";
import { createSession, currentSession, EMPTY_LIST, saveSettings, selectSession, setUi, sortedSessions, updateSession, useApp } from "../store/app";
import { Button, Dialog, Field, Select, Spinner, Tabs, TextInput, Toggle } from "./ui";

export function NewSessionDialog() {
  const open = useApp((s) => s.ui.dialog === "newSession");
  const settings = useApp((s) => s.settings);
  const models = useApp((s) => s.gemini?.models ?? EMPTY_LIST);
  const home = useApp((s) => s.homeDir);
  const cur = useApp((s) => currentSession(s));
  const [ws, setWs] = useState("");
  const [title, setTitle] = useState("");
  const [mode, setMode] = useState<PermissionMode>("ask");
  const [model, setModel] = useState<string>("__default__");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!open) return;
    setWs(cur?.workspace ?? settings?.recentWorkspaces[0] ?? "");
    setTitle("");
    setMode(settings?.defaultMode ?? "ask");
    setModel(settings?.defaultModel ?? "__default__");
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps

  const close = () => setUi({ dialog: null });
  const create = async () => {
    if (!ws) return;
    setBusy(true);
    try {
      await createSession({ workspace: ws, title: title || undefined, mode, model: model === "__default__" ? undefined : model });
      close();
    } catch {
      /* toast shown */
    } finally {
      setBusy(false);
    }
  };

  const recents = (settings?.recentWorkspaces ?? []).filter((w) => w !== ws).slice(0, 5);
  return (
    <Dialog
      open={open}
      onClose={close}
      title="新建会话"
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            取消
          </Button>
          <Button variant="primary" disabled={!ws} loading={busy} onClick={() => void create()}>
            创建
          </Button>
        </>
      }
    >
      <div className="space-y-4 px-4 py-4">
        <div>
          <div className="mb-1.5 text-[12px] font-medium text-muted">工作区</div>
          <div className="flex gap-2">
            <div className="flex h-7.5 min-w-0 flex-1 items-center rounded-md border border-line-strong bg-bg px-2.5 font-mono text-[12px]">
              <span className="truncate">{ws ? tildify(ws, home) : <span className="text-subtle">未选择</span>}</span>
            </div>
            <Button
              onClick={async () => {
                const d = await pickDirectory(ws || undefined);
                if (d) setWs(d);
              }}
            >
              <FolderOpen className="size-3.5" /> 选择…
            </Button>
          </div>
          {recents.length > 0 && (
            <div className="mt-2 flex flex-wrap gap-1.5">
              {recents.map((w) => (
                <button key={w} type="button" onClick={() => setWs(w)} title={w} className="rounded-md bg-sunken px-2 py-0.5 text-[11.5px] text-muted hover:text-fg">
                  {baseName(w)}
                </button>
              ))}
            </div>
          )}
        </div>
        <div>
          <div className="mb-1.5 text-[12px] font-medium text-muted">标题（可选，留空时使用 Gemini 生成的标题）</div>
          <TextInput value={title} onChange={(e) => setTitle(e.target.value)} placeholder="例如：重构登录流程" onKeyDown={(e) => e.key === "Enter" && void create()} />
        </div>
        <div className="grid grid-cols-2 gap-3">
          <div>
            <div className="mb-1.5 text-[12px] font-medium text-muted">权限模式</div>
            <Select<PermissionMode>
              value={mode}
              className="h-7.5 w-full justify-between border border-line-strong bg-bg"
              options={MODES.map((m) => ({ value: m, label: MODE_LABEL[m], hint: MODE_HINT[m] }))}
              onChange={setMode}
            />
          </div>
          <div>
            <div className="mb-1.5 text-[12px] font-medium text-muted">模型</div>
            <Select<string>
              value={model}
              className="h-7.5 w-full justify-between border border-line-strong bg-bg"
              options={[{ value: "__default__", label: "默认" }, ...models.map((m) => ({ value: m, label: m }))]}
              onChange={setModel}
            />
          </div>
        </div>
      </div>
    </Dialog>
  );
}

function RuleList({ title, hint, rules, onChange }: { title: string; hint: string; rules: string[]; onChange: (r: string[]) => void }) {
  const [v, setV] = useState("");
  const add = () => {
    const t = v.trim();
    if (!t || rules.includes(t)) return;
    onChange([...rules, t]);
    setV("");
  };
  return (
    <div className="py-2">
      <div className="text-[13px]">{title}</div>
      <div className="mb-1.5 text-[11.5px] text-subtle">{hint}</div>
      <div className="space-y-1">
        {rules.map((r) => (
          <div key={r} className="flex items-center gap-2 rounded-md bg-sunken px-2 py-1">
            <code className="flex-1 font-mono text-[12px]">{r}</code>
            <button type="button" onClick={() => onChange(rules.filter((x) => x !== r))} className="text-subtle hover:text-danger">
              <Trash2 className="size-3.5" />
            </button>
          </div>
        ))}
      </div>
      <div className="mt-1.5 flex gap-2">
        <TextInput value={v} onChange={(e) => setV(e.target.value)} placeholder="例如 Bash(npm test:*)" onKeyDown={(e) => e.key === "Enter" && add()} className="font-mono text-[12px]" />
        <Button onClick={add}>
          <Plus className="size-3.5" /> 添加
        </Button>
      </div>
    </div>
  );
}

function SelfTest() {
  const g = useApp((s) => s.gemini);
  const [items, setItems] = useState<SelfTestItem[] | null>(null);
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    try {
      setItems(await api.selftest());
    } catch (e) {
      toast.error(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  useEffect(() => {
    void run();
  }, []);
  return (
    <div className="space-y-3">
      <div className="grid grid-cols-2 gap-x-6 gap-y-1 rounded-lg bg-sunken p-3 text-[12px]">
        <span className="text-subtle">状态</span>
        <span>{g?.phase}</span>
        <span className="text-subtle">版本</span>
        <span>{g?.version ?? "—"}</span>
        <span className="text-subtle">界面语言</span>
        <span>{g?.uiLanguage ?? "—"}</span>
        <span className="text-subtle">任务模式</span>
        <span>{g?.taskModeAvailable === true ? "可用" : g?.taskModeAvailable === false ? "不可用" : "未检测"}</span>
        <span className="text-subtle">模型</span>
        <span>{g?.models.join("、") || "—"}</span>
        <span className="text-subtle">MCP 端口</span>
        <span>{g?.mcpPort}</span>
      </div>
      <div className="flex gap-2">
        <Button onClick={() => void run()} loading={busy}>
          <RefreshCw className="size-3.5" /> 运行自检
        </Button>
        <Button onClick={() => void api.refreshModels().then(() => toast.success("已刷新模型列表")).catch((e) => toast.error(errorText(e)))}>刷新模型</Button>
        <Button onClick={() => void api.restartGemini()}>重启 Gemini</Button>
        <Button onClick={() => void api.openAccessibility()}>辅助功能设置</Button>
      </div>
      {items === null ? (
        <Spinner />
      ) : (
        <div className="overflow-hidden rounded-lg border border-line">
          {items.map((i) => (
            <div key={i.name} className="flex items-center gap-2 border-b border-line px-3 py-1.5 text-[12.5px] last:border-b-0">
              {i.ok ? <Check className="size-3.5 text-ok" /> : <X className="size-3.5 text-danger" />}
              <span>{i.name}</span>
              <span className="ml-auto truncate font-mono text-[11px] text-subtle" title={i.detail}>
                {i.detail}
              </span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

export function SettingsDialog() {
  const open = useApp((s) => s.ui.dialog === "settings");
  const tab = useApp((s) => s.ui.settingsTab);
  const settings = useApp((s) => s.settings);
  const models = useApp((s) => s.gemini?.models ?? EMPTY_LIST);
  const version = useApp((s) => s.version);
  const [draft, setDraft] = useState<Settings | null>(null);
  useEffect(() => {
    if (open && settings) setDraft(structuredClone(settings));
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
  const close = () => setUi({ dialog: null });
  if (!draft) return null;
  const set = <K extends keyof Settings>(k: K, v: Settings[K]) => setDraft({ ...draft, [k]: v });
  const dirty = JSON.stringify(draft) !== JSON.stringify(settings);
  return (
    <Dialog
      open={open}
      onClose={close}
      width={640}
      title={
        <Tabs
          value={tab}
          onChange={(t) => setUi({ settingsTab: t })}
          tabs={[
            { value: "general", label: "常规" },
            { value: "permissions", label: "权限" },
            { value: "gemini", label: "Gemini" },
            { value: "about", label: "关于" },
          ]}
        />
      }
      footer={
        tab === "general" || tab === "permissions" ? (
          <>
            <Button variant="ghost" onClick={close}>
              关闭
            </Button>
            <Button
              variant="primary"
              disabled={!dirty}
              onClick={async () => {
                await saveSettings(draft);
                toast.success("设置已保存");
              }}
            >
              保存
            </Button>
          </>
        ) : undefined
      }
    >
      <div className="px-5 py-3">
        {tab === "general" && (
          <div className="divide-y divide-line">
            <Field label="默认权限模式" hint="新建会话时使用">
              <Select<PermissionMode> value={draft.defaultMode} options={MODES.map((m) => ({ value: m, label: MODE_LABEL[m], hint: MODE_HINT[m] }))} onChange={(v) => set("defaultMode", v)} align="end" />
            </Field>
            <Field label="默认模型" hint="任务模式下的 Gemini 模型；“跟随 Gemini”时沿用 Gemini 当前选择">
              <Select<string>
                value={draft.defaultModel ?? "__none__"}
                options={[{ value: "__none__", label: "跟随 Gemini" }, ...models.map((m) => ({ value: m, label: m }))]}
                onChange={(v) => set("defaultModel", v === "__none__" ? null : v)}
                align="end"
              />
            </Field>
            <Field label="主题">
              <Select<ThemePref>
                value={draft.theme}
                options={[
                  { value: "system", label: "跟随系统" },
                  { value: "light", label: "浅色" },
                  { value: "dark", label: "深色" },
                ]}
                onChange={(v) => set("theme", v)}
                align="end"
              />
            </Field>
            <Field label="轮次完成时通知" hint="窗口不在前台时发送系统通知">
              <Toggle checked={draft.notifyOnDone} onChange={(v) => set("notifyOnDone", v)} />
            </Field>
            <Field label="需要批准时通知">
              <Toggle checked={draft.notifyOnApproval} onChange={(v) => set("notifyOnApproval", v)} />
            </Field>
            <Field label="保持 Gemini 窗口隐藏" hint="Gemini 被激活时自动重新隐藏（“显示 Gemini”开关优先）">
              <Toggle checked={draft.keepGeminiHidden} onChange={(v) => set("keepGeminiHidden", v)} />
            </Field>
            <Field label="退出 GCode 时同时退出 Gemini">
              <Toggle checked={draft.quitGeminiOnExit} onChange={(v) => set("quitGeminiOnExit", v)} />
            </Field>
            <Field label="命令默认超时（秒）" hint="bash 命令的总时长上限，模型可以按需调整">
              <TextInput type="number" min={30} max={7200} value={draft.bashTimeoutSecs} onChange={(e) => set("bashTimeoutSecs", Math.max(30, Number(e.target.value) || 600))} className="w-24 text-right" />
            </Field>
            <div className="py-2.5">
              <div className="text-[13px]">自定义指令</div>
              <div className="mb-1.5 text-[11.5px] text-subtle">附加在每个会话的第一条消息里，例如代码风格、语言偏好</div>
              <textarea
                value={draft.customInstructions}
                onChange={(e) => set("customInstructions", e.target.value)}
                className="h-24 w-full resize-none rounded-md border border-line-strong bg-bg px-2.5 py-2 text-[12.5px] outline-none focus:border-accent"
                placeholder="例如：回答使用简体中文；遵循项目已有的代码风格；改完运行 pnpm test"
              />
            </div>
          </div>
        )}
        {tab === "permissions" && (
          <div>
            <div className="mb-2 rounded-lg bg-sunken p-3 text-[12px] leading-relaxed text-muted">
              全局规则对所有项目生效；项目规则写在 <code className="font-mono">&lt;工作区&gt;/.gcode/settings.json</code>（审批卡上的“本项目始终允许”会自动写入）。
              <br />
              语法：<code className="font-mono">Bash</code>、<code className="font-mono">Bash(npm test)</code>（完全匹配）、<code className="font-mono">Bash(npm test:*)</code>（前缀）、
              <code className="font-mono">Edit(src/**)</code>、<code className="font-mono">Read(~/notes/**)</code>。优先级：拒绝 &gt; 询问 &gt; 允许 &gt; 权限模式默认。高风险命令（rm -rf、sudo、git push --force 等）即使命中允许规则也会询问（Bypass 模式除外）。
            </div>
            <RuleList title="允许" hint="匹配时自动允许" rules={draft.permissions.allow} onChange={(r) => set("permissions", { ...draft.permissions, allow: r })} />
            <RuleList title="询问" hint="匹配时总是询问（即使模式允许）" rules={draft.permissions.ask} onChange={(r) => set("permissions", { ...draft.permissions, ask: r })} />
            <RuleList title="拒绝" hint="匹配时直接拒绝（任何模式下）" rules={draft.permissions.deny} onChange={(r) => set("permissions", { ...draft.permissions, deny: r })} />
          </div>
        )}
        {tab === "gemini" && <SelfTest />}
        {tab === "about" && (
          <div className="space-y-2 py-2 text-[12.5px] text-muted">
            <div className="text-[15px] font-semibold text-fg">GCode {version}</div>
            <div>在本机写代码的 Agent IDE。GCode 在后台驱动 Gemini 桌面版的任务模式，并通过本地 MCP 为它提供文件读写、搜索和命令执行能力。</div>
            <div>数据目录：<code className="font-mono">~/.gcode</code>（设置、会话数据库、日志、MCP 令牌）。</div>
            <div>Gemini 配置：<code className="font-mono">~/.gemini/config/mcp_config.json</code> 中的 <code className="font-mono">gcode</code> 条目。</div>
          </div>
        )}
      </div>
    </Dialog>
  );
}

export function CommandPalette() {
  const open = useApp((s) => s.ui.dialog === "palette");
  const sessions = useApp((s) => s.sessions);
  const cur = useApp((s) => currentSession(s));
  const models = useApp((s) => s.gemini?.models ?? EMPTY_LIST);
  const showWindow = useApp((s) => s.gemini?.showWindow ?? false);
  const close = () => setUi({ dialog: null });
  const run = (f: () => void | Promise<unknown>) => () => {
    close();
    void Promise.resolve(f()).catch((e) => toast.error(errorText(e)));
  };
  if (!open) return null;
  const item = "flex cursor-default items-center gap-2 rounded-md px-2 py-1.5 text-[13px] data-[selected=true]:bg-active";
  return (
    <Dialog open={open} onClose={close} width={560}>
      <Command label="命令面板" className="flex flex-col">
        <Command.Input autoFocus placeholder="搜索会话或命令…" className="h-11 border-b border-line bg-transparent px-4 text-[14px] outline-none placeholder:text-subtle" />
        <Command.List className="max-h-[52vh] overflow-y-auto p-1.5">
          <Command.Empty className="px-3 py-6 text-center text-[12.5px] text-subtle">没有结果</Command.Empty>
          <Command.Group heading="操作" className="[&_[cmdk-group-heading]]:px-2 [&_[cmdk-group-heading]]:py-1 [&_[cmdk-group-heading]]:text-[11px] [&_[cmdk-group-heading]]:text-subtle">
            <Command.Item className={item} onSelect={run(() => setUi({ dialog: "newSession" }))}>
              新建会话
            </Command.Item>
            <Command.Item className={item} onSelect={run(() => setUi({ dialog: "settings", settingsTab: "general" }))}>
              打开设置
            </Command.Item>
            <Command.Item className={item} onSelect={run(() => api.showGemini(!showWindow))}>
              {showWindow ? "隐藏 Gemini 窗口" : "显示 Gemini 窗口"}
            </Command.Item>
            <Command.Item className={item} onSelect={run(() => api.restartGemini())}>
              重启 Gemini
            </Command.Item>
            <Command.Item className={item} onSelect={run(() => setUi({ dialog: "settings", settingsTab: "gemini" }))}>
              运行 Gemini 自检
            </Command.Item>
            {cur &&
              MODES.map((m) => (
                <Command.Item key={m} className={item} value={`mode ${m} ${MODE_LABEL[m]}`} onSelect={run(() => updateSession({ id: cur.id, mode: m }))}>
                  权限模式：{MODE_LABEL[m]}
                  {cur.mode === m && <Check className="ml-auto size-3.5 text-accent" />}
                </Command.Item>
              ))}
            {cur &&
              models.map((m) => (
                <Command.Item key={m} className={item} value={`model ${m}`} onSelect={run(() => updateSession({ id: cur.id, model: m }))}>
                  模型：{m}
                  {cur.model === m && <Check className="ml-auto size-3.5 text-accent" />}
                </Command.Item>
              ))}
          </Command.Group>
          <Command.Group heading="会话" className="[&_[cmdk-group-heading]]:px-2 [&_[cmdk-group-heading]]:py-1 [&_[cmdk-group-heading]]:text-[11px] [&_[cmdk-group-heading]]:text-subtle">
            {sortedSessions(sessions).map((s) => (
              <Command.Item key={s.id} className={item} value={`${s.title} ${s.workspace} ${s.id}`} onSelect={run(() => selectSession(s.id))}>
                <span className={cn("size-1.5 rounded-full", s.status === "running" ? "bg-accent" : s.status === "awaitingApproval" ? "bg-warn" : "bg-line-strong")} />
                <span className="truncate">{s.title}</span>
                <span className="ml-auto truncate text-[11px] text-subtle">{baseName(s.workspace)}</span>
              </Command.Item>
            ))}
          </Command.Group>
        </Command.List>
      </Command>
    </Dialog>
  );
}

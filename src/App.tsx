import { useEffect } from "react";
import { Group, Panel, Separator } from "react-resizable-panels";
import { Toaster } from "sonner";

import { Composer } from "./components/Composer";
import { CommandPalette, NewSessionDialog, SettingsDialog } from "./components/Dialogs";
import { GeminiGate, StartingBanner, Welcome } from "./components/Gate";
import { RightPanel } from "./components/RightPanel";
import { SessionHeader } from "./components/SessionHeader";
import { Sidebar } from "./components/Sidebar";
import { StatusBar } from "./components/StatusBar";
import { Timeline } from "./components/Timeline";
import { Spinner } from "./components/ui";
import { mod } from "./lib/utils";
import { currentSession, init, selectSession, setUi, sortedSessions, useApp } from "./store/app";

function useTheme() {
  const pref = useApp((s) => s.settings?.theme ?? "system");
  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark = pref === "dark" || (pref === "system" && mq.matches);
      document.documentElement.classList.toggle("dark", dark);
    };
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [pref]);
}

function useShortcuts() {
  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      if (!mod(e)) return;
      const st = useApp.getState();
      const k = e.key.toLowerCase();
      if (k === "n" && !e.shiftKey) {
        e.preventDefault();
        setUi({ dialog: "newSession" });
      } else if (k === "k") {
        e.preventDefault();
        setUi({ dialog: st.ui.dialog === "palette" ? null : "palette" });
      } else if (k === ",") {
        e.preventDefault();
        setUi({ dialog: "settings", settingsTab: "general" });
      } else if (k === "b") {
        e.preventDefault();
        setUi({ sidebar: !st.ui.sidebar });
      } else if (k === "j") {
        e.preventDefault();
        setUi({ right: !st.ui.right });
      } else if (/^[1-9]$/.test(k)) {
        const list = sortedSessions(st.sessions);
        const s = list[Number(k) - 1];
        if (s) {
          e.preventDefault();
          void selectSession(s.id);
        }
      }
    };
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, []);
}

export default function App() {
  const ready = useApp((s) => s.ready);
  const bootError = useApp((s) => s.bootError);
  const ui = useApp((s) => s.ui);
  const session = useApp((s) => currentSession(s));
  const gemini = useApp((s) => s.gemini);
  useTheme();
  useShortcuts();
  useEffect(() => {
    void init();
  }, []);

  if (!ready) {
    return (
      <div className="flex h-full items-center justify-center">
        <Spinner className="size-5" />
      </div>
    );
  }
  if (bootError) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-2 p-8 text-center">
        <div className="text-[15px] font-semibold">GCode 启动失败</div>
        <div className="selectable max-w-[560px] text-[12.5px] text-muted">{bootError}</div>
        <div className="text-[11.5px] text-subtle">日志：~/.gcode/logs/gcode.log</div>
      </div>
    );
  }

  const gate = gemini ? GeminiGate({ g: gemini }) : null;

  return (
    <div className="flex h-full flex-col">
      <div className="min-h-0 flex-1">
        <Group orientation="horizontal" className="h-full">
          {ui.sidebar && (
            <>
              <Panel id="sidebar" defaultSize={260} minSize={200} maxSize={420}>
                <Sidebar />
              </Panel>
              <Separator className="w-px bg-line transition-colors hover:bg-accent data-[separator=active]:bg-accent" />
            </>
          )}
          <Panel id="main" minSize={420}>
            <div className="flex h-full min-w-0 flex-col">
              {session ? (
                <>
                  <SessionHeader session={session} />
                  {gemini && <StartingBanner g={gemini} />}
                  {gate ?? (
                    <>
                      <Timeline session={session} />
                      <Composer session={session} />
                    </>
                  )}
                </>
              ) : (
                <>
                  <div data-tauri-drag-region className="h-[38px] shrink-0" />
                  {gemini && <StartingBanner g={gemini} />}
                  {gate ?? <Welcome />}
                </>
              )}
            </div>
          </Panel>
          {ui.right && session && !gate && (
            <>
              <Separator className="w-px bg-line transition-colors hover:bg-accent data-[separator=active]:bg-accent" />
              <Panel id="right" defaultSize={360} minSize={260} maxSize={720}>
                <RightPanel session={session} />
              </Panel>
            </>
          )}
        </Group>
      </div>
      <StatusBar />
      <NewSessionDialog />
      <SettingsDialog />
      <CommandPalette />
      <Toaster position="bottom-right" richColors closeButton toastOptions={{ className: "text-[12.5px]" }} />
    </div>
  );
}

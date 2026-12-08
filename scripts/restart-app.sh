#!/usr/bin/env bash
# 安全构建并无缝重启 /Applications/GCode.app（适用于在 GCode 内自举开发 GCode）
#
# 用法：
#   ./scripts/restart-app.sh          # 构建、预拷贝并延迟 2 秒无缝重启
#   ./scripts/restart-app.sh --no-build  # 跳过构建，直接安装现有 release 产物并重启
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_BUNDLE="$ROOT/src-tauri/target/release/bundle/macos/GCode.app"
TARGET="/Applications/GCode.app"
STAGING="/Applications/GCode.app.new"

if [[ "${1:-}" != "--no-build" ]]; then
  cd "$ROOT"
  pnpm tauri build --bundles app
fi

if [[ ! -d "$APP_BUNDLE" ]]; then
  echo "找不到构建产物：$APP_BUNDLE" >&2
  exit 1
fi

OLD_PID="$(ps -axo pid,command | awk '/\/Applications\/GCode\.app\/Contents\/MacOS\/gcode/ && !/awk/ {if (!p) p=$1} END {print p}')"

rm -rf "$STAGING"
ditto "$APP_BUNDLE" "$STAGING"

# 使用 setsid() 彻底脱离当前进程组，避免旧 GCode 退出清理子进程时误杀重启脚本；
# 延迟 2 秒再退出旧进程，确保当前 MCP 响应先完整返回给用户。
/usr/bin/perl -MPOSIX=setsid -e '
my ($old_pid, $target, $staging) = @ARGV;
my $pid = fork();
exit 0 if $pid;
setsid();
open STDIN, "<", "/dev/null";
open STDOUT, ">", "/dev/null";
open STDERR, ">", "/dev/null";
sleep 2;
if ($old_pid && $old_pid =~ /^\d+$/) {
  system("osascript", "-e", "tell application \"GCode\" to quit");
  for (1..20) {
    last if kill(0, $old_pid) == 0;
    select(undef, undef, undef, 0.2);
  }
  kill("TERM", $old_pid) if kill(0, $old_pid);
  sleep 1 if kill(0, $old_pid);
  kill("KILL", $old_pid) if kill(0, $old_pid);
}
system("rm", "-rf", $target);
rename($staging, $target);
system("open", "-a", $target);
' -- "${OLD_PID:-}" "$TARGET" "$STAGING"

echo "已安排在 2 秒后替换并重启 ${TARGET}（旧 PID: ${OLD_PID:-无}）"

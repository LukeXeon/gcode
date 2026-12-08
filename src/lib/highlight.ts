// Lazily created shiki highlighter shared by all code blocks.

import type { HighlighterGeneric, BundledLanguage, BundledTheme } from "shiki";

let highlighter: Promise<HighlighterGeneric<BundledLanguage, BundledTheme>> | null = null;
const loaded = new Set<string>();

const ALIASES: Record<string, string> = {
  sh: "bash",
  shell: "bash",
  zsh: "bash",
  console: "bash",
  js: "javascript",
  ts: "typescript",
  py: "python",
  rs: "rust",
  yml: "yaml",
  md: "markdown",
  text: "plaintext",
  txt: "plaintext",
  plaintext: "plaintext",
  objc: "objective-c",
  kt: "kotlin",
};

export const THEMES = { light: "github-light", dark: "github-dark-dimmed" } as const;

async function get() {
  if (!highlighter) {
    highlighter = import("shiki").then((m) =>
      m.createHighlighter({ themes: [THEMES.light, THEMES.dark], langs: [] }),
    );
  }
  return highlighter;
}

export function normalizeLang(lang: string | undefined): string {
  const l = (lang ?? "").toLowerCase().trim();
  return ALIASES[l] ?? (l || "plaintext");
}

export async function highlight(code: string, lang: string | undefined): Promise<string | null> {
  const l = normalizeLang(lang);
  if (l === "plaintext") return null;
  try {
    const h = await get();
    if (!loaded.has(l)) {
      const { bundledLanguages } = await import("shiki");
      if (!(l in bundledLanguages)) return null;
      await h.loadLanguage(l as BundledLanguage);
      loaded.add(l);
    }
    return h.codeToHtml(code, {
      lang: l,
      themes: { light: THEMES.light, dark: THEMES.dark },
      defaultColor: false,
    });
  } catch {
    return null;
  }
}

export function langFromPath(path: string): string {
  const ext = path.slice(path.lastIndexOf(".") + 1).toLowerCase();
  const map: Record<string, string> = {
    ts: "typescript",
    tsx: "tsx",
    js: "javascript",
    jsx: "jsx",
    rs: "rust",
    py: "python",
    go: "go",
    java: "java",
    kt: "kotlin",
    swift: "swift",
    c: "c",
    h: "c",
    cc: "cpp",
    cpp: "cpp",
    hpp: "cpp",
    m: "objective-c",
    mm: "objective-cpp",
    json: "json",
    toml: "toml",
    yaml: "yaml",
    yml: "yaml",
    md: "markdown",
    css: "css",
    scss: "scss",
    html: "html",
    vue: "vue",
    sh: "bash",
    zsh: "bash",
    sql: "sql",
    rb: "ruby",
    php: "php",
    gradle: "groovy",
    xml: "xml",
    dart: "dart",
    lua: "lua",
  };
  return map[ext] ?? "plaintext";
}

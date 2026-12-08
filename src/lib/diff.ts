// Unified diff → line model with old/new line numbers.

export type DiffLineKind = "add" | "del" | "ctx" | "hunk" | "meta";

export interface DiffLine {
  kind: DiffLineKind;
  text: string;
  oldNo: number | null;
  newNo: number | null;
}

export interface DiffFile {
  oldPath: string | null;
  newPath: string | null;
  lines: DiffLine[];
  additions: number;
  deletions: number;
}

const HUNK = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(.*)$/;
const GIT_META = /^(diff --git |index |new file mode |deleted file mode |old mode |new mode |rename from |rename to |similarity index |Binary files )/;

export function parseUnifiedDiff(text: string): DiffFile[] {
  const files: DiffFile[] = [];
  let cur: DiffFile | null = null;
  let oldNo = 0;
  let newNo = 0;
  const ensure = (): DiffFile => {
    if (!cur) {
      cur = { oldPath: null, newPath: null, lines: [], additions: 0, deletions: 0 };
      files.push(cur);
    }
    return cur;
  };
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  if (lines.length && lines[lines.length - 1] === "") lines.pop();
  for (const raw of lines) {
    if (GIT_META.test(raw)) {
      if (raw.startsWith("Binary files ")) {
        ensure().lines.push({ kind: "meta", text: raw, oldNo: null, newNo: null });
      }
      continue;
    }
    if (raw.startsWith("--- ")) {
      cur = { oldPath: stripPrefix(raw.slice(4)), newPath: null, lines: [], additions: 0, deletions: 0 };
      files.push(cur);
      continue;
    }
    if (raw.startsWith("+++ ") && cur && cur.newPath === null && cur.lines.length === 0) {
      cur.newPath = stripPrefix(raw.slice(4));
      continue;
    }
    const f = ensure();
    const m = HUNK.exec(raw);
    if (m) {
      oldNo = parseInt(m[1], 10);
      newNo = parseInt(m[3], 10);
      f.lines.push({ kind: "hunk", text: raw, oldNo: null, newNo: null });
      continue;
    }
    if (raw.startsWith("\\")) {
      f.lines.push({ kind: "meta", text: raw, oldNo: null, newNo: null });
    } else if (raw.startsWith("+")) {
      f.lines.push({ kind: "add", text: raw.slice(1), oldNo: null, newNo: newNo++ });
      f.additions++;
    } else if (raw.startsWith("-")) {
      f.lines.push({ kind: "del", text: raw.slice(1), oldNo: oldNo++, newNo: null });
      f.deletions++;
    } else {
      f.lines.push({ kind: "ctx", text: raw.startsWith(" ") ? raw.slice(1) : raw, oldNo: oldNo++, newNo: newNo++ });
    }
  }
  return files;
}

function stripPrefix(p: string): string {
  const t = p.split("\t")[0].trim();
  if (t === "/dev/null") return t;
  return t.replace(/^[ab]\//, "");
}

export function diffStats(text: string): { additions: number; deletions: number } {
  return parseUnifiedDiff(text).reduce(
    (acc, f) => ({ additions: acc.additions + f.additions, deletions: acc.deletions + f.deletions }),
    { additions: 0, deletions: 0 },
  );
}

import { describe, expect, it } from "vitest";

import { diffStats, parseUnifiedDiff } from "./diff";

const D = `--- a/src/a.ts
+++ b/src/a.ts
@@ -1,3 +1,4 @@
 one
-two
+TWO
+three
 four
\\ No newline at end of file
`;

describe("parseUnifiedDiff", () => {
  it("parses paths, line numbers and stats", () => {
    const [f] = parseUnifiedDiff(D);
    expect(f.oldPath).toBe("src/a.ts");
    expect(f.newPath).toBe("src/a.ts");
    expect(f.additions).toBe(2);
    expect(f.deletions).toBe(1);
    const kinds = f.lines.map((l) => l.kind);
    expect(kinds).toEqual(["hunk", "ctx", "del", "add", "add", "ctx", "meta"]);
    const four = f.lines.find((l) => l.text === "four")!;
    expect(four.oldNo).toBe(3);
    expect(four.newNo).toBe(4);
  });

  it("handles diffs without headers", () => {
    const s = diffStats("@@ -1 +1 @@\n-a\n+b\n");
    expect(s).toEqual({ additions: 1, deletions: 1 });
  });

  it("handles empty input", () => {
    expect(parseUnifiedDiff("")).toEqual([]);
  });

  it("ignores git diff metadata headers", () => {
    const g = `diff --git a/foo.ts b/foo.ts\nindex 1234567..89abcdef 100644\n--- a/foo.ts\n+++ b/foo.ts\n@@ -1 +1 @@\n-old\n+new\n`;
    const [f] = parseUnifiedDiff(g);
    expect(f.oldPath).toBe("foo.ts");
    expect(f.lines.map((l) => l.kind)).toEqual(["hunk", "del", "add"]);
  });
});

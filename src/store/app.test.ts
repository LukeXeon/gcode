import { describe, expect, it } from "vitest";

import type { TimelineItem } from "../bindings/TimelineItem";
import type { TurnInfo } from "../bindings/TurnInfo";
import { appendOutput, sortedSessions, upsertItem, upsertTurn } from "./app";

const item = (id: number, text: string): TimelineItem => ({ id, sessionId: "s", turnId: 1, createdAt: 0, data: { type: "userMessage", text } });
const turn = (id: number, index: number, status: TurnInfo["status"] = "running"): TurnInfo => ({
  id,
  sessionId: "s",
  index,
  userText: "x",
  status,
  model: null,
  startedAt: 0,
  endedAt: null,
  finalMarkdown: null,
  geminiTitle: null,
  error: null,
  rewound: false,
});

describe("reducers", () => {
  it("upsertItem appends, replaces and keeps order", () => {
    let items: TimelineItem[] = [];
    items = upsertItem(items, item(2, "b"));
    items = upsertItem(items, item(1, "a"));
    items = upsertItem(items, item(3, "c"));
    expect(items.map((i) => i.id)).toEqual([1, 2, 3]);
    items = upsertItem(items, item(2, "B"));
    expect(items).toHaveLength(3);
    expect(items[1].data).toEqual({ type: "userMessage", text: "B" });
  });

  it("upsertTurn replaces by id and sorts by index", () => {
    let turns = upsertTurn([], turn(10, 2));
    turns = upsertTurn(turns, turn(9, 1));
    turns = upsertTurn(turns, turn(10, 2, "done"));
    expect(turns.map((t) => t.id)).toEqual([9, 10]);
    expect(turns[1].status).toBe("done");
  });

  it("appendOutput caps length", () => {
    expect(appendOutput("abc", "def", 4)).toBe("cdef");
    expect(appendOutput(undefined, "x")).toBe("x");
  });

  it("sortedSessions hides archived and sorts by update time", () => {
    const base = { title: "", workspace: "/w", geminiChatId: null, model: null, mode: "ask" as const, status: "idle" as const, createdAt: 0, pendingApprovals: 0, turnCount: 0 };
    const list = sortedSessions({
      a: { ...base, id: "a", updatedAt: 1, archived: false },
      b: { ...base, id: "b", updatedAt: 3, archived: false },
      c: { ...base, id: "c", updatedAt: 2, archived: true },
    });
    expect(list.map((s) => s.id)).toEqual(["b", "a"]);
  });
});

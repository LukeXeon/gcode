import { describe, expect, it, beforeAll } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";

import App from "./App";

beforeAll(() => {
  // jsdom lacks these browser APIs.
  window.matchMedia ??= ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {}, onchange: null, addListener() {}, removeListener() {}, dispatchEvent: () => false })) as unknown as typeof window.matchMedia;
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView ??= () => {};
});

describe("App with mock backend", () => {
  it("renders the session, timeline items and the pending approval", async () => {
    render(<App />);
    await waitFor(() => expect(screen.getAllByText("修复登录页的表单校验").length).toBeGreaterThan(0));
    expect(screen.getByText("读取 src/login.ts（42 行）")).toBeTruthy();
    expect(screen.getByText("编辑 src/login.ts（+2 -1）")).toBeTruthy();
    expect(screen.getByText(/需要你批准：运行命令/)).toBeTruthy();
    expect(screen.getByText("本项目始终允许")).toBeTruthy();
    expect(screen.getByText(/有 1 个操作等待你批准/)).toBeTruthy();
    expect(screen.getByText(/MCP :47821/)).toBeTruthy();
  });
});

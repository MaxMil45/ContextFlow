import { beforeEach, expect, it, vi } from "vitest";

import html from "../toast.html?raw";

const { invoke, listen } = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen }));
vi.mock("./themeCore", () => ({ watchTheme: vi.fn() }));

const el = (id: string) => document.getElementById(id)!;

beforeEach(() => {
  vi.resetModules();
  document.body.innerHTML = new DOMParser().parseFromString(html, "text/html").body.innerHTML;
  invoke.mockResolvedValue(null);
  listen.mockResolvedValue(() => {});
});

it("shows the note you left, and clears it for the next card", async () => {
  await import("./toast");
  const show = listen.mock.calls.at(-1)![1] as (e: { payload: object }) => void;

  show({
    payload: {
      generation: 1,
      kind: "saved",
      title: "“Sales” is ready",
      note: "reply to the pricing objection",
      body: "3 apps · 2.1 s",
    },
  });
  expect(el("toast-note").hidden).toBe(false);
  expect(el("toast-note").textContent).toBe("reply to the pricing objection");
  expect(el("toast-body").textContent).toBe("3 apps · 2.1 s");

  show({ payload: { generation: 2, kind: "saved", title: "“Dev” is ready", note: null, body: "1 app · 0.4 s" } });
  expect(el("toast-note").hidden).toBe(true);
  expect(el("toast-note").textContent).toBe("");
});

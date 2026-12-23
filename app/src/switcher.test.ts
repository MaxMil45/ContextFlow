// The switcher is a page of its own with no framework: give it the elements
// switcher.html has and a stand-in for Tauri, then press keys.

import { expect, it, vi } from "vitest";

const invoke = vi.fn(async (command: string) =>
  command === "list_workspaces"
    ? [{ id: "a", name: "Uni", isActive: false, isTrusted: true, isArchived: false, latest: { createdAt: "2026-01-01T00:00:00Z" } }]
    : undefined,
);
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

it("leaves Enter and Escape to an input method while it is composing", async () => {
  document.body.innerHTML = `
    <input id="q" /><div id="list"></div>
    <label id="note-row" hidden><span id="note-label"></span><input id="note" /></label>`;
  await import("./switcher");
  await vi.waitFor(() => expect(document.querySelectorAll(".row")).toHaveLength(1));
  const press = (key: string, isComposing: boolean) =>
    document.getElementById("q")!.dispatchEvent(new KeyboardEvent("keydown", { key, isComposing, bubbles: true }));
  const called = () => invoke.mock.calls.map((c) => c[0]).filter((c) => c !== "list_workspaces");

  // The focus stays in the box, so this is what a screen reader reads out.
  const picked = document.getElementById("q")!.getAttribute("aria-activedescendant");
  expect(document.getElementById(picked!)).toBe(document.querySelector(".row"));

  press("Enter", true);
  press("Escape", true);
  expect(called()).toEqual([]);

  press("Enter", false);
  expect(called()).toEqual(["quick_switch"]);
});

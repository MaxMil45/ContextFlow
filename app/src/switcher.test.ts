// The switcher is a page of its own with no framework: give it the elements
// switcher.html has and a stand-in for Tauri, then press keys.

import { beforeAll, beforeEach, expect, it, vi } from "vitest";

import type { DeskPictures } from "./bindings/DeskPictures";
import type { DeskPreview } from "./bindings/DeskPreview";
import page from "../switcher.html?raw";

const saved = (id: string, name: string, extra = {}) => ({
  id,
  name,
  isActive: false,
  isTrusted: true,
  isArchived: false,
  latest: { createdAt: "2026-01-01T00:00:00Z" },
  ...extra,
});
const workspaces = [saved("a", "Uni"), saved("b", "Chess"), saved("c", "Work"), saved("d", "New", { latest: null })];

const screenArea = { x: 0, y: 0, width: 1920, height: 1080 };
const looked = (applicationId: string): DeskPreview => ({
  version: 3,
  fitsDisplays: false,
  monitors: [{ rect: screenArea, workArea: screenArea }],
  windows: [{ applicationId, state: "maximized", rect: screenArea, monitor: 0 }],
});

const preview = vi.fn(async (id: string) => looked({ a: "onenote", b: "steam", c: "excel" }[id]!));
const photos = vi.fn(async (_: string): Promise<DeskPictures> => ({ on: false, taken: false, windows: [] }));
const invoke = vi.fn(async (command: string, args?: { workspace: string }) => {
  if (command === "list_workspaces") return workspaces.slice(0, 1);
  if (command === "get_desk_preview") return preview(args!.workspace);
  if (command === "get_desk_pictures") return photos(args!.workspace);
  return undefined;
});
let opened: (e: { payload: unknown }) => void;
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (_: string, handler: typeof opened) => {
    opened = handler;
    return () => {};
  },
}));

const press = (key: string, isComposing = false) =>
  document.getElementById("q")!.dispatchEvent(new KeyboardEvent("keydown", { key, isComposing, bubbles: true }));
const drawing = () => document.querySelector("#desk [role=img]");
const asked = () => preview.mock.calls.map(([id]) => id);

beforeAll(async () => {
  document.body.append(new DOMParser().parseFromString(page, "text/html").getElementById("panel")!);
  await import("./switcher");
  await vi.waitFor(() => expect(document.querySelectorAll(".row")).toHaveLength(1));
});
beforeEach(() => {
  preview.mockClear();
  invoke.mockClear();
});

it("leaves Enter and Escape to an input method while it is composing", () => {
  const called = () => invoke.mock.calls.map((c) => c[0]).filter((c) => !c.startsWith("get_desk_"));

  // The focus stays in the box, so this is what a screen reader reads out.
  const picked = document.getElementById("q")!.getAttribute("aria-activedescendant");
  expect(document.getElementById(picked!)).toBe(document.querySelector(".row"));

  press("Enter", true);
  press("Escape", true);
  expect(called()).toEqual([]);

  press("Enter");
  expect(called()).toEqual(["quick_switch"]);
});

it("shows how the picked workspace looked, without taking the focus", async () => {
  opened({ payload: workspaces });
  // The list is there first: nothing was asked for, so nothing was waited for.
  expect(document.querySelectorAll(".row")).toHaveLength(4);
  expect(asked()).toEqual([]);
  await vi.waitFor(() => expect(drawing()).toHaveAttribute("aria-label", expect.stringContaining("OneNote")));
  // No version is chosen here: the backend picks the one it would restore.
  expect(invoke).toHaveBeenCalledWith("get_desk_preview", { workspace: "a", version: null });
  expect(document.getElementById("desk")).toHaveTextContent("How it looked in v3");
  expect(document.activeElement).toBe(document.getElementById("q"));
});

it("asks only for the row the arrows stop at, and once each time it opens", async () => {
  opened({ payload: workspaces });
  press("ArrowDown");
  press("ArrowDown");
  expect(drawing()).toBeNull();
  await vi.waitFor(() => expect(drawing()).toHaveAttribute("aria-label", expect.stringContaining("Excel")));
  expect(asked()).toEqual(["c"]);

  press("ArrowUp");
  await vi.waitFor(() => expect(drawing()).toHaveAttribute("aria-label", expect.stringContaining("Steam")));
  press("ArrowDown");
  expect(drawing()).toHaveAttribute("aria-label", expect.stringContaining("Excel"));
  expect(asked()).toEqual(["c", "b"]);

  press("ArrowDown");
  expect(document.getElementById("desk")).toBeEmptyDOMElement();
});

it("drops a picture that arrives after the selection moved on or the switcher opened again", async () => {
  let answer!: (d: DeskPreview) => void;
  preview.mockImplementationOnce(() => new Promise((done) => (answer = done)));
  opened({ payload: workspaces });
  await vi.waitFor(() => expect(asked()).toEqual(["a"]));
  opened({ payload: workspaces.slice(1) });
  answer(looked("notepad"));
  await vi.waitFor(() => expect(drawing()).toHaveAttribute("aria-label", expect.stringContaining("Steam")));
  opened({ payload: workspaces });
  await vi.waitFor(() => expect(drawing()).toHaveAttribute("aria-label", expect.stringContaining("OneNote")));
});

it("says so when there is no picture, and still switches", async () => {
  preview.mockRejectedValueOnce(new Error("damaged"));
  opened({ payload: workspaces });
  await vi.waitFor(() => expect(document.getElementById("desk")).toHaveTextContent("No picture for this one"));
  press("Enter");
  expect(invoke).toHaveBeenCalledWith("quick_switch", { target: "a", note: null });
});

it("adds the pictures of the windows once they arrive, and keeps the drawing if they can't be read", async () => {
  let answer!: (p: DeskPictures) => void;
  photos.mockImplementationOnce(() => new Promise((done) => (answer = done)));
  opened({ payload: workspaces });
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("get_desk_pictures", { workspace: "a", version: 3 }));
  expect(drawing()).toHaveAttribute("aria-label", expect.stringContaining("OneNote"));
  expect(document.querySelector("#desk image")).toBeNull();
  answer({ on: true, taken: true, windows: [{ window: 0, url: "data:image/jpeg;base64,/9j/" }] });
  await vi.waitFor(() => expect(document.querySelector("#desk image")).not.toBeNull());

  photos.mockRejectedValueOnce(new Error("gone"));
  press("ArrowDown");
  expect(document.querySelector("#desk image")).toBeNull();
  await vi.waitFor(() => expect(drawing()).toHaveAttribute("aria-label", expect.stringContaining("Steam")));
  await vi.waitFor(() => expect(photos).toHaveBeenLastCalledWith("b"));
  expect(drawing()).not.toBeNull();
});

it("names the note box after the workspace you're in, each time it opens", () => {
  const here = (name: string) => opened({ payload: workspaces.map((w) => ({ ...w, isActive: w.name === name })) });
  here("Uni");
  expect(document.getElementById("note")).toHaveAttribute("aria-label", "Note for “Uni” (optional)");
  here("Chess");
  expect(document.getElementById("note")).toHaveAttribute("aria-label", "Note for “Chess” (optional)");
});

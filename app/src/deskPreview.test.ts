import { describe, expect, it } from "vitest";

import type { DeskPreview } from "./bindings/DeskPreview";
import { arrange, describeDesk, drawDesk } from "./deskPreview";

type Window = DeskPreview["windows"][number];
const area = (x: number, y: number, width: number, height: number) => ({ x, y, width, height });
const display = (x: number, y: number, width: number, height: number, taskbar = 0) => ({
  rect: area(x, y, width, height),
  workArea: area(x, y, width, height - taskbar),
});
const win = (applicationId: string, rect: Window["rect"], state: Window["state"] = "normal", monitor = 0): Window => ({
  applicationId,
  rect,
  state,
  monitor,
});
const desk = (monitors: DeskPreview["monitors"], windows: Window[] = []): DeskPreview => ({
  version: 1,
  fitsDisplays: false,
  monitors,
  windows,
});
const one = display(0, 0, 1000, 500);
const ids = (d: DeskPreview) => arrange(d, 1000, 500).windows.map((w) => w.applicationId);

describe("Where things go", () => {
  it("keeps displays of any size in place, also left of zero and on their side", () => {
    const at = arrange(desk([display(0, 0, 3840, 2160), display(-1080, -200, 1080, 1920), display(3840, 1080, 1920, 1080)]), 684, 400);
    expect(at.width).toBe(684);
    expect(at.screens).toEqual([area(108, 20, 384, 216), area(0, 0, 108, 192), area(492, 128, 192, 108)]);
  });

  it("fits the height when that is the tighter side", () => {
    const at = arrange(desk([display(0, 0, 1080, 1920)]), 640, 192);
    expect([at.width, at.height]).toEqual([108, 192]);
  });

  it("draws a maximized window over its display's work area, not at the place it returns to", () => {
    const monitors = [display(-1000, 0, 1000, 500, 40), one];
    const at = arrange(desk(monitors, [win("chrome", area(-900, 50, 300, 200), "maximized")]), 2000, 500);
    expect(at.windows[0]!.box).toEqual(area(0, 0, 1000, 460));
  });

  it("falls back to the whole display when the work area makes no sense", () => {
    const at = arrange(desk([{ rect: one.rect, workArea: area(0, 0, 0, 0) }], [win("chrome", one.rect, "maximized")]), 1000, 500);
    expect(at.windows[0]!.box).toEqual(one.rect);
  });

  it("lists minimized windows apart, without a box", () => {
    const d = desk([one], [win("slack", area(0, 0, 500, 500), "minimized"), win("code", area(0, 0, 500, 500))]);
    expect(ids(d)).toEqual(["code"]);
    expect(arrange(d, 1000, 500).minimized).toEqual(["slack"]);
  });

  it("draws the top of the saved stack last", () => {
    const d = desk([one], [win("top", area(0, 0, 400, 300)), win("middle", area(100, 50, 400, 300)), win("bottom", area(200, 100, 400, 300))]);
    expect(ids(d)).toEqual(["bottom", "middle", "top"]);
  });

  it("puts a covered window's label where it can be seen", () => {
    const at = arrange(desk([one], [win("top", area(0, 0, 400, 500)), win("under", area(0, 0, 1000, 500))]), 1000, 500);
    expect(at.windows[0]!.clear).toEqual(area(400, 0, 600, 500));
  });

  it("lists a window that others cover completely, also when no single one does", () => {
    const d = desk([one], [win("left", area(0, 0, 505, 500)), win("right", area(495, 0, 505, 500)), win("chrome", one.rect, "maximized")]);
    expect(ids(d)).toEqual(["right", "left"]);
    expect(arrange(d, 1000, 500).behind).toEqual(["chrome"]);
  });

  it("cuts a window at the edge of the displays", () => {
    const at = arrange(desk([one], [win("code", area(-200, 300, 600, 600))]), 1000, 500);
    expect(at.windows[0]!.box).toEqual(area(0, 300, 400, 200));
  });

  it("lists windows off every display, and those only showing their invisible border", () => {
    const d = desk([one], [win("far", area(5000, 0, 300, 300)), win("edge", area(992, 0, 300, 300))]);
    expect(ids(d)).toEqual([]);
    expect(arrange(d, 1000, 500).offScreen).toEqual(["far", "edge"]);
  });

  it("spans two displays without spilling a border onto a third", () => {
    const monitors = [one, display(1000, 0, 1000, 500), display(0, 500, 1000, 500)];
    const at = arrange(desk(monitors, [win("excel", area(500, 100, 1000, 408))]), 2000, 1000);
    expect(at.windows[0]!.box).toEqual(area(500, 100, 1000, 400));
  });

  it("keeps a tiny window visible and inside the picture", () => {
    const { box } = arrange(desk([one], [win("tiny", area(998, 498, 2, 2))]), 200, 100).windows[0]!;
    expect(box).toEqual(area(196, 96, 4, 4));
  });

  it("copes with sixty windows", () => {
    const many = Array.from({ length: 60 }, (_, i) => win(`app${i}`, area((i % 10) * 100, Math.floor(i / 10) * 80, 100, 80)));
    expect(arrange(desk([one], many), 640, 220).windows).toHaveLength(60);
  });
});

describe("The drawing", () => {
  const busy = desk(
    [one],
    [
      win("chrome", area(0, 0, 600, 500)),
      win("code", area(900, 0, 40, 40)),
      win("slack", area(0, 0, 10, 10), "minimized"),
      win("slack", area(0, 0, 10, 10), "minimized"),
    ],
  );

  it("names a window where the name fits and leaves the rest to the icon", () => {
    const names = (el: HTMLElement) => [...el.querySelectorAll(".desk-name")].map((n) => n.textContent);
    const el = drawDesk(busy, 500, 250);
    expect(names(el)).toEqual(["Google Chrome"]);
    expect(el.querySelectorAll(".desk-box")).toHaveLength(2);
    expect(el.querySelector(".desk-row")).toHaveTextContent("MinimizedSlack ×2");
  });

  it("is one picture with one short description, and takes no focus", () => {
    const el = drawDesk(busy, 500, 250);
    expect(el).toHaveAttribute("role", "img");
    expect(el).toHaveAttribute("aria-label", "1 display. 4 windows. Open: Google Chrome, VS Code. Minimized: Slack (2 windows).");
    expect(el.querySelectorAll("a, button, input, [tabindex], title")).toHaveLength(0);
  });

  it("shows a window's picture in its box, cut where the box is, and keeps the rest as it was", () => {
    const cut = desk([one], [win("chrome", area(-200, 0, 600, 500)), win("code", area(500, 0, 500, 500))]);
    const url = "data:image/jpeg;base64,/9j/";
    const el = drawDesk(cut, 1000, 500, 8, { on: true, taken: true, windows: [{ window: 0, url }, { window: 7, url }] });
    const photos = [...el.querySelectorAll("image")];
    expect(photos).toHaveLength(1);
    const at = (e: Element, names: string[]) => names.map((n) => Number(e.getAttribute(n)));
    // The picture keeps its shape: the part left of the display is clipped, not squeezed in.
    expect(at(photos[0]!, ["x", "width", "height"])).toEqual([-200, 600, 500]);
    const clip = el.querySelector("clipPath")!;
    expect(at(clip.firstElementChild!, ["x", "width"])).toEqual([1.5, 397]);
    expect(photos[0]!.parentElement).toHaveAttribute("clip-path", `url(#${clip.id})`);
    expect(el.querySelectorAll(".desk-box")).toHaveLength(2);
    expect(el).toHaveAttribute("aria-label", describeDesk(cut));
    // Two drawings on one page never share a clip.
    const again = drawDesk(cut, 1000, 500, 8, { on: true, taken: true, windows: [{ window: 0, url }] });
    expect(again.querySelector("clipPath")!.id).not.toBe(clip.id);
  });

  it("fills the work area with the picture of a maximized window", () => {
    const at = arrange(desk([display(0, 0, 1000, 500, 40)], [win("chrome", area(9, 9, 90, 90), "maximized")]), 1000, 500);
    expect(at.windows[0]).toMatchObject({ index: 0, whole: area(0, 0, 1000, 460) });
  });

  it("keeps the description short with many programs", () => {
    const many = Array.from({ length: 30 }, (_, i) => win(`app${i}`, area(i * 30, 0, 30, 30)));
    expect(describeDesk(desk([one], many))).toMatch(/^1 display\. 30 windows\. Open: App0, .*App5 and 24 more programs\.$/);
  });

  it("says so when there are no windows, or no display details", () => {
    const empty = drawDesk(desk([one]), 500, 250);
    expect(empty).toHaveTextContent("No windows were saved.");
    expect(empty.querySelectorAll(".desk-screen")).toHaveLength(1);

    const old = drawDesk(desk([], [win("notepad", one.rect), win("slack", one.rect, "minimized")]), 500, 250);
    expect(old.querySelector("svg.desk-picture")).toBeNull();
    expect(old).toHaveTextContent("Saved without display details, so there is nothing to draw.OpenNotepadMinimizedSlack");
  });

  it("shortens a long row and says how many it leaves out", () => {
    const rows = ["a", "b", "c", "d", "e"].map((id) => win(id, one.rect, "minimized"));
    expect(drawDesk(desk([one], rows), 200, 100, 3).querySelector(".desk-row")).toHaveTextContent("MinimizedABC+2 more");
  });
});

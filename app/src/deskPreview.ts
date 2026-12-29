// A small drawing of a saved workspace: each display as an outline, each window
// as a box where it was saved. One function for the workspace page and the
// switcher, so it uses no framework. Made only from what was saved: it is where
// the windows were, not a promise of what comes back.

import { appIconName, ICON_SHAPES } from "./appIcons";
import type { DeskPictures } from "./bindings/DeskPictures";
import type { DeskPreview } from "./bindings/DeskPreview";
import type { DeskRect } from "./bindings/DeskRect";
import { friendlyAppName, plural } from "./format";

export type Box = { x: number; y: number; width: number; height: number };
export type DrawnWindow = {
  applicationId: string;
  box: Box;
  /** The largest part of the box that no window above it covers: the label goes here. */
  clear: Box;
  /** All of the window, also what the box leaves out because it was off the displays: where its picture goes. */
  whole: Box;
  /** Its place in the saved windows. */
  index: number;
};
export type Arrangement = {
  width: number;
  height: number;
  screens: Box[];
  /** In the order to draw them: the top of the stack last. */
  windows: DrawnWindow[];
  /** Programs with a window that has no box, one entry per window. */
  behind: string[];
  minimized: string[];
  offScreen: string[];
};

const overlap = (a: Box, b: Box): Box | undefined => {
  const x = Math.max(a.x, b.x);
  const y = Math.max(a.y, b.y);
  const width = Math.min(a.x + a.width, b.x + b.width) - x;
  const height = Math.min(a.y + a.height, b.y + b.height) - y;
  return width > 0 && height > 0 ? { x, y, width, height } : undefined;
};

const around = (boxes: Box[]): Box => {
  const x = Math.min(...boxes.map((b) => b.x));
  const y = Math.min(...boxes.map((b) => b.y));
  return {
    x,
    y,
    width: Math.max(...boxes.map((b) => b.x + b.width)) - x,
    height: Math.max(...boxes.map((b) => b.y + b.height)) - y,
  };
};

/** What is left of `a` once `b` lies on top of it, in up to four pieces. */
const without = (a: Box, b: Box): Box[] => {
  const o = overlap(a, b);
  if (!o) return [a];
  return [
    { x: a.x, y: a.y, width: a.width, height: o.y - a.y },
    { x: a.x, y: o.y + o.height, width: a.width, height: a.y + a.height - o.y - o.height },
    { x: a.x, y: o.y, width: o.x - a.x, height: o.height },
    { x: o.x + o.width, y: o.y, width: a.x + a.width - o.x - o.width, height: o.height },
  ].filter((p) => p.width > 0 && p.height > 0);
};

/** Saved pixels of a window that must be on a display for it to be seen: less is only Windows' invisible border. */
const SEEN = 20;
/** Drawn pixels: the smallest box, so a tiny window is still a visible speck. */
const SMALLEST = 4;

/** Fit the saved desk into at most `maxWidth` by `maxHeight`. */
export function arrange(desk: DeskPreview, maxWidth: number, maxHeight: number): Arrangement {
  const none = { width: 0, height: 0, screens: [], windows: [], behind: [], minimized: [], offScreen: [] };
  const names = (state: string) => desk.windows.filter((w) => w.state === state).map((w) => w.applicationId);
  if (!desk.monitors.length) return { ...none, minimized: names("minimized") };

  const all = around(desk.monitors.map((m) => m.rect));
  const scale = Math.min(maxWidth / all.width, maxHeight / all.height);
  // Edges are rounded, not sizes, so things that touch on the desk touch here.
  const place = (r: DeskRect): Box => {
    const x = Math.round((r.x - all.x) * scale);
    const y = Math.round((r.y - all.y) * scale);
    return {
      x,
      y,
      width: Math.round((r.x - all.x + r.width) * scale) - x,
      height: Math.round((r.y - all.y + r.height) * scale) - y,
    };
  };
  const width = Math.round(all.width * scale);
  const height = Math.round(all.height * scale);
  const atLeast = (b: Box): Box => {
    const w = Math.max(b.width, SMALLEST);
    const h = Math.max(b.height, SMALLEST);
    return { x: Math.max(0, Math.min(b.x, width - w)), y: Math.max(0, Math.min(b.y, height - h)), width: w, height: h };
  };

  const windows: DrawnWindow[] = [];
  const behind: string[] = [];
  const offScreen: string[] = [];
  const above: Box[] = [];
  for (const [index, w] of desk.windows.entries()) {
    if (w.state === "minimized") continue;
    const on = w.monitor === null ? undefined : desk.monitors[w.monitor];
    let seen: Box | undefined;
    let whole = w.rect;
    if (w.state === "maximized" && on) {
      // Its saved rectangle is the one it returns to, not the one it fills.
      seen = overlap(on.workArea, on.rect) ?? on.rect;
      whole = seen;
    } else {
      const parts = desk.monitors
        .map((m) => overlap(w.rect, m.rect))
        .filter((p) => p !== undefined)
        .filter((p) => p.width >= Math.min(SEEN, w.rect.width) && p.height >= Math.min(SEEN, w.rect.height));
      if (parts.length) seen = around(parts);
    }
    if (!seen) {
      offScreen.push(w.applicationId);
      continue;
    }
    const box = atLeast(place(seen));
    let clear = [box];
    for (const b of above) clear = clear.flatMap((p) => without(p, b));
    // A sliver of a pixel or so comes from rounding.
    clear = clear.filter((p) => p.width > 1 && p.height > 1);
    if (!clear.length) {
      behind.push(w.applicationId);
      continue;
    }
    above.push(box);
    const largest = clear.reduce((a, b) => (b.width * b.height > a.width * a.height ? b : a));
    windows.unshift({ applicationId: w.applicationId, box, clear: largest, whole: place(whole), index });
  }
  return {
    width,
    height,
    screens: desk.monitors.map((m) => atLeast(place(m.rect))),
    windows,
    behind,
    minimized: names("minimized"),
    offScreen,
  };
}

/** Each program once with how many windows it has, in the order given. */
const counted = (ids: string[]): Array<[string, number]> => {
  const counts = new Map<string, number>();
  for (const id of ids) counts.set(id, (counts.get(id) ?? 0) + 1);
  return [...counts];
};

const spoken = (ids: string[]): string => {
  const names = counted(ids).map(([id, n]) => friendlyAppName(id) + (n > 1 ? ` (${n} windows)` : ""));
  const more = names.length - 6;
  return names.slice(0, 6).join(", ") + (more > 0 ? ` and ${plural(more, "more program")}` : "");
};

/** The drawing in words, for a screen reader. */
export function describeDesk(desk: DeskPreview): string {
  const { minimized, offScreen } = arrange(desk, 1000, 1000);
  const open = desk.windows.filter((w) => w.state !== "minimized").map((w) => w.applicationId);
  for (const id of offScreen) open.splice(open.indexOf(id), 1);
  return [
    desk.monitors.length ? plural(desk.monitors.length, "display") : "Saved without display details",
    desk.windows.length ? plural(desk.windows.length, "window") : "no windows",
    open.length && `Open: ${spoken(open)}`,
    minimized.length && `Minimized: ${spoken(minimized)}`,
    offScreen.length && `Off every display: ${spoken(offScreen)}`,
  ]
    .filter(Boolean)
    .join(". ") + ".";
}

const svg = (name: string, attributes: Record<string, string | number>, className?: string): SVGElement => {
  const el = document.createElementNS("http://www.w3.org/2000/svg", name);
  for (const [k, v] of Object.entries(attributes)) el.setAttribute(k, String(v));
  if (className) el.setAttribute("class", className);
  return el;
};

const html = (name: string, className: string, text = ""): HTMLElement => {
  const el = document.createElement(name);
  el.className = className;
  el.textContent = text;
  return el;
};

const icon = (applicationId: string, size: number, x = 0, y = 0): SVGElement => {
  const el = svg("svg", { x, y, width: size, height: size, viewBox: "0 0 24 24" }, "desk-icon");
  el.append(...ICON_SHAPES[appIconName(applicationId)].map(([shape, attributes]) => svg(shape, attributes)));
  return el;
};

/** A box with one pixel of room around it, so neighbours don't share an edge. */
const outline = (b: Box, inset: number, className: string) =>
  svg(
    "rect",
    {
      x: b.x + inset,
      y: b.y + inset,
      width: Math.max(1, b.width - 2 * inset),
      height: Math.max(1, b.height - 2 * inset),
      rx: Math.min(4, b.width / 6, b.height / 6),
    },
    className,
  );

let clips = 0;

/** The window's picture, cut off where its box is. */
const pictureIn = (box: Box, whole: Box, url: string): SVGElement => {
  const id = `desk-clip-${++clips}`;
  const clip = svg("clipPath", { id });
  clip.append(outline(box, 1.5, ""));
  const g = svg("g", { "clip-path": `url(#${id})` });
  g.append(clip, svg("image", { ...whole, href: url, preserveAspectRatio: "none" }, "desk-photo"));
  return g;
};

const ICON = 14;
/** Room around the icon in its box. */
const GAP = 5;
/** About as wide as a letter of the 11 px label gets. */
const LETTER = 6.4;

function row(label: string, ids: string[], most: number): HTMLElement {
  const el = html("div", "desk-row");
  el.append(html("span", "desk-label", label));
  const programs = counted(ids);
  for (const [id, n] of programs.slice(0, most)) {
    const item = html("span", "desk-app");
    item.append(icon(id, 12), html("span", "", friendlyAppName(id) + (n > 1 ? ` ×${n}` : "")));
    el.append(item);
  }
  if (programs.length > most) el.append(html("span", "desk-more", `+${programs.length - most} more`));
  return el;
}

/**
 * The drawing, at most `maxWidth` by `maxHeight`, with a row under it for the
 * windows that have no box (at most `most` programs each). One picture to a
 * screen reader, and nothing in it takes the focus. `photos` are the pictures
 * of the windows that have one; they lie over the icon and name, which show
 * again if one can't be read.
 */
export function drawDesk(
  desk: DeskPreview,
  maxWidth: number,
  maxHeight: number,
  most = 8,
  photos?: DeskPictures,
): HTMLElement {
  const photo = new Map(photos?.windows.map((p) => [p.window, p.url]));
  const at = arrange(desk, maxWidth, maxHeight);
  const root = html("div", "desk");
  root.setAttribute("role", "img");
  root.setAttribute("aria-label", describeDesk(desk));
  if (!desk.monitors.length) {
    root.append(html("p", "desk-empty", "Saved without display details, so there is nothing to draw."));
    const open = desk.windows.filter((w) => w.state !== "minimized").map((w) => w.applicationId);
    if (open.length) root.append(row("Open", open, most));
  } else {
    const picture = svg("svg", { width: at.width, height: at.height, viewBox: `0 0 ${at.width} ${at.height}` }, "desk-picture");
    picture.append(...at.screens.map((s) => outline(s, 0.5, "desk-screen")));
    for (const { applicationId, box, clear, whole, index } of at.windows) {
      const g = svg("g", {}, "desk-window");
      g.append(outline(box, 1.5, "desk-box"));
      if (clear.width >= ICON + 2 * GAP && clear.height >= ICON + 2 * GAP) {
        g.append(icon(applicationId, ICON, clear.x + GAP, clear.y + GAP));
        const name = friendlyAppName(applicationId);
        if (clear.width >= ICON + 3 * GAP + name.length * LETTER) {
          const text = svg("text", { x: clear.x + ICON + 2 * GAP, y: clear.y + GAP + 11 }, "desk-name");
          text.textContent = name;
          g.append(text);
        }
      }
      const url = photo.get(index);
      if (url) g.append(pictureIn(box, whole, url), outline(box, 1.5, "desk-frame"));
      picture.append(g);
    }
    root.append(picture);
    if (!desk.windows.length) root.append(html("p", "desk-empty", "No windows were saved."));
  }
  if (at.behind.length) root.append(row("Behind", at.behind, most));
  if (at.minimized.length) root.append(row("Minimized", at.minimized, most));
  if (at.offScreen.length) root.append(row("Off every display", at.offScreen, most));
  return root;
}

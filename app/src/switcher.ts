// The global workspace switcher. Its own small page with no framework: kept
// warm between uses so repeat presses appear instantaneously, and refreshed
// via `switcher://open` before each show.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import type { DeskPictures } from "./bindings/DeskPictures";
import type { DeskPreview } from "./bindings/DeskPreview";
import { drawDesk } from "./deskPreview";
import { workspaceColor } from "./swatches";
import { applyTheme, readTheme, watchTheme } from "./themeCore";

watchTheme();

type Workspace = {
  id: string;
  name: string;
  isActive: boolean;
  isTrusted: boolean;
  isArchived: boolean;
  latest: { createdAt: string } | null;
};

const q = document.getElementById("q") as HTMLInputElement;
const list = document.getElementById("list")!;
const note = document.getElementById("note") as HTMLInputElement;
const noteRow = document.getElementById("note-row")!;
const noteLabel = document.getElementById("note-label")!;
const desk = document.getElementById("desk")!;
let all: Workspace[] = [];
let shown: Workspace[] = [];
let index = 0;
let switching = false;

const rtf = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });
function ago(iso: string): string {
  const s = Math.round((new Date(iso).getTime() - Date.now()) / 1000);
  for (const [u, n] of [["day", 86400], ["hour", 3600], ["minute", 60]] as const) {
    if (Math.abs(s) >= n) return rtf.format(Math.round(s / n), u);
  }
  return rtf.format(s, "second");
}

const switchable = (w: Workspace) => w.latest !== null && w.isTrusted;

function render() {
  list.replaceChildren();
  if (!shown.length) {
    const none = document.createElement("div");
    none.className = "none";
    none.textContent = all.length ? "No workspace matches." : "No workspaces yet. Create one in ContextFlow.";
    list.append(none);
    announce();
    return;
  }
  shown.forEach((w, i) => {
    const row = document.createElement("button");
    row.className = "row";
    row.id = `option-${i}`;
    row.setAttribute("role", "option");
    row.setAttribute("aria-selected", String(i === index));
    row.disabled = !switchable(w);
    // Rows are picked with the arrows or the mouse. Tab goes straight from the
    // search box to the note: a row with the focus would take the first space
    // typed in the note as a click and switch before the note was finished.
    row.tabIndex = -1;
    const dot = document.createElement("span");
    dot.className = "dot";
    dot.style.background = workspaceColor(w.id);
    dot.textContent = w.name.charAt(0);
    const text = document.createElement("span");
    text.className = "text";
    const name = document.createElement("span");
    name.className = "name";
    name.textContent = w.name;
    const meta = document.createElement("span");
    meta.className = "meta";
    meta.textContent = !w.latest
      ? "Nothing saved yet"
      : !w.isTrusted
        ? "Imported: approve it in ContextFlow first"
        : w.isActive
          ? "You're here now"
          : `Saved ${ago(w.latest.createdAt)}`;
    text.append(name, meta);
    row.append(dot, text);
    row.addEventListener("mousemove", () => {
      if (index !== i) {
        index = i;
        mark();
      }
    });
    row.addEventListener("click", () => choose(w));
    list.append(row);
  });
  announce();
}

// The picture beside the list. It is asked for only once the selection has
// rested a moment, after the switcher is on screen, so neither opening it nor
// holding an arrow key waits for one. The pictures of the windows, if there are
// any, follow once the drawing is there. Kept until the switcher opens again:
// by then there may be a newer version, or other displays.
const REST_MS = 80;
let pictures = new Map<string, HTMLElement[]>();
let resting: number | undefined;
let showing: string | undefined;

const caption = (text: string) => {
  const el = document.createElement("div");
  el.className = "desk-caption";
  el.textContent = text;
  return el;
};

function picture() {
  const w = shown[index];
  if (w?.id === showing) return;
  showing = w?.id;
  clearTimeout(resting);
  desk.replaceChildren(...((w && pictures.get(w.id)) ?? []));
  if (!w?.latest || pictures.has(w.id)) return;
  const kept = pictures;
  resting = window.setTimeout(async () => {
    const show = (drawn: HTMLElement[]) => {
      kept.set(w.id, drawn);
      // The selection may have moved on, or the switcher been opened again.
      if (kept === pictures && showing === w.id) desk.replaceChildren(...drawn);
    };
    let saved: DeskPreview;
    try {
      saved = await invoke<DeskPreview>("get_desk_preview", { workspace: w.id, version: null });
    } catch {
      show([caption("No picture for this one")]);
      return;
    }
    const draw = (photos?: DeskPictures) =>
      show([caption(`How it looked in v${saved.version}`), drawDesk(saved, 232, 108, 2, photos)]);
    draw();
    try {
      const photos = await invoke<DeskPictures>("get_desk_pictures", { workspace: w.id, version: saved.version });
      if (photos.windows.length) draw(photos);
    } catch {
      // The drawing is there without them.
    }
  }, REST_MS);
}

/** Tell a screen reader which row is picked: the focus itself stays in the box. */
function announce() {
  if (shown.length) q.setAttribute("aria-activedescendant", `option-${index}`);
  else q.removeAttribute("aria-activedescendant");
  picture();
}

function mark() {
  [...list.children].forEach((el, i) => el.setAttribute("aria-selected", String(i === index)));
  announce();
  list.children[index]?.scrollIntoView({ block: "nearest" });
}

function filter() {
  const words = q.value.toLowerCase().split(/\s+/).filter(Boolean);
  shown = all.filter((w) => words.every((x) => w.name.toLowerCase().includes(x)));
  // Start on the first one you can switch *to* (not the one you're already in).
  const away = shown.findIndex((w) => switchable(w) && !w.isActive);
  index = Math.max(0, away >= 0 ? away : shown.findIndex(switchable));
  render();
}

function choose(w: Workspace | undefined) {
  if (switching || !w || !switchable(w)) return;
  switching = true;
  // A note for the workspace you're leaving, shown first when you come back.
  void invoke("quick_switch", { target: w.id, note: note.value.trim() || null }).catch(() => {
    switching = false;
  });
}

let hydratedByEvent = false;

function hydrate(workspaces: Workspace[]) {
  switching = false;
  applyTheme(readTheme());
  pictures = new Map();
  showing = undefined;
  q.value = "";
  all = workspaces.filter((w) => !w.isArchived);
  note.value = "";
  const here = all.find((w) => w.isActive);
  noteRow.hidden = !here;
  if (here) {
    noteLabel.textContent = `Note for “${here.name}” (optional)`;
    // Said outright: WebView2 can keep the name it worked out from the label the
    // last time, and a screen reader would then read out the wrong workspace.
    note.setAttribute("aria-label", noteLabel.textContent);
  }
  filter();
  q.focus();
}

async function open() {
  applyTheme(readTheme());
  q.value = "";
  try {
    const workspaces = await invoke<Workspace[]>("list_workspaces", { includeArchived: false });
    if (!hydratedByEvent) hydrate(workspaces);
  } catch {
    if (!hydratedByEvent) hydrate([]);
  }
}

q.addEventListener("input", filter);
window.addEventListener("keydown", (e) => {
  // Enter, Escape and the arrows belong to the input method while it is
  // composing (Japanese, Chinese, Korean): Enter there picks a character.
  if (e.isComposing) return;
  if (e.key === "Escape") void invoke("hide_switcher");
  else if (e.key === "ArrowDown") {
    e.preventDefault();
    index = Math.min(index + 1, shown.length - 1);
    mark();
  } else if (e.key === "ArrowUp") {
    e.preventDefault();
    index = Math.max(index - 1, 0);
    mark();
  } else if (e.key === "Enter") {
    e.preventDefault();
    choose(shown[index]);
  }
});

// Warm reopens receive pre-fetched workspaces before show; cold first load
// also fetches in case the initial event fired before the page finished loading.
void listen<Workspace[]>("switcher://open", ({ payload }) => {
  hydratedByEvent = true;
  hydrate(payload);
});
void open();

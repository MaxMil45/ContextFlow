// The card in the corner after a quick capture or a switch. Its own page with no framework: the
// window is created when a card is shown, so it has to load at once.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { watchTheme } from "./themeCore";

watchTheme();

type ToastMessage = { generation?: number; kind: "saving" | "saved" | "error"; title: string; note?: string | null; body: string };

const card = document.getElementById("toast")!;
const icon = document.getElementById("toast-icon")!;
const title = document.getElementById("toast-title")!;
const note = document.getElementById("toast-note")!;
const body = document.getElementById("toast-body")!;

let lastGeneration = 0;
let receivedEvent = false;

function render(m: ToastMessage, fromEvent: boolean) {
  const gen = m.generation ?? 0;
  if (fromEvent) {
    receivedEvent = true;
  } else if (receivedEvent && gen === 0) {
    return;
  }
  if (gen > 0 && gen < lastGeneration) return;
  if (gen > lastGeneration) lastGeneration = gen;
  card.className = `toast-${m.kind}`;
  icon.textContent = m.kind === "saved" ? "✓" : m.kind === "error" ? "!" : "";
  title.textContent = m.title;
  note.textContent = m.note ?? "";
  note.hidden = !m.note;
  body.textContent = m.body;
  body.hidden = !m.body;
  card.hidden = false;
}

// The window is created for a card and closed after it: the card it was opened
// for may already have been sent before this page loaded, so ask for it.
void invoke<ToastMessage | null>("current_toast").then((m) => m && render(m, false));
void listen<ToastMessage>("toast://show", ({ payload }) => render(payload, true));

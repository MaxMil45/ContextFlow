import { useSyncExternalStore } from "react";

export type ThemeMode = "system" | "light" | "dark";

export const THEME_STORAGE_KEY = "contextflow.theme";

const VALID_THEMES: ReadonlySet<string> = new Set<ThemeMode>(["system", "light", "dark"]);
const CYCLE: readonly ThemeMode[] = ["system", "light", "dark"];

const listeners = new Set<() => void>();
let fallbackTheme: ThemeMode = "system";
let storageWriteFailed = false;

/** Read the persisted theme preference, defaulting safely to "system". */
export function readTheme(): ThemeMode {
  if (storageWriteFailed) return fallbackTheme;
  try {
    const raw = window.localStorage.getItem(THEME_STORAGE_KEY);
    if (raw && VALID_THEMES.has(raw)) return raw as ThemeMode;
    return "system";
  } catch {
    return fallbackTheme;
  }
}

/** Apply `mode` to `<html data-theme>` without touching storage. */
export function applyTheme(mode: ThemeMode): void {
  const root = document.documentElement;
  if (mode === "light" || mode === "dark") {
    root.dataset.theme = mode;
  } else {
    delete root.dataset.theme;
  }
}

/** Persist and apply a new theme preference, notifying subscribed React trees. */
export function setTheme(mode: ThemeMode): void {
  const next: ThemeMode = VALID_THEMES.has(mode) ? mode : "system";
  fallbackTheme = next;
  try {
    if (next === "system") window.localStorage.removeItem(THEME_STORAGE_KEY);
    else window.localStorage.setItem(THEME_STORAGE_KEY, next);
    storageWriteFailed = false;
  } catch {
    // Still keep the UI and DOM in sync for the current session when storage is unavailable/full.
    storageWriteFailed = true;
  }
  applyTheme(next);
  listeners.forEach((l) => l());
}

/** Read stored preference and apply it immediately (safe to call before React mounts). */
export function initTheme(): ThemeMode {
  const mode = readTheme();
  applyTheme(mode);
  return mode;
}

export function nextTheme(current: ThemeMode): ThemeMode {
  const i = CYCLE.indexOf(current);
  return CYCLE[(i + 1) % CYCLE.length]!;
}

export function themeLabel(mode: ThemeMode): string {
  switch (mode) {
    case "light":
      return "Light";
    case "dark":
      return "Dark";
    default:
      return "System";
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  const onStorage = (e: StorageEvent) => {
    if (e.key === THEME_STORAGE_KEY || e.key === null) {
      storageWriteFailed = false;
      applyTheme(readTheme());
      listener();
    }
  };
  window.addEventListener("storage", onStorage);
  return () => {
    listeners.delete(listener);
    window.removeEventListener("storage", onStorage);
  };
}

/** Reactive hook for the active theme preference. */
export function useTheme(): [ThemeMode, (mode: ThemeMode) => void] {
  const mode = useSyncExternalStore<ThemeMode>(subscribe, readTheme, () => "system");
  return [mode, setTheme];
}

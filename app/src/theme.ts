import { getCurrentWindow } from "@tauri-apps/api/window";
import { useSyncExternalStore } from "react";

import {
  THEME_STORAGE_KEY,
  applyTheme,
  nextTheme,
  readTheme,
  resetStorageFailure,
  themeLabel,
  writeTheme,
  type ThemeMode,
} from "./themeCore";

export { THEME_STORAGE_KEY, applyTheme, nextTheme, readTheme, themeLabel, type ThemeMode };

const listeners = new Set<() => void>();

/** Keep the native Windows title bar in sync with explicit Light/Dark choices. */
function syncNativeTitleBar(mode: ThemeMode): void {
  if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) return;
  try {
    void getCurrentWindow()
      .setTheme(mode === "system" ? null : mode)
      .catch(() => {});
  } catch {
    // Running outside a live Tauri window (e.g. mock preview or unit tests).
  }
}

/** Persist and apply a new theme preference, notifying subscribed React trees. */
export function setTheme(mode: ThemeMode): void {
  const next = writeTheme(mode);
  syncNativeTitleBar(next);
  listeners.forEach((l) => l());
}

/** Read stored preference and apply it immediately (safe to call before React mounts). */
export function initTheme(): ThemeMode {
  const mode = readTheme();
  applyTheme(mode);
  syncNativeTitleBar(mode);
  return mode;
}

let storageBound = false;

function onStorage(e: StorageEvent): void {
  if (e.key === THEME_STORAGE_KEY || e.key === null) {
    resetStorageFailure();
    const next = readTheme();
    applyTheme(next);
    syncNativeTitleBar(next);
    listeners.forEach((l) => l());
  }
}

function subscribe(listener: () => void): () => void {
  if (!storageBound) {
    window.addEventListener("storage", onStorage);
    storageBound = true;
  }
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0 && storageBound) {
      window.removeEventListener("storage", onStorage);
      storageBound = false;
    }
  };
}

/** Reactive hook for the active theme preference. */
export function useTheme(): [ThemeMode, (mode: ThemeMode) => void] {
  const mode = useSyncExternalStore<ThemeMode>(subscribe, readTheme, () => "system");
  return [mode, setTheme];
}

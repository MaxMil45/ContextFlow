export type ThemeMode = "system" | "light" | "dark";

export const THEME_STORAGE_KEY = "contextflow.theme";

const VALID_THEMES: ReadonlySet<string> = new Set<ThemeMode>(["system", "light", "dark"]);
const CYCLE: readonly ThemeMode[] = ["system", "light", "dark"];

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

/** Persist a new theme preference, returning the validated mode. */
export function writeTheme(mode: ThemeMode): ThemeMode {
  const next: ThemeMode = VALID_THEMES.has(mode) ? mode : "system";
  fallbackTheme = next;
  try {
    if (next === "system") window.localStorage.removeItem(THEME_STORAGE_KEY);
    else window.localStorage.setItem(THEME_STORAGE_KEY, next);
    storageWriteFailed = false;
  } catch {
    // Keep the UI and DOM in sync for the current session when storage is unavailable/full.
    storageWriteFailed = true;
  }
  applyTheme(next);
  return next;
}

/** Reset the write-failure latch when storage changes from another window. */
export function resetStorageFailure(): void {
  storageWriteFailed = false;
}

/**
 * Apply the stored theme immediately and keep `<html data-theme>` in sync with
 * changes made in other ContextFlow windows (framework-free for lightweight overlays).
 */
export function watchTheme(onChange?: (mode: ThemeMode) => void): () => void {
  const initial = readTheme();
  applyTheme(initial);
  const onStorage = (e: StorageEvent) => {
    if (e.key === THEME_STORAGE_KEY || e.key === null) {
      resetStorageFailure();
      const next = readTheme();
      applyTheme(next);
      onChange?.(next);
    }
  };
  window.addEventListener("storage", onStorage);
  return () => window.removeEventListener("storage", onStorage);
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

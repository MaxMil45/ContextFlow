import type { CaptureStatus } from "./bindings/CaptureStatus";
import type { RestoreReport } from "./bindings/RestoreReport";
import type { RestoreStatus } from "./bindings/RestoreStatus";

const rtf = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });

/** "3 minutes ago", "yesterday", ... */
export function relativeTime(iso: string, now = Date.now()): string {
  const seconds = Math.round((new Date(iso).getTime() - now) / 1000);
  const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ["year", 31_536_000],
    ["month", 2_592_000],
    ["week", 604_800],
    ["day", 86_400],
    ["hour", 3_600],
    ["minute", 60],
  ];
  for (const [unit, size] of units) {
    if (Math.abs(seconds) >= size) return rtf.format(Math.round(seconds / size), unit);
  }
  return rtf.format(seconds, "second");
}

export function absoluteTime(iso: string): string {
  return new Date(iso).toLocaleString();
}

export const restoreStatusLabel: Record<RestoreStatus, string> = {
  success: "Restored",
  partial_success: "Partly restored",
  failed: "Failed",
  skipped: "Skipped",
  requires_user_intervention: "Needs you",
};

export const restoreStatusTone: Record<RestoreStatus, Tone> = {
  success: "ok",
  partial_success: "warn",
  failed: "bad",
  skipped: "muted",
  requires_user_intervention: "warn",
};

export const captureStatusTone: Record<CaptureStatus, Tone> = {
  complete: "ok",
  partial: "warn",
  failed: "bad",
};

export type Tone = "ok" | "warn" | "bad" | "muted";

export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}

/** "v1, v2 and v5", with runs of three or more as "v1–v97". Oldest first. */
export function versionList(versions: number[]): string {
  const sorted = [...versions].sort((a, b) => a - b);
  const parts: string[] = [];
  for (let i = 0; i < sorted.length; ) {
    let end = i;
    while (sorted[end + 1] === sorted[i]! + (end + 1 - i)) end++;
    if (end - i >= 2) parts.push(`v${sorted[i]}–v${sorted[end]}`);
    else for (let j = i; j <= end; j++) parts.push(`v${sorted[j]}`);
    i = end + 1;
  }
  const last = parts.pop() ?? "";
  return parts.length ? `${parts.join(", ")} and ${last}` : last;
}

/** "412 MB", "1.3 GB". */
export function formatBytes(bytes: number): string {
  const mb = bytes / (1024 * 1024);
  if (mb >= 1024) return `${(mb / 1024).toFixed(1)} GB`;
  return `${Math.round(mb)} MB`;
}

/** CPU share in percent: "0.4%", "12%". */
export function formatCpu(percent: number): string {
  return percent < 10 ? `${percent.toFixed(1)}%` : `${Math.round(percent)}%`;
}

const APP_NAMES: Record<string, string> = {
  chrome: "Google Chrome",
  msedge: "Microsoft Edge",
  firefox: "Firefox",
  brave: "Brave",
  code: "VS Code",
  "code - insiders": "VS Code Insiders",
  cursor: "Cursor",
  windsurf: "Windsurf",
  sublime_text: "Sublime Text",
  "notepad++": "Notepad++",
  devenv: "Visual Studio",
  idea: "IntelliJ IDEA",
  pycharm: "PyCharm",
  webstorm: "WebStorm",
  windowsterminal: "Windows Terminal",
  wt: "Windows Terminal",
  powershell: "PowerShell",
  pwsh: "PowerShell",
  cmd: "Command Prompt",
  explorer: "File Explorer",
  discord: "Discord",
  slack: "Slack",
  teams: "Microsoft Teams",
  "ms-teams": "Microsoft Teams",
  spotify: "Spotify",
  notion: "Notion",
  obsidian: "Obsidian",
  winword: "Word",
  excel: "Excel",
  powerpnt: "PowerPoint",
  onenote: "OneNote",
  outlook: "Outlook",
  notepad: "Notepad",
  claude: "Claude",
  steam: "Steam",
  figma: "Figma",
  postman: "Postman",
  docker: "Docker Desktop",
  "github desktop": "GitHub Desktop",
  obs: "OBS",
  mspaint: "Paint",
  charmap: "Character Map",
};

/** A readable program name for an executable's id ("windowsterminal" -> "Windows Terminal"). */
export function friendlyAppName(applicationId: string): string {
  // Many programs end the name of their 64-bit file in "64": obs64, idea64.
  const id = applicationId.toLowerCase().replace(/(?<=[a-z]{2})[-_.]?64$/, "");
  const known = APP_NAMES[id];
  if (known) return known;
  // Store apps are saved as "Family!App": show the app part.
  const base = id.includes("!") ? id.split("!").pop()! : id;
  const words = base.replace(/[-_.]+/g, " ").trim();
  return words.replace(/\b\w/g, (c) => c.toUpperCase());
}

/** "6.2 s" or "1 min 12 s" for a restore or switch. */
export function formatDuration(ms: number): string {
  // Rounded first, so 59.96 s is "1 min 0 s" and never "60.0 s", and 119.9 s
  // is "2 min 0 s" and never "1 min 60 s".
  const tenths = Math.round(ms / 100);
  if (tenths < 600) return `${(tenths / 10).toFixed(1)} s`;
  const s = Math.round(ms / 1000);
  return `${Math.floor(s / 60)} min ${s % 60} s`;
}

/** How many things in a report went wrong (the same count the switcher's card gives). */
export function needsAttention(report: RestoreReport): number {
  const steps = report.steps.filter((s) => s.status !== "success" && s.status !== "skipped").length;
  const cleanups = report.cleanups
    .flatMap((c) => c.results)
    .filter((r) => r.outcome === "still_running" || r.outcome === "failed").length;
  const commands = report.commands.filter((c) => !c.ok).length;
  return steps + cleanups + commands + (report.autoSaveProblem ? 1 : 0);
}

/** What to say once a workspace has been put aside. */
export const parkedText = (name: string) => `Parked “${name}”. Resume brings you back.`;

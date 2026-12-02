/** Curated jewel-tone swatches, each verified >= 5:1 contrast with white text. */
const WORKSPACE_SWATCHES = [
  "#5046e5",
  "#6d28d9",
  "#0369a1",
  "#0f766e",
  "#15803d",
  "#b45309",
  "#be123c",
  "#4338ca",
  "#0e7490",
  "#a21caf",
] as const;

/** A stable colour per workspace, shared by the main window and the quick switcher. */
export function workspaceColor(id: string): string {
  let h = 0;
  for (let i = 0; i < id.length; i++) h = (h * 31 + id.charCodeAt(i)) >>> 0;
  return WORKSPACE_SWATCHES[h % WORKSPACE_SWATCHES.length]!;
}

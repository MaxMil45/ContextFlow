/** Muted swatches, told apart by hue, each verified >= 5:1 contrast with white text. */
const WORKSPACE_SWATCHES = [
  "#4a55a2",
  "#6b5296",
  "#2f6690",
  "#2f6f6a",
  "#3d7050",
  "#8f5b2b",
  "#a04358",
  "#44608a",
  "#336b7d",
  "#85497f",
] as const;

/** A stable colour per workspace, shared by the main window and the quick switcher. */
export function workspaceColor(id: string): string {
  let h = 0;
  for (let i = 0; i < id.length; i++) h = (h * 31 + id.charCodeAt(i)) >>> 0;
  return WORKSPACE_SWATCHES[h % WORKSPACE_SWATCHES.length]!;
}

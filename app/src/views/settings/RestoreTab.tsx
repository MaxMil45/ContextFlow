import { NumberField, Toggle } from "../../components/settingsControls";
import type { Settings } from "../../ipc/client";

export function RestoreTab({
  draft,
  set,
}: {
  draft: Settings;
  set: (patch: (s: Settings) => Settings) => void;
}) {
  return (
    <section className="card">
      <h3>Restore</h3>
      <Toggle
        checked={draft.app.minimizeOnSwitch}
        onChange={(v) => set((s) => ({ ...s, app: { ...s.app, minimizeOnSwitch: v } }))}
        hint="When you switch, the windows of the workspace you leave go down to the taskbar, and come back when you switch back. Nothing is closed. Always-on and excluded programs, and windows that aren't clearly part of that workspace, stay where they are."
      >
        Minimize the workspace I leave
      </Toggle>
      <Toggle
        checked={draft.app.matchDisplaySetup}
        onChange={(v) => set((s) => ({ ...s, app: { ...s.app, matchDisplaySetup: v } }))}
        hint="Capture a workspace once docked and once on the laptop screen: each restore uses the layout made for the screens connected now. A pinned version always wins."
      >
        Use the layout saved for the screens I have now
      </Toggle>
      <Toggle
        checked={draft.app.restoreLayoutOnDisplayChange}
        onChange={(v) => set((s) => ({ ...s, app: { ...s.app, restoreLayoutOnDisplayChange: v } }))}
        hint="When you dock, undock or wake from sleep and your screens settle into a setup the active workspace already has a layout for, put its open windows back without launching or closing anything."
      >
        Put windows back when screens change
      </Toggle>
      <NumberField
        label="Longest a whole restore may take"
        value={draft.timeouts.restoreOverallSecs}
        min={10}
        max={1800}
        suffix="seconds"
        onChange={(v) => set((s) => ({ ...s, timeouts: { ...s.timeouts, restoreOverallSecs: v ?? 120 } }))}
      />
      <NumberField
        label="Longest a Git command may take"
        value={draft.timeouts.gitMs}
        min={100}
        max={600000}
        suffix="milliseconds"
        onChange={(v) => set((s) => ({ ...s, timeouts: { ...s.timeouts, gitMs: v ?? 10000 } }))}
      />
    </section>
  );
}

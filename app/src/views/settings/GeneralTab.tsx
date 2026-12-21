import { Monitor, Moon, Sun, type LucideIcon } from "lucide-react";

import type { HotkeyStatusDto } from "../../bindings/HotkeyStatusDto";
import { HotkeyField, Toggle } from "../../components/settingsControls";
import { Notice } from "../../components/ui";
import type { Settings } from "../../ipc/client";
import type { ThemeMode } from "../../theme";

const THEME_OPTIONS: Array<{ value: ThemeMode; label: string; icon: LucideIcon }> = [
  { value: "system", label: "System", icon: Monitor },
  { value: "light", label: "Light", icon: Sun },
  { value: "dark", label: "Dark", icon: Moon },
];

export function GeneralTab({
  draft,
  set,
  theme,
  setTheme,
  hotkeys,
}: {
  draft: Settings;
  set: (patch: (s: Settings) => Settings) => void;
  theme: ThemeMode;
  setTheme: (mode: ThemeMode) => void;
  hotkeys: HotkeyStatusDto | undefined;
}) {
  return (
    <>
      <section className="card">
        <h3>Appearance</h3>
        <div className="field number-field">
          <span>
            <span className="field-label block">Theme</span>
            <span className="muted small">
              Applies immediately to this window. System follows your Windows colour mode.
            </span>
          </span>
          <div className="theme-segment" role="radiogroup" aria-label="Theme">
            {THEME_OPTIONS.map(({ value, label, icon: Icon }) => (
              <label key={value} className={`theme-option${theme === value ? " selected" : ""}`}>
                <input
                  type="radio"
                  name="app-theme"
                  value={value}
                  checked={theme === value}
                  onChange={() => setTheme(value)}
                />
                <Icon size={14} aria-hidden />
                <span>{label}</span>
              </label>
            ))}
          </div>
        </div>
      </section>

      <section className="card">
        <h3>General</h3>
        <Toggle
          checked={draft.app.notifications}
          onChange={(v) => set((s) => ({ ...s, app: { ...s.app, notifications: v } }))}
          hint="A Windows notification when a restore finishes, needs attention or fails."
        >
          Notifications
        </Toggle>
        <Toggle
          checked={draft.app.closeToTray}
          onChange={(v) => set((s) => ({ ...s, app: { ...s.app, closeToTray: v } }))}
          hint="Closing the window keeps ContextFlow in the tray, ready for Capture and Restore."
        >
          Keep running in the tray when the window is closed
        </Toggle>
        <Toggle
          checked={draft.app.startWithWindows}
          onChange={(v) => set((s) => ({ ...s, app: { ...s.app, startWithWindows: v } }))}
          hint="Starts hidden in the tray when you sign in to Windows."
        >
          Start with Windows
        </Toggle>
      </section>

      <section className="card">
        <h3>Workspace switcher</h3>
        <p className="muted small">
          Press this from anywhere to open a small picker. Choose a workspace and ContextFlow saves where you
          are, puts it away, and brings the other one back.
        </p>
        <HotkeyField
          value={draft.app.switcherHotkey}
          label="Switcher shortcut"
          reset="Ctrl+Alt+W"
          onChange={(v) => set((s) => ({ ...s, app: { ...s.app, switcherHotkey: v } }))}
        />
        {hotkeys?.switcher && <Notice tone="warn">{hotkeys.switcher}</Notice>}
        <Toggle
          checked={draft.app.autoSaveOnSwitch}
          onChange={(v) => set((s) => ({ ...s, app: { ...s.app, autoSaveOnSwitch: v } }))}
          hint="Saves a new version of the workspace you're leaving, so coming back finds it as you left it. It is skipped if none of its programs are open, so an emptied desktop never overwrites it."
        >
          Save the workspace I'm leaving
        </Toggle>
        <Toggle
          checked={draft.app.offerResume}
          onChange={(v) => set((s) => ({ ...s, app: { ...s.app, offerResume: v } }))}
          hint="If Windows restarts or ContextFlow closes without Quit, it offers to bring back the workspace you were in."
        >
          Offer to pick up where I left off after a restart
        </Toggle>
        <label className="field number-field">
          <span>
            <span className="field-label block">Save the workspace I'm in while I work</span>
            <span className="muted small">
              A quiet checkpoint, so a restart or crash loses little. Skipped when nothing changed.
            </span>
          </span>
          <select
            value={draft.app.checkpointMinutes}
            onChange={(e) => set((s) => ({ ...s, app: { ...s.app, checkpointMinutes: Number(e.target.value) } }))}
          >
            {/* config.toml allows any number up to 240: list that one too, or
                the box would read "Never". */}
            {[...new Set([0, 10, 20, 30, 60, draft.app.checkpointMinutes])].sort((a, b) => a - b).map((m) => (
              <option key={m} value={m}>
                {m === 0 ? "Never" : `Every ${m} minutes`}
              </option>
            ))}
          </select>
        </label>
      </section>

      <section className="card">
        <h3>Quick capture</h3>
        <p className="muted small">
          Press this from anywhere to save the workspace you're in, without opening ContextFlow. A small
          card appears in the corner of the screen and confirms what was saved. With no active workspace
          it saves into the one you used last.
        </p>
        <HotkeyField
          value={draft.app.captureHotkey}
          onChange={(v) => set((s) => ({ ...s, app: { ...s.app, captureHotkey: v } }))}
        />
        {hotkeys?.capture && <Notice tone="warn">{hotkeys.capture}</Notice>}
        <p className="muted small">
          If another program already uses the combination, saving will say so and keep your old one.
        </p>
      </section>
    </>
  );
}

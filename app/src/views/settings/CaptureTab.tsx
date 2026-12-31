import { ListEditor, NumberField, Toggle } from "../../components/settingsControls";
import { Badge, ErrorBanner, Notice, Spinner } from "../../components/ui";
import { plural } from "../../format";
import { PICTURES_PRIVATE_BROWSING, PICTURES_WHY } from "../../pictures";
import { useCommand } from "../../hooks";
import { api, toCommandError, type CommandError, type Settings } from "../../ipc/client";

export type SettingsAction = <T>(
  name: string,
  run: () => Promise<T>,
  message: (r: NonNullable<T>) => string,
  /** Whether what it did needs looking at, so it is not shown as a success. */
  warn?: (r: NonNullable<T>) => boolean,
) => Promise<void>;

export function CaptureTab({
  draft,
  saved,
  set,
  busy,
  action,
  onError,
}: {
  draft: Settings;
  saved: Settings;
  set: (patch: (s: Settings) => Settings) => void;
  busy: string | undefined;
  action: SettingsAction;
  onError: (e: CommandError) => void;
}) {
  const browser = useCommand(() => api.getBrowserStatus(), []);
  const b = draft.browser;

  return (
    <>
      <section className="card">
        <h3>What gets captured</h3>
        <Toggle
          checked={draft.capture.includeWindows}
          onChange={(v) => set((s) => ({ ...s, capture: { ...s.capture, includeWindows: v } }))}
          hint="Programs, their windows and where they are on your monitors."
        >
          Windows and layout
        </Toggle>
        <Toggle
          checked={draft.capture.officeDocuments}
          onChange={(v) => set((s) => ({ ...s, capture: { ...s.capture, officeDocuments: v } }))}
          hint="Reopen Word, Excel and PowerPoint documents by matching window titles against Office's recent-documents list (read-only). Unsaved, missing, cloud-only, Protected View or ambiguous files are skipped."
        >
          Microsoft Office documents (Word, Excel, PowerPoint)
        </Toggle>
        <Toggle
          checked={draft.capture.windowPictures}
          onChange={(v) => set((s) => ({ ...s, capture: { ...s.capture, windowPictures: v } }))}
          hint={`${PICTURES_WHY} Programs and titles in the lists below never get one. ${PICTURES_PRIVATE_BROWSING}`}
        >
          Pictures of the saved windows
        </Toggle>
        {saved.capture.windowPictures && !draft.capture.windowPictures && (
          <Notice tone="warn">Saving this change deletes every picture taken so far. This can't be undone.</Notice>
        )}
        <ListEditor
          label="Never capture these programs"
          hint="Program names, like discord. Their windows are left out of every snapshot."
          values={draft.capture.excludedProcesses}
          placeholder="discord"
          onChange={(v) => set((s) => ({ ...s, capture: { ...s.capture, excludedProcesses: v } }))}
        />
        <ListEditor
          label="Skip windows whose title contains"
          hint="Not case-sensitive. Edge puts “InPrivate” in the title of its private windows; Chrome puts nothing there."
          values={draft.capture.excludedTitlePatterns}
          placeholder="InPrivate"
          onChange={(v) => set((s) => ({ ...s, capture: { ...s.capture, excludedTitlePatterns: v } }))}
        />
        <ListEditor
          label="Keep these window titles private"
          hint="Matching windows are saved with the title “(hidden)”. Matching browser tabs and their addresses are omitted, so they won’t reopen. Matching ignores case."
          values={draft.capture.hiddenTitlePatterns}
          placeholder="Bank"
          onChange={(v) => set((s) => ({ ...s, capture: { ...s.capture, hiddenTitlePatterns: v } }))}
        />
        <ListEditor
          label="Always-on apps"
          hint="Apps you use everywhere, like music or chat. They're never saved into a workspace, so switching never moves them, and Focus rules never close them."
          values={draft.capture.alwaysOn}
          placeholder="spotify"
          onChange={(v) => set((s) => ({ ...s, capture: { ...s.capture, alwaysOn: v } }))}
        />
      </section>

      <section className="card">
        <h3>Browser tabs</h3>
        <Toggle
          checked={b.captureTabs}
          onChange={(v) => set((s) => ({ ...s, browser: { ...s.browser, captureTabs: v } }))}
          hint="Save and reopen the tabs of Chrome and Edge. Needs the ContextFlow browser extension."
        >
          Save and reopen browser tabs
        </Toggle>
        <ListEditor
          label="Never save tabs whose address contains"
          hint="Not case-sensitive, e.g. mybank.com or token="
          values={b.excludedUrlPatterns}
          placeholder="mybank.com"
          onChange={(v) => set((s) => ({ ...s, browser: { ...s.browser, excludedUrlPatterns: v } }))}
        />
        <NumberField
          label="Most tabs reopened per window"
          value={b.maxTabsPerWindow}
          min={1}
          max={200}
          onChange={(v) => set((s) => ({ ...s, browser: { ...s.browser, maxTabsPerWindow: v ?? 50 } }))}
        />

        <h4>Browser extension</h4>
        {browser.data ? (
          <>
            <ul className="status-list">
              {browser.data.browsers.map((x) => (
                <li key={x.name}>
                  <strong>{x.name}</strong>{" "}
                  <Badge tone={x.registered ? "ok" : "muted"}>{x.registered ? "set up" : "not set up"}</Badge>{" "}
                  <Badge tone={x.connected ? "ok" : "muted"}>
                    {x.connected ? `connected · ${plural(x.tabs, "tab")}` : "extension not connected"}
                  </Badge>
                </li>
              ))}
            </ul>
            <div className="actions left">
              <button
                disabled={busy === "browser"}
                onClick={() =>
                  action("browser", api.installBrowserIntegration, () => "Browser integration set up.").then(() =>
                    browser.reload(),
                  )
                }
              >
                {browser.data.manifestPresent ? "Repair setup" : "Set up Chrome and Edge"}
              </button>
              <button onClick={() => api.openFolder("extension").catch((e) => onError(toCommandError(e)))}>
                Open extension folder
              </button>
              <button
                className="danger"
                disabled={!browser.data.manifestPresent || busy === "browser"}
                onClick={() =>
                  action("browser", api.removeBrowserIntegration, () => "Browser integration removed.").then(() =>
                    browser.reload(),
                  )
                }
              >
                Remove
              </button>
              <button onClick={browser.reload}>Refresh</button>
            </div>
            <ol className="muted small steps-help">
              <li>Click “Set up Chrome and Edge”.</li>
              <li>In Chrome open chrome://extensions (Edge: edge://extensions) and turn on Developer mode.</li>
              <li>Click “Load unpacked” and choose the extension folder (use the button above).</li>
            </ol>
            <p className="muted small">
              The extension sees each tab's address and title only. It cannot read cookies, history, passwords
              or page content, and it ignores private windows.
            </p>
          </>
        ) : browser.error ? (
          <ErrorBanner error={browser.error} />
        ) : (
          <Spinner />
        )}
      </section>
    </>
  );
}

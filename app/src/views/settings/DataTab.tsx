import { NumberField, Toggle } from "../../components/settingsControls";
import { plural } from "../../format";
import {
  api,
  toCommandError,
  type AppInfo,
  type CommandError,
  type RetentionResult,
  type Settings,
  type VerifyResult,
} from "../../ipc/client";
import type { SettingsAction } from "./CaptureTab";

export function DataTab({
  draft,
  set,
  info,
  dirty,
  busy,
  verify,
  setVerify,
  setRetention,
  setDataDialog,
  clearNotice,
  action,
  onError,
}: {
  draft: Settings;
  set: (patch: (s: Settings) => Settings) => void;
  info: AppInfo | undefined;
  dirty: boolean;
  busy: string | undefined;
  verify: VerifyResult | undefined;
  setVerify: (v: VerifyResult) => void;
  setRetention: (r: RetentionResult) => void;
  setDataDialog: (d: "export" | "import" | "restore") => void;
  clearNotice: () => void;
  action: SettingsAction;
  onError: (e: CommandError) => void;
}) {
  return (
    <>
      <section className="card">
        <h3>Keeping history</h3>
        <p className="muted small">
          Old snapshots are deleted only when they break <em>every</em> rule you set. The newest snapshot, a
          pinned one and the newest layout for each display setup are always kept.
        </p>
        <NumberField
          label="Keep at least the newest"
          value={draft.retention.keepLast}
          min={1}
          optional
          suffix="snapshots"
          onChange={(v) => set((s) => ({ ...s, retention: { ...s.retention, keepLast: v } }))}
        />
        <NumberField
          label="Keep everything younger than"
          value={draft.retention.maxAgeDays}
          min={1}
          optional
          suffix="days"
          onChange={(v) => set((s) => ({ ...s, retention: { ...s.retention, maxAgeDays: v } }))}
        />
        <Toggle
          checked={draft.retention.autoPrune}
          onChange={(v) => set((s) => ({ ...s, retention: { ...s.retention, autoPrune: v } }))}
          hint="Applies the rules after every capture. Needs at least one rule above."
        >
          Clean up automatically
        </Toggle>
        <div className="actions left">
          <button
            disabled={dirty || busy === "retention"}
            title={dirty ? "Save your changes first" : undefined}
            onClick={() =>
              action("retention", api.previewRetention, (r) => {
                setRetention(r);
                return "";
              }).then(() => clearNotice())
            }
          >
            Review what would be deleted…
          </button>
        </div>
      </section>

      <section className="card">
        <h3>Your data</h3>
        {info && (
          <dl className="paths">
            <dt>Database</dt>
            <dd className="mono">{info.databasePath}</dd>
            <dt>Settings file</dt>
            <dd className="mono">{info.configPath}</dd>
            <dt>Logs</dt>
            <dd className="mono">{info.logsPath}</dd>
          </dl>
        )}
        <div className="actions left">
          <button onClick={() => api.openFolder("data").catch((e) => onError(toCommandError(e)))}>Open data folder</button>
          <button onClick={() => api.openFolder("logs").catch((e) => onError(toCommandError(e)))}>Open logs</button>
        </div>
        <div className="actions left">
          <button
            disabled={busy === "backup"}
            onClick={() => action("backup", api.backupNow, (r) => `${r.message} ${r.path}`)}
          >
            Back up now…
          </button>
          <button onClick={() => setDataDialog("restore")}>Restore a backup…</button>
          <button
            disabled={busy === "verify"}
            onClick={() =>
              action("verify", api.verifyData, (r) => {
                setVerify(r);
                return r.ok
                  ? `All good: ${plural(r.snapshotsChecked, "snapshot")} checked.`
                  : "Problems were found; see below.";
              })
            }
          >
            Check data integrity
          </button>
          <button onClick={() => setDataDialog("export")}>Export all workspaces…</button>
          <button onClick={() => setDataDialog("import")}>Import workspaces…</button>
        </div>
        {verify && !verify.ok && (
          <div className="banner banner-bad">
            <div>
              {verify.databaseProblems.map((p) => (
                <div key={p}>{p}</div>
              ))}
              {verify.failures.map((f) => (
                <div key={`${f.workspace}-${f.version}`}>
                  “{f.workspace}” v{f.version} no longer matches its saved fingerprint. It is reported, not
                  repaired: restore from a backup or an export.
                </div>
              ))}
            </div>
          </div>
        )}
      </section>
    </>
  );
}

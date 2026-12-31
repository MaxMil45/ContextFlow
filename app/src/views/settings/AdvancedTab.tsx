import type { HealthCheck } from "../../bindings/HealthCheck";
import { plural } from "../../format";
import { api, toCommandError, type AppInfo, type CommandError, type Settings } from "../../ipc/client";
import type { SettingsAction } from "./CaptureTab";

export function AdvancedTab({
  draft,
  set,
  info,
  busy,
  health,
  setHealth,
  action,
  onError,
}: {
  draft: Settings;
  set: (patch: (s: Settings) => Settings) => void;
  info: AppInfo | undefined;
  busy: string | undefined;
  health: HealthCheck[] | undefined;
  setHealth: (h: HealthCheck[]) => void;
  action: SettingsAction;
  onError: (e: CommandError) => void;
}) {
  return (
    <>
      <section className="card">
        <h3>Health check</h3>
        <p className="muted small">
          Looks for the things that most often stop ContextFlow working: the database, backups, the browser
          extension, shortcuts and more. Nothing is sent anywhere.
        </p>
        {health && (
          <ul className="health-list">
            {health.map((c) => (
              <li key={c.name} className={`health-${c.status}`}>
                <span className="health-dot" role="img" aria-label={c.status} />
                <span>
                  <strong>{c.name}</strong> <span className="muted">{c.message}</span>
                </span>
              </li>
            ))}
          </ul>
        )}
        <div className="actions left">
          <button
            disabled={busy === "health"}
            onClick={() =>
              action(
                "health",
                api.healthCheck,
                (r) => {
                  setHealth(r);
                  const issues = r.filter((c) => c.status !== "ok").length;
                  return issues ? `${plural(issues, "thing")} to look at.` : "Everything looks fine.";
                },
                (r) => r.some((c) => c.status !== "ok"),
              )
            }
          >
            {busy === "health" ? "Checking…" : health ? "Check again" : "Run health check"}
          </button>
          <button
            disabled={busy === "diagnostics"}
            onClick={() => action("diagnostics", api.saveDiagnostics, (r) => `${r.message} ${r.path}`)}
          >
            Save diagnostics report…
          </button>
        </div>
      </section>

      <section className="card">
        <h3>About ContextFlow</h3>
        <dl className="paths">
          <dt>Version</dt>
          <dd>{info?.version ?? "…"}</dd>
          <dt>Settings file</dt>
          <dd className="mono">{info?.configPath ?? "…"}</dd>
          <dt>Database</dt>
          <dd className="mono">{info?.databasePath ?? "…"}</dd>
          <dt>Logs</dt>
          <dd className="mono">{info?.logsPath ?? "…"}</dd>
        </dl>
        <p className="muted small">
          Local-first: your workspaces, snapshots and notes never leave this computer. Licensed MIT OR
          Apache-2.0.
        </p>
        <div className="actions left">
          <button onClick={() => api.openFolder("logs").catch((e) => onError(toCommandError(e)))}>Open logs</button>
        </div>
      </section>

      <section className="card">
        <h3>Logging</h3>
        <label className="field number-field">
          <span className="field-label">Detail level</span>
          <select value={draft.logLevel} onChange={(e) => set((s) => ({ ...s, logLevel: e.target.value }))}>
            {["error", "warn", "info", "debug", "trace"].map((l) => (
              <option key={l}>{l}</option>
            ))}
          </select>
        </label>
        <p className="muted small">
          Logs never contain window titles, full addresses or your notes. Changing this takes effect the next
          time ContextFlow starts.
        </p>
      </section>
    </>
  );
}

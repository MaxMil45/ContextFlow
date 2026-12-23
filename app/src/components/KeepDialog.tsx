import { useState } from "react";

import { friendlyAppName, plural } from "../format";
import { api, toCommandError, type CommandError, type RemovedOutcome, type SnapshotDetail } from "../ipc/client";
import type { RemovalDto } from "../bindings/RemovalDto";
import { Modal } from "./dialogs";
import { AppIcon, ErrorBanner } from "./ui";

/**
 * "Choose what to keep": every app, browser tab, folder and repository of one
 * version as a checklist. Whatever is unticked is taken out, and saved as a new
 * version; the version you start from is kept.
 */
export function KeepDialog({
  workspace,
  label,
  snapshot: shown,
  onSaved,
  onClose,
}: {
  workspace: string;
  label: string;
  snapshot: SnapshotDetail;
  onSaved: (done: RemovedOutcome) => void;
  onClose: () => void;
}) {
  // The version the dialog opened with: a save made meanwhile (quick capture,
  // a checkpoint) must not move the ticks onto other tabs and windows.
  const [snapshot] = useState(shown);
  // What is unticked, as keys; nothing is unticked to begin with.
  const [off, setOff] = useState<Set<string>>(new Set());
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<CommandError>();

  const toggle = (key: string) =>
    setOff((prev) => {
      const next = new Set(prev);
      if (!next.delete(key)) next.add(key);
      return next;
    });

  const removals: RemovalDto[] = [];
  for (const a of snapshot.applications) {
    if (off.has(`app:${a.applicationId}`)) {
      removals.push({ kind: "app", applicationId: a.applicationId });
      continue;
    }
    for (const t of a.tabs) {
      if (off.has(`tab:${a.applicationId}:${t.window}:${t.tab}`))
        removals.push({ kind: "tab", applicationId: a.applicationId, window: t.window, tab: t.tab });
    }
    for (const f of a.folders) {
      if (off.has(`folder:${a.applicationId}:${f.window}`))
        removals.push({ kind: "folder", applicationId: a.applicationId, window: f.window });
    }
  }
  for (const r of snapshot.repositories) {
    if (off.has(`repo:${r.path}`)) removals.push({ kind: "repo", path: r.path });
  }

  async function save() {
    setSaving(true);
    setError(undefined);
    try {
      onSaved(await api.removeFromWorkspace(workspace, snapshot.version, removals));
      onClose();
    } catch (e) {
      setError(toCommandError(e));
      setSaving(false);
    }
  }

  const box = (key: string, text: string, className?: string) => (
    <label className="check">
      <input type="checkbox" checked={!off.has(key)} onChange={() => toggle(key)} disabled={saving} />
      <span className={className}>{text}</span>
    </label>
  );

  return (
    <Modal title={`Choose what to keep in “${label}”`} onClose={onClose} busy={saving}>
      <p className="muted small">
        Untick what no longer belongs in this workspace. Saving makes a new version without it; version{" "}
        {snapshot.version} is kept. An app you untick is also left out of the layouts saved with other screens.
      </p>
      <div className="review-list">
        {snapshot.applications.map((a) => {
          const gone = off.has(`app:${a.applicationId}`);
          return (
            <div className="review-item" key={a.applicationId}>
              <label className="check">
                <input
                  type="checkbox"
                  checked={!gone}
                  onChange={() => toggle(`app:${a.applicationId}`)}
                  disabled={saving}
                />
                <AppIcon applicationId={a.applicationId} />
                <span title={a.applicationId}>{friendlyAppName(a.applicationId)}</span>
                <span className="muted small">{plural(a.windowCount, "window")}</span>
              </label>
              {!gone && (a.tabs.length > 0 || a.folders.length > 0) && (
                <details className="review-titles">
                  <summary className="muted small">
                    {[
                      a.tabs.length > 0 && plural(a.tabs.length, "tab"),
                      a.folders.length > 0 && plural(a.folders.length, "folder"),
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </summary>
                  <ul>
                    {a.folders.map((f) => (
                      <li key={`f${f.window}`} className="small">
                        {box(`folder:${a.applicationId}:${f.window}`, [f.path ?? f.name, ...f.more].join(" · "), "mono")}
                      </li>
                    ))}
                    {a.tabs.map((t) => (
                      <li key={`t${t.window}:${t.tab}`} className="small">
                        {box(`tab:${a.applicationId}:${t.window}:${t.tab}`, t.title || t.url)}
                      </li>
                    ))}
                  </ul>
                </details>
              )}
            </div>
          );
        })}
        {snapshot.repositories.length > 0 && <h4>Git repositories</h4>}
        {snapshot.repositories.map((r) => (
          <div className="review-item" key={r.path}>
            {box(`repo:${r.path}`, r.path, "mono")}
          </div>
        ))}
      </div>
      {error && <ErrorBanner error={error} />}
      <div className="modal-actions">
        <button onClick={onClose} disabled={saving}>
          Cancel
        </button>
        <button className="primary" onClick={save} disabled={saving || removals.length === 0}>
          {saving ? "Saving…" : removals.length === 0 ? "Save new version" : `Save without ${removals.length}`}
        </button>
      </div>
    </Modal>
  );
}

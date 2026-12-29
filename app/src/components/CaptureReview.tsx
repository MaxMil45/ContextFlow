import { useEffect, useState } from "react";

import { friendlyAppName, plural } from "../format";
import {
  api,
  toCommandError,
  type CaptureDiscovery,
  type CaptureReport,
  type CommandError,
  type DiscoveredApp,
} from "../ipc/client";
import { Modal } from "./dialogs";
import { AppIcon, ErrorBanner, Spinner } from "./ui";

/**
 * Capture review: shows everything a capture would save right now (programs,
 * windows, tabs, folders, repositories) as a checklist, so you choose what
 * goes into the snapshot. Add a note, then save.
 */
export function CaptureReview({
  workspace,
  label,
  youAreIn,
  onSaved,
  onClose,
}: {
  workspace: string;
  /** The workspace name, for the title. */
  label: string;
  /** Set for a first save made while in another workspace: what is open is that one's. */
  youAreIn?: string;
  onSaved: (report: CaptureReport) => void;
  onClose: () => void;
}) {
  const [found, setFound] = useState<CaptureDiscovery>();
  const [loadError, setLoadError] = useState<CommandError>();
  const [apps, setApps] = useState<Set<string>>(new Set());
  const [repos, setRepos] = useState<Set<string>>(new Set());
  /** Windows of other workspaces ticked to be saved here too. */
  const [others, setOthers] = useState<Set<string>>(new Set());
  /** Windows unticked on their own, of programs that have several. */
  const [without, setWithout] = useState<Set<string>>(new Set());
  const [note, setNote] = useState("");
  const [unminimize, setUnminimize] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<CommandError>();

  useEffect(() => {
    api
      .discoverCapture(workspace)
      .then((d) => {
        setFound(d);
        setApps(new Set(d.apps.map((a) => a.applicationId)));
        setRepos(new Set(d.repositories.map((r) => r.path)));
      })
      .catch((e) => setLoadError(toCommandError(e)));
  }, [workspace]);

  const toggle = (set: Set<string>, setter: (s: Set<string>) => void, key: string) => {
    const next = new Set(set);
    if (!next.delete(key)) next.add(key);
    setter(next);
  };

  /** The program's own box: all of its windows, or none. */
  const toggleApp = (a: DiscoveredApp) => {
    toggle(apps, setApps, a.applicationId);
    setWithout(new Set([...without].filter((key) => !a.windows.some((w) => w.key === key))));
  };

  /** One window. The program goes with its last window, and comes back with its first. */
  const toggleWindow = (a: DiscoveredApp, key: string) => {
    const ticked = new Set(apps.has(a.applicationId) ? a.windows.map((w) => w.key).filter((k) => !without.has(k)) : []);
    if (!ticked.delete(key)) ticked.add(key);
    const nextApps = new Set(apps);
    const nextWithout = new Set(without);
    if (ticked.size > 0) nextApps.add(a.applicationId);
    else nextApps.delete(a.applicationId);
    for (const w of a.windows) {
      if (ticked.size > 0 && !ticked.has(w.key)) nextWithout.add(w.key);
      else nextWithout.delete(w.key);
    }
    setApps(nextApps);
    setWithout(nextWithout);
  };

  async function save() {
    setSaving(true);
    setError(undefined);
    try {
      const report = await api.capture({
        workspace,
        note: note.trim() || undefined,
        unminimize,
        only: [...apps],
        repos: [...repos],
        includeWindows: [...others],
        withoutWindows: [
          ...without,
          // Of the programs left out too, or the next automatic save would take them back.
          ...found!.apps.filter((a) => !apps.has(a.applicationId)).flatMap((a) => a.windows.map((w) => w.key)),
        ],
      });
      onSaved(report);
      onClose();
    } catch (e) {
      setError(toCommandError(e));
      setSaving(false);
    }
  }

  const nothing = apps.size === 0 && repos.size === 0 && others.size === 0;

  return (
    <Modal title={`Capture “${label}”`} onClose={onClose} busy={saving}>
      {loadError && <ErrorBanner error={loadError} />}
      {!found && !loadError && <Spinner label="Looking at what's open…" />}
      {found && (
        <>
          <p className="muted small">
            Tick what should go into this snapshot. Anything unticked is left out and won't be restored.
          </p>
          {youAreIn && found.apps.length > 0 && (
            <div className="banner banner-warn">
              <span>
                You are in “{youAreIn}” now, so these may be its windows. Untick what doesn't belong in “{label}”. If
                nothing here does, cancel, open what you need, then press Capture.
              </span>
            </div>
          )}
          <div className="review-list">
            {found.apps.length === 0 && (
              <p className="muted">
                {found.otherWindows.length > 0
                  ? "The windows open now belong to other workspaces."
                  : "No windows were found to save."}
              </p>
            )}
            {found.apps.map((a) => (
              <div className="review-item" key={a.applicationId}>
                <label className="check">
                  <input
                    type="checkbox"
                    checked={apps.has(a.applicationId)}
                    ref={(box) => {
                      if (box) box.indeterminate = apps.has(a.applicationId) && a.windows.some((w) => without.has(w.key));
                    }}
                    onChange={() => toggleApp(a)}
                    disabled={saving}
                  />
                  <AppIcon applicationId={a.applicationId} />
                  <span title={a.applicationId}>{friendlyAppName(a.applicationId)}</span>
                  <span className="muted small">
                    {[
                      plural(a.windowCount, "window"),
                      a.tabCount > 0 && plural(a.tabCount, "tab"),
                      a.folderCount > 0 && plural(a.folderCount, "folder"),
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </span>
                </label>
                {a.windows.length > 0 && (
                  <details className="review-titles">
                    <summary className="muted small">{a.windows.length > 1 ? "Choose windows" : "Windows"}</summary>
                    <ul>
                      {a.windows.map((w) => (
                        <li key={w.key} className="small">
                          {a.windows.length > 1 ? (
                            <label className="check">
                              <input
                                type="checkbox"
                                checked={apps.has(a.applicationId) && !without.has(w.key)}
                                onChange={() => toggleWindow(a, w.key)}
                                disabled={saving}
                              />
                              <span>{w.title || <em>(no title)</em>}</span>
                            </label>
                          ) : (
                            w.title || <em>(no title)</em>
                          )}
                        </li>
                      ))}
                    </ul>
                  </details>
                )}
              </div>
            ))}
            {found.otherWindows.length > 0 && (
              <>
                <h4>From other workspaces</h4>
                <p className="muted small">Still open from another workspace. Tick one to save it here too.</p>
              </>
            )}
            {found.otherWindows.map((w) => (
              <div className="review-item" key={w.key}>
                <label className="check">
                  <input
                    type="checkbox"
                    checked={others.has(w.key)}
                    onChange={() => toggle(others, setOthers, w.key)}
                    disabled={saving}
                  />
                  <AppIcon applicationId={w.applicationId} />
                  <span title={w.applicationId}>{w.title || friendlyAppName(w.applicationId)}</span>
                  <span className="muted small">belongs to “{w.workspace}”</span>
                </label>
              </div>
            ))}
            {found.repositories.length > 0 && <h4>Git repositories</h4>}
            {found.repositories.map((r) => (
              <div className="review-item" key={r.path}>
                <label className="check">
                  <input
                    type="checkbox"
                    checked={repos.has(r.path)}
                    onChange={() => toggle(repos, setRepos, r.path)}
                    disabled={saving}
                  />
                  <span className="mono">{r.path}</span>
                  <span className="muted small">
                    {r.branch ?? "detached"} · {r.staged} staged, {r.modified} modified, {r.untracked}{" "}
                    untracked
                  </span>
                </label>
              </div>
            ))}
          </div>
          <p className="muted small">
            {plural(found.monitorCount, "monitor")} will be remembered so windows return to the right screen.
            {found.excludedWindows > 0 && ` ${plural(found.excludedWindows, "window")} left out by your settings.`}
          </p>
          {found.warnings.map((w) => (
            <div className="banner banner-warn" key={w}>
              {w}
            </div>
          ))}
          <input
            className="wide"
            value={note}
            onChange={(e) => setNote(e.target.value)}
            placeholder="What are you working on? (saved with the snapshot)"
            aria-label="Progress note"
            disabled={saving}
          />
          {found.minimizedWindows > 0 && (
            <label className="check">
              <input
                type="checkbox"
                checked={unminimize}
                onChange={(e) => setUnminimize(e.target.checked)}
                disabled={saving}
              />
              Save minimized windows as normal ({found.minimizedWindows} minimized)
            </label>
          )}
        </>
      )}
      {error && <ErrorBanner error={error} />}
      <div className="modal-actions">
        <button onClick={onClose} disabled={saving}>
          Cancel
        </button>
        <button className="primary" onClick={save} disabled={saving || !found || nothing}>
          {saving ? "Saving…" : "Save snapshot"}
        </button>
      </div>
    </Modal>
  );
}

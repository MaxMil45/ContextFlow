import { useEffect, useRef, useState } from "react";

import { CleanupResults, PlanItemStatus, PlanSummary } from "../components/CleanupSection";
import { Badge, ErrorBanner, Notice, Spinner } from "../components/ui";
import { Clock, GitBranch } from "lucide-react";
import { formatDuration, friendlyAppName, relativeTime, restoreStatusLabel, restoreStatusTone } from "../format";
import { api, toCommandError, type CleanupPlan, type CommandError, type CommandRun, type RestoreReport } from "../ipc/client";

type Props = {
  workspace: string;
  /** The workspace name, for the title. */
  label: string;
  version?: number;
  dryRun: boolean;
  /** "switch" saves the workspace you're in first, then restores this one. */
  mode?: "restore" | "switch";
  /** A report that already exists (a switch from the switcher): show it, run nothing. */
  initialReport?: RestoreReport;
  /** A note for the workspace being left (a park, or the switcher). */
  leaveNote?: string;
  /** The workspace that must still be active when the switch starts (Park and switch). */
  expectedFrom?: string;
  /** Restore only these programs (a retry). */
  only?: string[];
  /** From a preview: go ahead and restore for real. */
  /** Start for real, with the version the preview showed. */
  onStart?: (version: number) => void;
  /** Restore again just the programs that failed. */
  /** Try these programs again, from the version that just ran. */
  onRetry?: (ids: string[], version: number) => void;
  onClose: () => void;
  onFinished: () => void;
};

/**
 * Runs one restore: live progress lines from `restore://progress`, a Cancel
 * button while it runs, then the per-application report.
 */
export function RestorePanel({ workspace, label, version, dryRun, mode = "restore", initialReport, leaveNote, expectedFrom, only, onStart, onRetry, onClose, onFinished }: Props) {
  const [lines, setLines] = useState<string[]>([]);
  const [report, setReport] = useState<RestoreReport | undefined>(initialReport);
  const [error, setError] = useState<CommandError>();
  const [cancelling, setCancelling] = useState(false);
  const [cleanupPlan, setCleanupPlan] = useState<CleanupPlan>();
  const started = useRef(false);

  // Subscribe to progress events independently of the one-shot restore launch
  // so React StrictMode double-effects and early unmounts never leak listeners.
  useEffect(() => {
    if (initialReport) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    api
      .onRestoreProgress((p) => {
        if (!disposed && p.workspace === workspace) setLines((l) => [...l, p.message]);
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [workspace, initialReport]);

  useEffect(() => {
    // StrictMode runs effects twice in development; start the restore once.
    if (started.current || initialReport) return;
    started.current = true;

    (async () => {
      try {
        const request = { workspace, version, dryRun, only, leaveNote, expectedFrom };
        setReport(await (mode === "switch" && !dryRun && !only ? api.switchWorkspace(request) : api.restore(request)));
      } catch (e) {
        setError(toCommandError(e));
      } finally {
        onFinished();
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // A preview also shows what the cleanup would close: the same rules, for the
  // same version, that the restore itself runs (once the preview knows it).
  const [cleanupError, setCleanupError] = useState<CommandError>();
  const previewedVersion = dryRun ? report?.version : undefined;
  useEffect(() => {
    if (previewedVersion === undefined || only) return;
    api
      .previewSwitchCleanup(workspace, previewedVersion)
      .then(setCleanupPlan)
      .catch((e) => setCleanupError(toCommandError(e)));
  }, [previewedVersion, workspace, only]);

  // Start waits for the cleanup preview, so it is never started unseen.
  const cleanupPending = previewedVersion !== undefined && !only && !cleanupPlan && !cleanupError;
  const running = !report && !error;
  // Programs worth trying again: they failed or only partly opened.
  const retryable =
    !dryRun && report
      ? report.steps
          .filter((s) => s.status === "failed" || s.status === "partial_success")
          .map((s) => s.applicationId)
      : [];

  return (
    <section className="card restore-panel" aria-live="polite">
      <header className="card-header">
        <h3>
          {dryRun
            ? "Restore preview"
            : running
              ? only
                ? "Retrying"
                : mode === "switch"
                  ? "Switching to"
                  : "Restoring"
              : mode === "switch"
                ? "Switch finished"
                : "Restore finished"}{" "}
          · {label}
          {report && ` v${report.version}`}
        </h3>
        {running ? (
          <button
            className="danger"
            disabled={cancelling || dryRun}
            onClick={async () => {
              setCancelling(true);
              await api.cancelRestore().catch(() => {});
            }}
          >
            {cancelling ? "Cancelling…" : "Cancel"}
          </button>
        ) : (
          <button onClick={onClose}>Close</button>
        )}
      </header>

      {report && !dryRun && !report.cancelled && <WelcomeBack report={report} />}

      {running && (
        <div className="progress">
          <Spinner label={lines.at(-1) ?? "Starting…"} />
          {lines.length > 1 && (
            <ol className="log">
              {lines.map((l, i) => (
                <li key={i} className={i === lines.length - 1 ? "current" : undefined}>
                  {l}
                </li>
              ))}
            </ol>
          )}
        </div>
      )}

      {error && <ErrorBanner error={error} />}

      {dryRun && cleanupError && (
        <Notice tone="warn">Couldn't work out what the cleanup would close: {cleanupError.message}</Notice>
      )}
      {dryRun && cleanupPlan && cleanupPlan.items.length > 0 && (
        <div className="cleanup-results">
          <div className="muted small">Programs that would be closed while the workspace comes back</div>
          <ul className="cleanup-confirm">
            {cleanupPlan.items.map((i) => (
              <li key={i.process}>
                <span className="mono">{i.displayName}</span> · <PlanItemStatus item={i} />
              </li>
            ))}
          </ul>
          <p className="small">
            <PlanSummary plan={cleanupPlan} />
          </p>
        </div>
      )}

      {report?.cleanups.map((c) => <CleanupResults key={c.phase} report={c} />)}
      {report && report.commands.length > 0 && <CommandResults runs={report.commands} />}

      {report && (
        <>
          <p className="summary">
            {dryRun ? (
              <>
                <Badge tone="muted">Preview</Badge>
                <span className="muted"> Nothing was started or moved.</span>
              </>
            ) : (
              <>
                <Badge tone={restoreStatusTone[report.overall]}>{restoreStatusLabel[report.overall]}</Badge>
                <span className="muted num"> Ready in {formatDuration(report.durationMs)}</span>
                {report.layoutNote && <span className="muted"> · {report.layoutNote}</span>}
              </>
            )}
            {report.cancelled && <span className="muted"> Cancelled: apps not yet started were skipped.</span>}
          </p>
          {report.steps.length === 0 ? (
            <p className="muted">Nothing to restore: no applications in this snapshot.</p>
          ) : (
            <table className="steps">
              <tbody>
                {report.steps.map((s) => (
                  <tr key={s.applicationId}>
                    <td>
                      <StepBadge step={s} />
                    </td>
                    <td title={s.applicationId}>{friendlyAppName(s.applicationId)}</td>
                    <td>{s.message}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {dryRun && onStart && report && (
            <div className="actions left">
              <button className="primary" onClick={() => onStart(report.version)} disabled={cleanupPending}>
                Start restore
              </button>
              {cleanupPending && <Spinner label="Checking what the cleanup would close…" />}
            </div>
          )}
          {retryable.length > 0 && onRetry && (
            <div className="actions left">
              <button className="primary" onClick={() => onRetry(retryable, report!.version)}>
                Retry {retryable.length === 1 ? friendlyAppName(retryable[0]!) : `${retryable.length} programs`}
              </button>
              <span className="muted small">Only the programs that didn't come back are restored again.</span>
            </div>
          )}
        </>
      )}
    </section>
  );
}

/** The moment you come back: what you were doing, and what happened to the workspace you left. */
function WelcomeBack({ report }: { report: RestoreReport }) {
  const repo = report.repositories[0];
  const dirty = repo ? repo.staged + repo.modified + repo.untracked : 0;
  return (
    <>
      <section className="resume-card" aria-label="Where you left off">
        <span className="eyebrow">Welcome back · where you left off</span>
        <p className="resume-note">
          {report.note ?? "No note was saved with this version."}
        </p>
        <div className="resume-meta">
          <span>
            <Clock size={13} aria-hidden /> Saved {relativeTime(report.savedAt)}
          </span>
          {repo && (
            <span>
              <GitBranch size={13} aria-hidden /> {repo.branch ?? "detached"}
              {dirty > 0 ? ` · ${dirty} changed ${dirty === 1 ? "file" : "files"}` : " · clean"}
            </span>
          )}
        </div>
      </section>
      {/* Said only when something was saved, or should have been and couldn't be.
          A workspace that is set not to save, hasn't changed, or has nothing open
          is not worth a message every time. */}
      {report.switchedFrom && report.autoSavedVersion !== null && (
        <Notice tone="ok">Saved “{report.switchedFrom}” as v{report.autoSavedVersion} before switching.</Notice>
      )}
      {report.switchedFrom && report.autoSavedVersion === null && report.autoSaveProblem && (
        <Notice tone="warn">
          Couldn't save “{report.switchedFrom}” when leaving it. {report.autoSaveNote ?? ""}
        </Notice>
      )}
    </>
  );
}

/** Start and stop commands that ran during a switch. */
export function CommandResults({ runs }: { runs: CommandRun[] }) {
  return (
    <div className="cleanup-results">
      <div className="muted small">Commands</div>
      <ul className="cleanup-confirm">
        {runs.map((r, i) => (
          <li key={i}>
            <Badge tone={r.ok ? "ok" : "bad"}>{r.phase === "start" ? "Started" : "Stopped"}</Badge>{" "}
            <code>{r.command}</code> <span className="muted">· {r.workspace} · {r.message}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** A step's result. In a preview every app is "skipped" (nothing was done),
 * which reads like a problem, so say what would happen instead. Real
 * problems found by a preview (a missing program, say) keep their own label. */
function StepBadge({ step }: { step: RestoreReport["steps"][number] }) {
  if (step.code === "DRY_RUN") {
    const running = step.message.startsWith("already running");
    return <Badge tone="muted">{running ? "Running" : "Will start"}</Badge>;
  }
  if (step.code === "OTHER_DESKTOP") {
    return <Badge tone="accent">Other desktop</Badge>;
  }
  return <Badge tone={restoreStatusTone[step.status]}>{restoreStatusLabel[step.status]}</Badge>;
}

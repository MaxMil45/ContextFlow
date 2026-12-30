import { useEffect, useState } from "react";

import { CleanupResults, PlanItemStatus, PlanSummary } from "../components/CleanupSection";
import { Badge, ErrorBanner, Notice, Spinner } from "../components/ui";
import { Clock, GitBranch } from "lucide-react";
import { formatDuration, friendlyAppName, relativeTime, restoreStatusLabel, restoreStatusTone } from "../format";
import { api, toCommandError, type CleanupPlan, type CommandError, type CommandRun, type RestoreReport } from "../ipc/client";
import { isRunning, type Restore } from "../restores";

type Props = {
  workspace: string;
  /** The workspace name, for the title. */
  label: string;
  restore: Restore;
  onCancel: () => void;
  /** Stop waiting for missing windows, keeping what is in place. */
  onFinish: () => void;
  /** From a preview: go ahead and restore for real, with the version it showed. */
  onStart?: (version: number) => void;
  /** Try the programs that failed again, from the version that just ran. */
  onRetry?: (ids: string[], version: number) => void;
  onClose: () => void;
};

/**
 * Shows one restore (run by `useRestores`): its progress lines and a Cancel
 * button while it runs, then the per-application report.
 */
export function RestorePanel({ workspace, label, restore, onCancel, onFinish, onStart, onRetry, onClose }: Props) {
  const { dryRun, mode, only, lines, report, error, cancelling, waiting, finishing } = restore;
  const [cleanupPlan, setCleanupPlan] = useState<CleanupPlan>();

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
  const running = isRunning(restore);
  // Programs worth trying again: they failed or only partly opened.
  const retryable =
    !dryRun && report
      ? report.steps
          .filter((s) => s.status === "failed" || s.status === "partial_success")
          .map((s) => s.applicationId)
      : [];
  const failedCount = report && !dryRun ? report.steps.filter((s) => s.status === "failed").length : 0;
  const partialCount = report && !dryRun ? report.steps.filter((s) => s.status === "partial_success").length : 0;
  const skippedCount = report && !dryRun ? report.steps.filter((s) => s.status === "skipped").length : 0;
  const stepNote = [
    failedCount > 0 ? `${failedCount} failed` : "",
    partialCount > 0 ? `${partialCount} partial` : "",
    skippedCount > 0 ? `${skippedCount} skipped` : "",
  ]
    .filter(Boolean)
    .join(", ");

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
          <button className="danger" disabled={cancelling || dryRun} onClick={onCancel}>
            {cancelling ? "Cancelling…" : "Cancel"}
          </button>
        ) : (
          <button onClick={onClose}>Close</button>
        )}
      </header>

      {report && !dryRun && !report.cancelled && <WelcomeBack report={report} />}

      {running && waiting.length > 0 && !cancelling && (
        <div className="waiting">
          <div id="waiting-for">
            <strong>Still waiting for:</strong>
            <ul>
              {waiting.map((w) => (
                <li key={w.applicationId}>
                  {w.windows} <span className="muted">({friendlyAppName(w.applicationId)})</span>
                </li>
              ))}
            </ul>
            <p className="muted small">Everything else is in place. Finishing keeps it there and opens nothing more.</p>
          </div>
          <button className="primary" aria-describedby="waiting-for" disabled={finishing} onClick={onFinish}>
            {finishing ? "Finishing…" : waiting.length === 1 ? "Finish without it" : "Finish without them"}
          </button>
        </div>
      )}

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
                {stepNote && <span className="muted"> · {stepNote}</span>}
                {report.layoutNote && <span className="muted"> · {report.layoutNote}</span>}
              </>
            )}
            {report.cancelled && <span className="muted"> Cancelled before it finished.</span>}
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
  if (step.code === "DESKTOP_SCAN_FAILED" && step.status === "success") {
    return <Badge tone="accent">Check for duplicates</Badge>;
  }
  if (step.code === "OTHER_DESKTOP") {
    return <Badge tone="accent">Other desktop</Badge>;
  }
  return <Badge tone={restoreStatusTone[step.status]}>{restoreStatusLabel[step.status]}</Badge>;
}

import { GitCompareArrows, History, Pin, PinOff, Trash2 } from "lucide-react";

import { Badge, Empty, ErrorBanner, SkeletonList, SkeletonText } from "../components/ui";
import {
  absoluteTime,
  captureStatusTone,
  friendlyAppName,
  plural,
  relativeTime,
  restoreStatusLabel,
  restoreStatusTone,
} from "../format";
import { useCommand, type AsyncState } from "../hooks";
import { api, type SnapshotDetail, type SnapshotEntry, type WorkspaceSummary } from "../ipc/client";
import { AppList, statusLabel } from "./WorkspaceOverview";

export function WorkspaceHistoryTab({
  workspace,
  history,
  snapshot,
  version,
  restoreKey,
  onSelectVersion,
  onDeleteOld,
  onCompare,
  onPin,
  onDeleteVersion,
}: {
  workspace: WorkspaceSummary;
  history: AsyncState<SnapshotEntry[]>;
  snapshot: AsyncState<SnapshotDetail | undefined>;
  version: number | undefined;
  restoreKey: number | undefined;
  onSelectVersion: (version: number) => void;
  onDeleteOld: () => void;
  onCompare: (from: number, to?: number) => void;
  onPin: () => void;
  onDeleteVersion: (version: number) => void;
}) {
  return (
    <div className="columns">
      <section className="card">
        <header className="card-header">
          <h3>Saved versions</h3>
          {(history.data?.length ?? 0) > 1 && (
            <button
              className="ghost small"
              data-tip="Clear out old versions. Shows first which ones go and which stay."
              onClick={onDeleteOld}
            >
              Delete older…
            </button>
          )}
        </header>
        {history.error && <ErrorBanner error={history.error} />}
        {history.loading && !history.data && <SkeletonList rows={3} />}
        {history.data?.length === 0 && <p className="muted">No snapshots yet. Capture one from Overview.</p>}
        <ol className="timeline">
          {history.data?.map((s, i) => (
            <HistoryRow
              key={s.version}
              entry={s}
              active={s.version === version}
              pinned={s.version === workspace.pinnedVersion}
              older={history.data?.[i + 1]?.version}
              onSelect={() => onSelectVersion(s.version)}
              onCompare={(from) => onCompare(from, s.version)}
            />
          ))}
        </ol>
      </section>
      <section className="card grow">
        {snapshot.error && <ErrorBanner error={snapshot.error} />}
        {snapshot.loading && !snapshot.data && <SkeletonText lines={5} />}
        {!snapshot.loading && !snapshot.data && !snapshot.error && (
          <Empty icon={History} title="No versions yet">
            Each capture, and each switch away from this workspace, adds a version here.
          </Empty>
        )}
        {snapshot.data && (
          <VersionDetails
            snapshot={snapshot.data}
            pinned={snapshot.data.version === workspace.pinnedVersion}
            trusted={workspace.isTrusted}
            onPin={onPin}
            onDelete={() => onDeleteVersion(snapshot.data!.version)}
            onCompareNow={() => onCompare(snapshot.data!.version)}
          />
        )}
      </section>
      <RecentRestores workspace={workspace.id} refreshKey={restoreKey} />
    </div>
  );
}

function HistoryRow({
  entry,
  active,
  pinned,
  older,
  onSelect,
  onCompare,
}: {
  entry: SnapshotEntry;
  active: boolean;
  pinned: boolean;
  older: number | undefined;
  onSelect: () => void;
  onCompare: (from: number) => void;
}) {
  return (
    <li className="timeline-row">
      <button
        className={`timeline-item${active ? " active" : ""}`}
        onClick={onSelect}
        title={`Version ${entry.version} · ${absoluteTime(entry.createdAt)} · ${entry.shortHash}`}
      >
        <span
          className={`status-dot ${captureStatusTone[entry.captureStatus]}`}
          role="img"
          aria-label={statusLabel[entry.captureStatus]}
        />
        <span className="timeline-main">
          <span className="timeline-when">{relativeTime(entry.createdAt)}</span>
          <span className="timeline-sub">
            Version {entry.version}
            {entry.captureStatus !== "complete" && ` · ${statusLabel[entry.captureStatus].toLowerCase()}`}
          </span>
        </span>
        {entry.setAside ? (
          <span className="tag" title="Much of the workspace was closed when this was saved, so it is only kept here">
            Set aside
          </span>
        ) : (
          entry.auto && <span className="tag">Auto</span>
        )}
        {pinned && <Pin size={13} aria-label="Pinned" className="pin-mark" />}
      </button>
      {older !== undefined && (
        <button
          className="ghost icon"
          aria-label={`Compare v${entry.version} with v${older}`}
          data-tip={`What changed since v${older}?`}
          onClick={() => onCompare(older)}
        >
          <GitCompareArrows size={15} />
        </button>
      )}
    </li>
  );
}

function VersionDetails({
  snapshot,
  pinned,
  trusted,
  onPin,
  onDelete,
  onCompareNow,
}: {
  snapshot: SnapshotDetail;
  pinned: boolean;
  trusted: boolean;
  onPin: () => void;
  onDelete: () => void;
  onCompareNow: () => void;
}) {
  const windows = snapshot.applications.reduce((n, a) => n + a.windowCount, 0);
  return (
    <>
      <header className="card-header">
        <h3 className="nowrap">
          Version {snapshot.version}
          <Badge tone={captureStatusTone[snapshot.captureStatus]}>{statusLabel[snapshot.captureStatus]}</Badge>
        </h3>
        <div className="actions">
          <button
            className="ghost"
            onClick={onCompareNow}
            disabled={!trusted}
            data-tip={
              trusted
                ? "What changed on your screen since this was saved?"
                : "Approve this imported workspace before comparing with your live screen"
            }
          >
            <GitCompareArrows size={15} aria-hidden /> Compare with now
          </button>
          <button
            className="ghost"
            onClick={onPin}
            data-tip={pinned ? "Restore the newest save again" : "Always restore this version, even after new saves"}
          >
            {pinned ? <PinOff size={15} aria-hidden /> : <Pin size={15} aria-hidden />} {pinned ? "Unpin" : "Pin"}
          </button>
          <button
            className="ghost danger"
            onClick={onDelete}
            disabled={pinned}
            data-tip={pinned ? "Unpin it before deleting it" : "Permanently delete this version"}
          >
            <Trash2 size={15} aria-hidden /> Delete
          </button>
        </div>
      </header>
      <p className="muted">
        Saved {absoluteTime(snapshot.createdAt)} · {plural(snapshot.applications.length, "app")},{" "}
        {plural(windows, "window")}, {plural(snapshot.monitorCount, "monitor")}
      </p>
      {snapshot.notes.length > 0 && <p className="gap-top">“{snapshot.notes.at(-1)}”</p>}
      <AppList applications={snapshot.applications} className="gap-top" />
    </>
  );
}

/** The last few restores of this workspace and what went wrong in them. */
function RecentRestores({ workspace, refreshKey }: { workspace: string; refreshKey?: number }) {
  const runs = useCommand(() => api.listRestoreRuns(workspace), [workspace, refreshKey]);
  return (
    <section className="card span-2">
      <header className="card-header">
        <h3>Recent restores</h3>
      </header>
      {runs.error && <ErrorBanner error={runs.error} />}
      {runs.loading && !runs.data && <SkeletonList rows={2} />}
      {runs.data?.length === 0 && <p className="muted">This workspace hasn't been restored yet.</p>}
      <ul className="app-list">
        {runs.data?.map((r) => (
          <li className="app-row run-row" key={r.startedAt}>
            <Badge tone={restoreStatusTone[r.overall]}>{restoreStatusLabel[r.overall]}</Badge>
            <span className="app-name" title={absoluteTime(r.startedAt)}>
              {relativeTime(r.startedAt)} · v{r.version}
            </span>
            <span className="muted small">
              {r.problems.length === 0
                ? plural(r.steps, "program")
                : r.problems
                    .map((p) => `${friendlyAppName(p.applicationId)}${p.message ? `: ${p.message}` : ""}`)
                    .join(" · ")}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

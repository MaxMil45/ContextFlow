import { useState } from "react";

import { CompareDialog } from "../components/CompareDialog";
import { ConfirmDialog, DeleteWorkspaceDialog, EditWorkspaceDialog, TrustDialog } from "../components/dialogs";
import { PlanItemStatus, PlanSummary } from "../components/CleanupSection";
import { ExportDialog } from "../components/ExportDialogs";
import { KeepDialog } from "../components/KeepDialog";
import { Notice, SkeletonText, useToast } from "../components/ui";
import { friendlyAppName } from "../format";
import { useCommand } from "../hooks";
import {
  api,
  type CleanupReport,
  type CleanupTarget,
  type CommandError,
  type LeaveReport,
  type SnapshotDetail,
  type SnapshotEntry,
  type WorkspaceSummary,
} from "../ipc/client";

export type WorkspaceDialog =
  | "rename"
  | "delete"
  | "approve"
  | "replaceIcon"
  | "leave"
  | "park"
  | "export"
  | "deleteOld"
  | { deleteVersion: number }
  | { removeApp: { id: string; version: number } }
  | "keep"
  | { compare: { from: number; to?: number } };

export function WorkspaceDialogs({
  dialog,
  workspace,
  snapshot,
  history,
  others,
  onClose,
  onChanged,
  onGone,
  onRefresh,
  onReloadHistory,
  onClearSelectedVersion,
  onSwitchTo,
  onLeaveReport,
  onReplaceShortcut,
}: {
  dialog: WorkspaceDialog | undefined;
  workspace: WorkspaceSummary;
  snapshot: SnapshotDetail | undefined;
  history: SnapshotEntry[] | undefined;
  others: WorkspaceSummary[];
  onClose: () => void;
  onChanged: () => void;
  onGone: () => void;
  onRefresh: () => void;
  onReloadHistory: () => void;
  onClearSelectedVersion: () => void;
  onSwitchTo: (workspaceId: string, note?: string, expectedFrom?: string) => void;
  onLeaveReport: (report: CleanupReport | null) => void;
  onReplaceShortcut: () => Promise<void>;
}) {
  const toast = useToast();
  const { id, name } = workspace;

  if (!dialog) return null;

  return (
    <>
      {dialog === "rename" && (
        <EditWorkspaceDialog
          workspace={workspace}
          onSaved={(u) => {
            if (u.iconError) {
              toast.show(`Saved, but the desktop icon kept its old name: ${u.iconError}`, { tone: "bad", ms: 8000 });
            }
            onChanged();
          }}
          onClose={onClose}
        />
      )}
      {dialog === "leave" && (
        <LeaveDialog
          workspace={id}
          name={name}
          onLeft={(r) => {
            if (r.savedVersion !== null) toast.show(`Saved “${name}” as v${r.savedVersion} and left it`);
            else if (r.saveProblem) {
              toast.show(`Couldn't save “${name}”, so it wasn't left. ${r.saveNote ?? ""}`, { tone: "bad", ms: 8000 });
            } else toast.show(`Left “${name}”`);
            const failed = r.commands.filter((c) => !c.ok);
            if (failed.length) {
              toast.show(`A stop command didn't work: ${failed[0]!.command} (${failed[0]!.message})`, {
                tone: "bad",
                ms: 9000,
              });
            }
            onLeaveReport(r.cleanup);
            onReloadHistory();
            onChanged();
          }}
          onClose={onClose}
        />
      )}
      {dialog === "export" && (
        <ExportDialog
          workspaces={[id]}
          title={`Export “${name}”`}
          onDone={(r) => toast.show(`${r.message} ${r.path}`, { ms: 8000 })}
          onClose={onClose}
        />
      )}
      {dialog === "park" && (
        <ParkDialog
          workspace={id}
          name={name}
          others={others}
          onParked={(target, note) => {
            toast.show(`Parked “${name}”. Resume brings you back.`);
            onChanged();
            onSwitchTo(target, note, id);
          }}
          onLeave={async (note, confirmed) => {
            const r = await api.leaveWorkspace(note, id, confirmed);
            if (!r.saveProblem && r.workspace) toast.show(`Parked “${name}”. Resume brings you back.`);
            if (r.saveProblem) {
              toast.show(`Couldn't save “${name}”, so it wasn't left. ${r.saveNote ?? ""}`, {
                tone: "bad",
                ms: 8000,
              });
            }
            const failed = r.commands.filter((c) => !c.ok);
            if (failed.length) {
              toast.show(`A stop command didn't work: ${failed[0]!.command} (${failed[0]!.message})`, {
                tone: "bad",
                ms: 9000,
              });
            }
            onLeaveReport(r.cleanup);
            onReloadHistory();
            onChanged();
          }}
          onClose={onClose}
        />
      )}
      {dialog === "approve" && <TrustDialog workspace={id} name={name} onApproved={onChanged} onClose={onClose} />}
      {dialog === "delete" && (
        <DeleteWorkspaceDialog
          workspace={id}
          name={name}
          snapshotCount={history?.length ?? 0}
          onDeleted={(outcome) => {
            if (outcome.shortcutError) {
              toast.show(`Deleted, but its desktop icon could not be removed: ${outcome.shortcutError}`, {
                tone: "bad",
                ms: 8000,
              });
            } else {
              toast.show(`Deleted “${name}”`);
            }
            onGone();
          }}
          onClose={onClose}
        />
      )}
      {dialog === "replaceIcon" && (
        <ConfirmDialog
          title="Replace the desktop icon?"
          confirmLabel="Replace"
          action={onReplaceShortcut}
          onClose={onClose}
        >
          <p>
            A desktop icon for <strong>{name}</strong> already exists. Replacing it keeps the same name and points it at
            this workspace.
          </p>
        </ConfirmDialog>
      )}
      {typeof dialog === "object" && "compare" in dialog && (
        <CompareDialog workspace={id} from={dialog.compare.from} to={dialog.compare.to} onClose={onClose} />
      )}
      {dialog === "deleteOld" && (
        <ConfirmDialog
          title="Delete older versions?"
          confirmLabel="Delete older versions"
          danger
          action={async () => {
            const deleted = await api.deleteOldSnapshots(id);
            onClearSelectedVersion();
            onRefresh();
            toast.show(
              deleted.length ? `Deleted ${deleted.length} older version(s) of “${name}”` : "Nothing older to delete",
            );
          }}
          onClose={onClose}
        >
          <p>
            This permanently deletes every saved version of <strong>{name}</strong> except the newest
            {workspace.pinnedVersion ? ` and the pinned version (v${workspace.pinnedVersion})` : ""}. Version numbers are
            not reused. Use it to clear out test saves.
          </p>
        </ConfirmDialog>
      )}
      {dialog === "keep" && snapshot && (
        <KeepDialog
          workspace={id}
          label={name}
          snapshot={snapshot}
          onSaved={(done) => {
            onClearSelectedVersion();
            onRefresh();
            toast.show(`Saved version ${done.version} of “${name}”: ${done.note}`);
          }}
          onClose={onClose}
        />
      )}
      {typeof dialog === "object" && "removeApp" in dialog && (
        <ConfirmDialog
          title={`Remove ${friendlyAppName(dialog.removeApp.id)}?`}
          confirmLabel="Remove and save"
          action={async () => {
            const done = await api.removeFromWorkspace(id, dialog.removeApp.version, [
              { kind: "app", applicationId: dialog.removeApp.id },
            ]);
            onClearSelectedVersion();
            onRefresh();
            toast.show(`Saved version ${done.version} of “${name}” without ${friendlyAppName(dialog.removeApp.id)}`);
          }}
          onClose={onClose}
        >
          <p>
            Saves version {history?.[0] ? history[0].version + 1 : dialog.removeApp.version + 1} of{" "}
            <strong>{name}</strong> without {friendlyAppName(dialog.removeApp.id)}, its windows and its saved tabs or
            folders. Version {dialog.removeApp.version} is kept, and you can go back to it from History.
          </p>
        </ConfirmDialog>
      )}
      {typeof dialog === "object" && "deleteVersion" in dialog && (
        <ConfirmDialog
          title={`Delete version ${dialog.deleteVersion}?`}
          confirmLabel="Delete version"
          danger
          action={async () => {
            await api.deleteSnapshot(id, dialog.deleteVersion);
            onClearSelectedVersion();
            onRefresh();
          }}
          onClose={onClose}
        >
          <p>
            This permanently deletes version {dialog.deleteVersion} of <strong>{name}</strong>. Other versions are kept,
            and the number is not reused.
          </p>
        </ConfirmDialog>
      )}
    </>
  );
}

/** Nothing unlisted is closed, so a failed preview means nothing will be. */
function PreviewFailed({ error }: { error: CommandError }) {
  return (
    <Notice tone="warn">Couldn't work out what would be closed, so nothing will be: {error.message}</Notice>
  );
}

/** Leave the workspace you're in: it is saved first, then its leave rules run. */
function LeaveDialog({
  workspace,
  name,
  onLeft,
  onClose,
}: {
  workspace: string;
  name: string;
  onLeft: (r: LeaveReport) => void;
  onClose: () => void;
}) {
  const plan = useCommand(() => api.previewCleanup(workspace, "leaving"), [workspace]);
  const [note, setNote] = useState("");
  const closing = plan.data?.items.filter((i) => i.action.kind === "close") ?? [];
  return (
    <ConfirmDialog
      title={`Leave “${name}”?`}
      confirmLabel={
        closing.length ? `Leave and close ${closing.length === 1 ? "1 program" : `${closing.length} programs`}` : "Leave"
      }
      danger={closing.some((i) => i.mode === "force")}
      // Only what the preview listed is closed, so wait for it.
      disabled={plan.loading && !plan.data}
      action={async () =>
        onLeft(
          await api.leaveWorkspace(
            note,
            workspace,
            closing.map((i) => ({ process: i.process, mode: i.mode })),
          ),
        )
      }
      onClose={onClose}
    >
      <p>Its layout is saved first (unless nothing has changed), so you can come back to it later.</p>
      <label className="field">
        <span className="field-label">Note for when you come back (optional)</span>
        <input
          className="wide"
          value={note}
          onChange={(e) => setNote(e.target.value)}
          placeholder="What were you doing?"
          maxLength={500}
        />
      </label>
      {plan.loading && !plan.data && <SkeletonText lines={2} />}
      {plan.error && <PreviewFailed error={plan.error} />}
      {closing.length > 0 && plan.data && (
        <>
          <p className="muted small">Its “when I leave” rules will close:</p>
          <ul className="cleanup-confirm">
            {closing.map((i) => (
              <li key={i.process}>
                {friendlyAppName(i.process)} · {i.mode === "force" ? "force close" : "close nicely"} ·{" "}
                <PlanItemStatus item={i} />
              </li>
            ))}
          </ul>
          <p className="small">
            <PlanSummary plan={plan.data} />
          </p>
        </>
      )}
      {plan.data && closing.length === 0 && <p className="muted small">Nothing will be closed.</p>}
    </ConfirmDialog>
  );
}

/** Park the workspace you're in: note where you were, then go somewhere else. */
function ParkDialog({
  workspace,
  name,
  others,
  onParked,
  onLeave,
  onClose,
}: {
  workspace: string;
  name: string;
  others: WorkspaceSummary[];
  onParked: (target: string, note: string) => void;
  onLeave: (note: string, confirmed: CleanupTarget[]) => Promise<void>;
  onClose: () => void;
}) {
  const [note, setNote] = useState("");
  const [target, setTarget] = useState<string>("");
  const leaving = target === "";
  const plan = useCommand(
    () => (leaving ? api.previewCleanup(workspace, "leaving") : Promise.resolve(undefined)),
    [workspace, leaving],
  );
  const closing = leaving ? (plan.data?.items.filter((i) => i.action.kind === "close") ?? []) : [];
  return (
    <ConfirmDialog
      title={`Park “${name}”?`}
      confirmLabel={
        target
          ? "Park and switch"
          : closing.length
            ? `Park, leave and close ${closing.length === 1 ? "1 program" : `${closing.length} programs`}`
            : "Park and leave"
      }
      danger={leaving && closing.some((i) => i.mode === "force")}
      // When leaving without switching, only what the preview listed may be closed.
      disabled={leaving && plan.loading && !plan.data}
      action={async () => {
        await api.parkCurrent(note, workspace);
        if (target) onParked(target, note);
        else {
          await onLeave(
            note,
            closing.map((i) => ({ process: i.process, mode: i.mode })),
          );
        }
      }}
      onClose={onClose}
    >
      <p>
        It's saved as it is now and put aside. Resume (in the sidebar, the tray or Ctrl+K) brings you straight back,
        even after several interruptions.
      </p>
      <label className="field">
        <span className="field-label">Where you were (optional)</span>
        <input
          className="wide"
          value={note}
          onChange={(e) => setNote(e.target.value)}
          placeholder="e.g. halfway through the migration test"
          maxLength={500}
        />
      </label>
      <label className="field">
        <span className="field-label">Then</span>
        <select value={target} onChange={(e) => setTarget(e.target.value)}>
          <option value="">Just leave it (no other workspace)</option>
          {others.map((w) => (
            <option key={w.id} value={w.id}>
              Switch to {w.name}
            </option>
          ))}
        </select>
      </label>
      {leaving && plan.loading && !plan.data && <SkeletonText lines={2} />}
      {leaving && plan.error && <PreviewFailed error={plan.error} />}
      {leaving && closing.length > 0 && plan.data && (
        <>
          <p className="muted small">Its “when I leave” rules will close:</p>
          <ul className="cleanup-confirm">
            {closing.map((i) => (
              <li key={i.process}>
                {friendlyAppName(i.process)} · {i.mode === "force" ? "force close" : "close nicely"} ·{" "}
                <PlanItemStatus item={i} />
              </li>
            ))}
          </ul>
          <p className="small">
            <PlanSummary plan={plan.data} />
          </p>
        </>
      )}
      {leaving && plan.data && closing.length === 0 && <p className="muted small">Nothing will be closed.</p>}
    </ConfirmDialog>
  );
}

import { useState } from "react";

import { CompareDialog } from "../components/CompareDialog";
import { ConfirmDialog, DeleteWorkspaceDialog, EditWorkspaceDialog, TrustDialog } from "../components/dialogs";
import { PlanItemStatus, PlanSummary } from "../components/CleanupSection";
import { ExportDialog } from "../components/ExportDialogs";
import { KeepDialog } from "../components/KeepDialog";
import { ErrorBanner, Notice, SkeletonText, useToast } from "../components/ui";
import { friendlyAppName, parkedText, plural, versionList } from "../format";
import { useCommand } from "../hooks";
import {
  api,
  type CleanupReport,
  type CommandError,
  type KeptBecause,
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
  onSwitchTo: (workspaceId: string, note?: string, park?: string) => void;
  onLeaveReport: (report: CleanupReport | null) => void;
  onReplaceShortcut: () => Promise<void>;
}) {
  const toast = useToast();
  const { id, name } = workspace;

  if (!dialog) return null;

  /** Say how leaving it went, whether or not it was also parked. */
  const left = (r: LeaveReport) => {
    if (r.saveProblem) {
      toast.show(`Couldn't save “${name}”, so it wasn't left. ${r.saveNote ?? ""}`, { tone: "bad", ms: 8000 });
    } else if (r.parked) toast.show(parkedText(name));
    else if (r.savedVersion !== null) toast.show(`Saved “${name}” as v${r.savedVersion} and left it`);
    else toast.show(`Left “${name}”`);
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
  };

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
          saves={workspace.saveMode !== "fixed"}
          onLeft={left}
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
          saves={workspace.saveMode !== "fixed"}
          others={others}
          onSwitch={(target, note) => onSwitchTo(target, note, id)}
          onLeft={left}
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
        <DeleteOldDialog
          workspace={workspace}
          onDeleted={() => {
            onClearSelectedVersion();
            onRefresh();
          }}
          onClose={onClose}
        />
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
            Saves a new version of <strong>{name}</strong> without {friendlyAppName(dialog.removeApp.id)}, its windows
            and its saved tabs or folders. It is also taken out of the layouts saved with other screens. Version{" "}
            {dialog.removeApp.version} is kept, and you can go back to it from History.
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
  saves,
  onLeft,
  onClose,
}: {
  workspace: string;
  name: string;
  /** Off for one that always comes back as captured. */
  saves: boolean;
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
      <p>
        {saves
          ? "Its layout is saved first (unless nothing has changed), so you can come back to it later."
          : "Nothing is saved: it always comes back as you captured it. Your note is kept."}
      </p>
      <label className="field">
        <span className="field-label">Note for when you come back (optional)</span>
        <input
          className="wide"
          value={note}
          onChange={(e) => setNote(e.target.value)}
          placeholder="What's next? e.g. reply to the pricing objection"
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
  saves,
  others,
  onSwitch,
  onLeft,
  onClose,
}: {
  workspace: string;
  name: string;
  /** Off for one that always comes back as captured. */
  saves: boolean;
  others: WorkspaceSummary[];
  onSwitch: (target: string, note: string) => void;
  onLeft: (r: LeaveReport) => void;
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
        if (target) return onSwitch(target, note);
        const confirmed = closing.map((i) => ({ process: i.process, mode: i.mode }));
        onLeft(await api.leaveWorkspace(note, workspace, confirmed, true));
      }}
      onClose={onClose}
    >
      <p>
        {saves ? "It's saved as it is now and put aside." : "It's put aside, and comes back as you captured it."}{" "}
        Resume (in the sidebar, the tray or Ctrl+K) brings you straight back, even after several interruptions.
      </p>
      <label className="field">
        <span className="field-label">Note for when you come back (optional)</span>
        <input
          className="wide"
          value={note}
          onChange={(e) => setNote(e.target.value)}
          placeholder="What's next? e.g. finish the migration test"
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

const KEPT_BECAUSE: [KeptBecause, string][] = [
  ["newest", "the newest"],
  ["pinned", "pinned"],
  ["savedByHand", "the newest one that wasn't saved automatically"],
  ["automatic", "saved automatically (ContextFlow keeps the newest 5, or all if fewer)"],
  ["screens", "the newest for another set of screens"],
];

/** Says which versions go and which stay before anything is deleted. */
function DeleteOldDialog({
  workspace: { id, name },
  onDeleted,
  onClose,
}: {
  workspace: WorkspaceSummary;
  onDeleted: () => void;
  onClose: () => void;
}) {
  const toast = useToast();
  const plan = useCommand(() => api.previewDeleteOldSnapshots(id), [id]);
  const goes = plan.data?.delete ?? [];
  const stays = plan.data?.keep ?? [];
  return (
    <ConfirmDialog
      title="Delete older versions?"
      confirmLabel={goes.length ? `Delete ${plural(goes.length, "version")}` : "Delete older versions"}
      danger
      disabled={goes.length === 0}
      action={async () => {
        const deleted = await api.deleteOldSnapshots(id, goes);
        onDeleted();
        toast.show(
          deleted.length
            ? `Deleted ${plural(deleted.length, "older version")} of “${name}”`
            : `Nothing was deleted: the older versions of “${name}” have changed`,
        );
      }}
      onClose={onClose}
    >
      {plan.error && <ErrorBanner error={plan.error} />}
      {!plan.data && !plan.error && <SkeletonText lines={3} />}
      {plan.data && (
        <>
          {goes.length ? (
            <p>
              This permanently deletes {plural(goes.length, "version")} of <strong>{name}</strong>: {versionList(goes)}.
            </p>
          ) : (
            <p>
              <strong>{name}</strong> has no older versions to delete.
            </p>
          )}
          {stays.length > 0 && (
            <>
              <p>{plural(stays.length, "version stays", "versions stay")}:</p>
              <ul>
                {KEPT_BECAUSE.map(([because, why]) => {
                  const these = stays.filter((k) => k.because === because).map((k) => k.version);
                  return (
                    these.length > 0 && (
                      <li key={because}>
                        {versionList(these)}: {why}
                      </li>
                    )
                  );
                })}
              </ul>
            </>
          )}
          <p className="muted">To delete a version that stays, select it in History and press Delete. A pinned one has to be unpinned first.</p>
        </>
      )}
    </ConfirmDialog>
  );
}

import {
  Archive,
  ArchiveRestore,
  ArrowRightLeft,
  Camera,
  Eye,
  FileDown,
  Layers,
  LogOut,
  MonitorUp,
  MoreHorizontal,
  ParkingCircle,
  Pencil,
  Play,
  Shield,
  Trash2,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";

import type { Pending } from "../App";
import { CleanupResults, CleanupSection } from "../components/CleanupSection";
import { CommandsSection } from "../components/CommandsSection";
import { EnvSection } from "../components/EnvSection";
import { IconPicker } from "../components/IconPicker";
import { Badge, Empty, ErrorBanner, Kbd, Menu, MenuItem, Notice, SkeletonText, useToast } from "../components/ui";
import { relativeTime } from "../format";
import { useCommand } from "../hooks";
import {
  api,
  toCommandError,
  type CleanupReport,
  type CommandError,
  type DeskPreview,
  type WorkspaceSummary,
} from "../ipc/client";
import { isRunning, type Restore, type RestoreRun } from "../restores";
import { RestorePanel } from "./RestorePanel";
import { WorkspaceDialogs, type WorkspaceDialog } from "./WorkspaceDialogs";
import { WorkspaceHistoryTab } from "./WorkspaceHistory";
import { BrowserNotice, CaptureCard, DeskCard, NextStep, Overview, SaveModeCard, SwitcherTip } from "./WorkspaceOverview";

type Props = {
  workspace: WorkspaceSummary;
  onChanged: () => void;
  /** The workspace was deleted, or archived while archived ones are hidden. */
  onGone: () => void;
  showArchived: boolean;
  /** Something the tray asked for (capture, restore), done once this page shows. */
  pending?: Pending;
  onPendingHandled: () => void;
  /** Go to another workspace (a switch), leaving `note` with this one. */
  onSwitchTo: (workspaceId: string, note?: string, park?: string) => void;
  /** Workspaces you could switch to from here. */
  others: WorkspaceSummary[];
  captureHotkey?: string;
  switcherHotkey?: string;
  /** Open the "New workspace" dialog. */
  onNew: () => void;
  /** This workspace's restore or preview, held by the app until closed. */
  restore?: Restore;
  onRestore: (run: RestoreRun) => void;
  onCancelRestore: () => void;
  onFinishRestore: () => void;
  onCloseRestore: () => void;
};

type Tab = "overview" | "rules" | "history";

export function WorkspaceView({
  workspace,
  onChanged,
  onGone,
  showArchived,
  pending,
  onPendingHandled,
  onSwitchTo,
  others,
  captureHotkey,
  switcherHotkey,
  onNew,
  restore,
  onRestore,
  onCancelRestore,
  onFinishRestore,
  onCloseRestore,
}: Props) {
  const { id, name } = workspace;
  const toast = useToast();
  // A refreshed workspace list can include CLI changes to older versions too.
  const history = useCommand(() => api.listSnapshots(id), [workspace]);
  const [tab, setTab] = useState<Tab>("overview");
  const [selectedVersion, setSelectedVersion] = useState<number>();
  // The version Restore would use now: the picked one, else the backend's own choice. The list is loaded again on
  // coming back to the window, when other displays may be connected.
  const desk = useCommand<DeskPreview | undefined>(
    () => (workspace.latest ? api.getDeskPreview(id, selectedVersion) : Promise.resolve(undefined)),
    [workspace, selectedVersion],
  );
  const version =
    selectedVersion ??
    desk.data?.version ??
    (desk.error ? (workspace.pinnedVersion ?? workspace.latest?.version) : undefined);
  const snapshot = useCommand(
    () => (version === undefined ? Promise.resolve(undefined) : api.getSnapshot(id, version)),
    // The note left for coming back changes without a new version.
    [workspace, version],
  );
  const [dialog, setDialog] = useState<WorkspaceDialog>();
  const [actionError, setActionError] = useState<CommandError>();
  const [leaveReport, setLeaveReport] = useState<CleanupReport | null>();
  /** Changes to open the capture review (from the tray or the palette). */
  const [captureKey, setCaptureKey] = useState<number>();

  const refresh = () => {
    history.reload();
    snapshot.reload();
    onChanged();
  };

  // A finished report stays until it is closed, maybe from an earlier visit: it
  // doesn't stand in the way of the next restore.
  const inTheWay = restore && (restore.dryRun || isRunning(restore));
  const canRestore = workspace.latest !== null && workspace.isTrusted && !inTheWay && !workspace.isArchived;
  // Coming from another workspace, the main action is a switch (save where you are,
  // then bring this one back). In the workspace you're already in, it's a plain restore.
  const mode: "restore" | "switch" = workspace.isActive ? "restore" : "switch";
  // Only a version the user picked is sent: otherwise the backend chooses (the
  // pinned one, else the newest saved with the screens connected now, else the
  // latest), which the version merely shown here would override.
  const startRestore = (dryRun: boolean) => {
    if (canRestore) onRestore({ dryRun, mode, version: selectedVersion, key: Date.now() });
  };

  const latestRestore = useRef(startRestore);
  latestRestore.current = startRestore;

  // Keyboard: Ctrl+Enter restores, F2 renames.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector('[aria-modal="true"]')) return;
      if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
        e.preventDefault();
        latestRestore.current(false);
      } else if (e.key === "F2") {
        e.preventDefault();
        setDialog("rename");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // The tray or palette asked for a capture or a restore of this workspace.
  useEffect(() => {
    if (!pending) return;
    const restoring = restore && !restore.dryRun && isRunning(restore);
    if (restoring && pending.kind !== "capture") {
      // Replacing it would lose its progress and its Cancel button.
      toast.show("A restore is already running here. Wait for it to finish, or cancel it.", { tone: "bad" });
    } else if (pending.kind === "report") {
      onRestore({ dryRun: false, mode: "switch", key: pending.key, report: pending.report });
    } else if (pending.kind === "capture") {
      if (workspace.isArchived) {
        setActionError({ code: "conflict", message: "This workspace is archived; unarchive it to capture." });
      } else {
        setTab("overview");
        setCaptureKey(pending.key);
      }
    } else if (workspace.latest === null) {
      setActionError({
        code: "conflict",
        message: "Nothing has been saved in this workspace yet, so there is nothing to restore.",
      });
    } else if (!workspace.isTrusted) {
      setActionError({
        code: "conflict",
        message: "This workspace was imported and must be approved before it can be restored.",
      });
    } else {
      // From the tray, switcher or Resume: the backend picks the version (see startRestore).
      onRestore({
        dryRun: false,
        mode,
        key: pending.key,
        leaveNote: pending.note,
        park: pending.park,
      });
    }
    onPendingHandled();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pending?.key]);

  const guard = (run: () => Promise<void>) => async () => {
    setActionError(undefined);
    try {
      await run();
    } catch (e) {
      setActionError(toCommandError(e));
    }
  };

  async function createShortcut(overwrite: boolean) {
    try {
      const r = await api.createShortcut(id, overwrite);
      toast.show(`Desktop icon created: ${r.path}`);
    } catch (e) {
      const err = toCommandError(e);
      if (err.code === "already_exists" && !overwrite) setDialog("replaceIcon");
      else toast.show(err.message, { tone: "bad" });
    }
  }

  const restoreLabel =
    selectedVersion !== undefined && selectedVersion !== (workspace.pinnedVersion ?? workspace.latest?.version)
      ? `${mode === "switch" ? "Switch to" : "Restore"} v${selectedVersion}`
      : mode === "switch"
        ? "Switch to this"
        : "Restore";

  return (
    <main id="main" tabIndex={-1} className="content">
      <div className="page">
        <header className="page-head">
          <div className="title">
            <IconPicker workspace={id} name={name} />
            <div className="title-text">
              <h1>
                {name}
                {workspace.isActive && (
                  <Badge tone="ok" icon={Layers}>
                    You're here
                  </Badge>
                )}
              </h1>
              <p className="muted">
                {workspace.description ??
                  (workspace.latest ? `Last saved ${relativeTime(workspace.latest.createdAt)}` : "Nothing saved yet")}
                {workspace.pinnedVersion !== null && ` · Pinned to v${workspace.pinnedVersion}`}
                {workspace.hotkey && (
                  <>
                    {" · "}
                    <Kbd>{workspace.hotkey}</Kbd>
                  </>
                )}
              </p>
            </div>
          </div>
          <div className="actions">
            {workspace.isActive && (
              <button
                className="ghost"
                data-tip="Run this workspace's “when I leave” rules and step out of it"
                onClick={() => setDialog("leave")}
              >
                <LogOut size={15} aria-hidden /> Leave
              </button>
            )}
            {workspace.isActive && (
              <button
                className="ghost"
                data-tip="Put it aside for something else, and come back with Resume"
                onClick={() => setDialog("park")}
              >
                <ParkingCircle size={15} aria-hidden /> Park
              </button>
            )}
            <button
              className="ghost"
              disabled={!canRestore}
              data-tip="See what a restore would do, without doing it"
              onClick={() => startRestore(true)}
            >
              <Eye size={15} aria-hidden /> Preview
            </button>
            <button
              className="primary"
              disabled={!canRestore}
              onClick={() => startRestore(false)}
              data-tip={
                !workspace.isTrusted
                  ? "Imported workspaces must be approved first"
                  : mode === "switch"
                    ? "Save where you are, then bring this workspace back"
                    : "Reopen everything (Ctrl+Enter)"
              }
            >
              {mode === "switch" ? <ArrowRightLeft size={14} aria-hidden /> : <Play size={14} aria-hidden />}{" "}
              {restoreLabel} <Kbd>Ctrl ↵</Kbd>
            </button>
            <Menu label="More actions" trigger={<MoreHorizontal size={16} />}>
              {(close) => (
                <>
                  <MenuItem icon={MonitorUp} close={close} onSelect={() => void createShortcut(false)}>
                    Create desktop icon
                  </MenuItem>
                  <MenuItem icon={Pencil} hint="F2" close={close} onSelect={() => setDialog("rename")}>
                    Edit name, description and shortcut…
                  </MenuItem>
                  <MenuItem icon={FileDown} close={close} onSelect={() => setDialog("export")}>
                    Export…
                  </MenuItem>
                  <hr />
                  <MenuItem
                    icon={workspace.isArchived ? ArchiveRestore : Archive}
                    close={close}
                    onSelect={guard(async () => {
                      const archiving = !workspace.isArchived;
                      await api.setWorkspaceArchived(id, archiving);
                      toast.show(archiving ? `Archived “${name}”` : `Restored “${name}” from the archive`, {
                        action: {
                          label: "Undo",
                          run: () =>
                            void api
                              .setWorkspaceArchived(id, !archiving)
                              .then(onChanged)
                              .catch((e) => toast.show(toCommandError(e).message, { tone: "bad" })),
                        },
                      });
                      // Archived workspaces are hidden unless the list shows them.
                      if (archiving && !showArchived) onGone();
                      else onChanged();
                    })}
                  >
                    {workspace.isArchived ? "Unarchive" : "Archive"}
                  </MenuItem>
                  <MenuItem icon={Trash2} danger close={close} onSelect={() => setDialog("delete")}>
                    Delete…
                  </MenuItem>
                </>
              )}
            </Menu>
          </div>
        </header>

        {!workspace.isTrusted && (
          <div className="banner banner-warn">
            <span>
              <Shield size={16} aria-hidden />
              This workspace was imported and hasn't been approved, so it can't be restored yet.
            </span>
            <button onClick={() => setDialog("approve")}>Review and approve…</button>
          </div>
        )}
        {workspace.isArchived && (
          <Notice tone="muted">This workspace is archived. Unarchive it from the ⋯ menu to save new snapshots.</Notice>
        )}
        {actionError && <ErrorBanner error={actionError} onDismiss={() => setActionError(undefined)} />}

        {leaveReport && leaveReport.results.length > 0 && (
          <section className="card">
            <CleanupResults report={leaveReport} />
            <button className="link" onClick={() => setLeaveReport(undefined)}>
              Dismiss
            </button>
          </section>
        )}

        {restore && (
          <RestorePanel
            key={restore.key}
            workspace={id}
            label={name}
            restore={restore}
            onCancel={onCancelRestore}
            onFinish={onFinishRestore}
            onStart={(previewed) => onRestore({ dryRun: false, mode: restore.mode, version: previewed, key: Date.now() })}
            onRetry={(ids, ranVersion) =>
              onRestore({ dryRun: false, mode: "restore", version: ranVersion, only: ids, key: Date.now() })
            }
            onClose={onCloseRestore}
          />
        )}

        <div
          className="tabs"
          role="tablist"
          aria-label="Workspace sections"
          onKeyDown={(e) => {
            const order: Tab[] = ["overview", "rules", "history"];
            const at = order.indexOf(tab);
            const next =
              e.key === "ArrowRight"
                ? order[(at + 1) % order.length]
                : e.key === "ArrowLeft"
                  ? order[(at + order.length - 1) % order.length]
                  : e.key === "Home"
                    ? order[0]
                    : e.key === "End"
                      ? order[order.length - 1]
                      : undefined;
            if (next) {
              e.preventDefault();
              setTab(next);
              document.getElementById(`tab-${next}`)?.focus();
            }
          }}
        >
          {(
            [
              ["overview", "Overview", null],
              ["rules", "Focus rules", null],
              ["history", "History", history.data?.length ?? null],
            ] as const
          ).map(([key, label, count]) => (
            <button
              key={key}
              role="tab"
              id={`tab-${key}`}
              aria-selected={tab === key}
              tabIndex={tab === key ? 0 : -1}
              aria-controls={`panel-${key}`}
              className="tab"
              onClick={() => setTab(key)}
            >
              {label}
              {count !== null && <span className="tab-count">{count}</span>}
            </button>
          ))}
        </div>

        <div className="tab-panel" role="tabpanel" id={`panel-${tab}`} aria-labelledby={`tab-${tab}`} key={tab}>
          {tab === "overview" && (
            <>
              {/* What you came for first: where you left off and what comes
                  back. Saving and the save setting follow. */}
              {snapshot.error && <ErrorBanner error={snapshot.error} />}
              {workspace.latest && !snapshot.data && !snapshot.error && <SkeletonText lines={4} />}
              {snapshot.data && others.length === 0 && !workspace.isArchived && <NextStep switcherHotkey={switcherHotkey} onNew={onNew} />}
              {snapshot.data && <BrowserNotice snapshot={snapshot.data} />}
              {snapshot.data ? (
                <Overview
                  snapshot={snapshot.data}
                  picture={<DeskCard workspace={id} desk={desk} />}
                  canEdit={!workspace.isArchived && workspace.isTrusted}
                  onChoose={() => setDialog("keep")}
                  onRemoveApp={(appId) => setDialog({ removeApp: { id: appId, version: snapshot.data!.version } })}
                />
              ) : (
                !workspace.latest && (
                  <Empty icon={Camera} title="Nothing saved yet">
                    Open the apps you work in, arrange them how you like, then choose Capture. Next time, one click
                    brings it all back.
                  </Empty>
                )
              )}
              <CaptureCard
                workspace={id}
                label={name}
                disabled={workspace.isArchived || !workspace.isTrusted}
                first={!workspace.latest}
                youAreIn={others.find((w) => w.isActive)?.name}
                captureHotkey={captureHotkey}
                openKey={captureKey}
                onOpenKeyHandled={() => setCaptureKey(undefined)}
                onCaptured={() => {
                  setSelectedVersion(undefined);
                  refresh();
                }}
              />
              {/* Only meaningful once something is saved. */}
              {snapshot.data && <SaveModeCard workspace={workspace} onChanged={onChanged} />}
              {/* With nothing to switch to, the switcher is no use yet. */}
              {others.length > 0 && <SwitcherTip switcherHotkey={switcherHotkey} />}
            </>
          )}

          {tab === "rules" && (
            <>
              <CleanupSection workspace={id} onActivity={onChanged} />
              <CommandsSection workspace={id} trusted={workspace.isTrusted} />
              <EnvSection workspace={id} trusted={workspace.isTrusted} />
            </>
          )}

          {tab === "history" && (
            <WorkspaceHistoryTab
              workspace={workspace}
              history={history}
              snapshot={snapshot}
              version={version}
              restoreKey={restore?.key}
              onSelectVersion={setSelectedVersion}
              onDeleteOld={() => setDialog("deleteOld")}
              onCompare={(from, to) => setDialog({ compare: { from, to } })}
              onPin={guard(async () => {
                const pin = snapshot.data!.version !== workspace.pinnedVersion;
                await api.setPinnedVersion(id, pin ? snapshot.data!.version : null);
                refresh();
              })}
              onDeleteVersion={(v) => setDialog({ deleteVersion: v })}
            />
          )}
        </div>
      </div>

      <WorkspaceDialogs
        dialog={dialog}
        workspace={workspace}
        snapshot={snapshot.data}
        history={history.data}
        others={others}
        onClose={() => setDialog(undefined)}
        onChanged={onChanged}
        onGone={onGone}
        onRefresh={refresh}
        onReloadHistory={history.reload}
        onClearSelectedVersion={() => setSelectedVersion(undefined)}
        onSwitchTo={onSwitchTo}
        onLeaveReport={setLeaveReport}
        onReplaceShortcut={() => createShortcut(true)}
      />
    </main>
  );
}

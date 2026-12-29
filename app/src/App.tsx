import { Camera, Layers, Plus } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";

import { CloseDialog } from "./components/CloseDialog";
import { NewWorkspaceDialog } from "./components/dialogs";
import { Palette, type PaletteCommand } from "./components/Palette";
import { Empty, ErrorBanner, SkeletonText, ToastProvider, useToast } from "./components/ui";
import { needsAttention, parkedText, plural } from "./format";
import { useCommand } from "./hooks";
import type { CommandError } from "./bindings/CommandError";
import { api, toCommandError, type RestoreReport, type WorkspaceSummary } from "./ipc/client";
import { ShortcutsDialog } from "./components/ShortcutsDialog";
import { ResumeDialog } from "./components/ResumeDialog";
import { SettingsView, type SettingsEdit } from "./views/SettingsView";
import { TimelineView } from "./views/TimelineView";
import { Sidebar } from "./views/Sidebar";
import { WorkspaceView } from "./views/WorkspaceView";
import { useRestores, type Restore } from "./restores";
import { nextTheme, themeLabel, useTheme } from "./theme";

const KIND_LABEL: Record<string, string> = {
  tab: "Tab",
  folder: "Folder",
  note: "Note",
  repository: "Branch",
  window: "Window",
  app: "App",
};

/** Something the tray or the palette asked for, handled by the workspace page once it is showing. */
export type Pending =
  | {
      kind: "capture" | "restore";
      workspaceId: string;
      key: number;
      note?: string;
      /** Park and switch: the workspace to put aside for Resume once it is left. */
      park?: string;
    }
  | { kind: "report"; workspaceId: string; key: number; report: RestoreReport };

export function App() {
  return (
    <ToastProvider>
      <Shell />
    </ToastProvider>
  );
}

function Shell() {
  const [theme, setTheme] = useTheme();
  const [showArchived, setShowArchived] = useState(false);
  const workspaces = useCommand(() => api.listWorkspaces(showArchived), [showArchived]);
  const info = useCommand(() => api.appInfo(), []);
  const settings = useCommand(() => api.getSettings(), []);
  const reloadSettings = settings.reload;
  // Workspaces are tracked by id everywhere, so renaming one mid-action can't redirect it.
  const [selectedId, setSelectedId] = useState<string>();
  const [view, setView] = useState<"workspace" | "settings" | "timeline">("workspace");
  const [settingsEdit, setSettingsEdit] = useState<SettingsEdit>({});
  const prevView = useRef(view);
  useEffect(() => {
    if (prevView.current === "settings" && view !== "settings") {
      reloadSettings();
    }
    prevView.current = view;
  }, [view, reloadSettings]);
  const parked = useCommand(() => api.listParked(), []);
  const reloadParked = parked.reload;
  const [pending, setPending] = useState<Pending>();
  const [creating, setCreating] = useState(false);
  const [palette, setPalette] = useState(false);
  const [help, setHelp] = useState(false);
  /** The window was closed for the first time: ask whether to stay in the tray. */
  const [closeAsked, setCloseAsked] = useState(false);
  /** After a restart: the workspace to offer to bring back. */
  const [recoverId, setRecoverId] = useState<string>();
  const recovering = recoverId ? workspaces.data?.find((w) => w.id === recoverId) : undefined;

  // Default to the most recently used workspace.
  const current =
    workspaces.data?.find((w) => w.id === selectedId) ?? (selectedId ? undefined : workspaces.data?.[0]);

  // The tray's handlers outlive renders; give them the latest list.
  // Reloading also refreshes the parked list: a switch made from the switcher,
  // tray or command line may have resumed one.
  const reloadAll = () => {
    workspaces.reload();
    parked.reload();
  };
  const showing = view === "workspace" ? current?.id : undefined;
  const latest = useRef({ list: workspaces.data, showing, reload: reloadAll });
  latest.current = { list: workspaces.data, showing, reload: reloadAll };

  const open = useCallback((id: string) => {
    setSelectedId(id);
    setView("workspace");
  }, []);

  // From the timeline or a search hit the workspace may be an archived one, not
  // in the list until archived ones are shown.
  const openAny = useCallback(
    (id: string) => {
      if (!latest.current.list?.some((w) => w.id === id)) setShowArchived(true);
      open(id);
    },
    [open],
  );

  const toast = useToast();

  // Held here so that a running restore, and its report, outlive its page.
  const restores = useRestores((id, restore) => {
    latest.current.reload();
    if (restore.report?.parked) toast.show(parkedText(restore.report.parked));
    if (!restore.dryRun && latest.current.showing !== id) void announce(id, restore);
  }, (to, dropped) => {
    // The page was left on the result of the workspace you are leaving: go along.
    // Not away from something half typed, though.
    const typing = document.querySelector('[aria-modal="true"]') || document.activeElement?.matches("input, textarea");
    if (latest.current.showing && dropped.includes(latest.current.showing) && !typing) open(to);
  });
  const { dropPreviews } = restores;
  useEffect(() => {
    dropPreviews(showing);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [showing]);

  /** Say how a restore ended when its page isn't showing. */
  const announce = async (id: string, { label, report, error }: Restore) => {
    // It may have been deleted meanwhile: then there is nothing to open.
    const exists = await api.listWorkspaces(true).then(
      (all) => all.some((w) => w.id === id),
      () => false,
    );
    const problems = report ? needsAttention(report) : 0;
    const text = !report
      ? `“${label}” could not be restored: ${error?.message}`
      : report.cancelled
        ? `Restore of “${report.workspace}” cancelled`
        : problems > 0
          ? `“${report.workspace}” needs attention: ${problems} ${problems === 1 ? "problem" : "problems"}`
          : `“${report.workspace}” is ready`;
    toast.show(text, {
      tone: !report || report.cancelled || problems > 0 ? "bad" : "ok",
      action: exists ? { label: "Open", run: () => openAny(id) } : undefined,
      ms: 15000,
    });
  };

  const searchPalette = useCallback(
    async (q: string) =>
      (await api.searchWorkspaces(q)).map((h, i) => ({
        id: `hit:${h.workspaceId}:${h.kind}:${i}`,
        label: `${KIND_LABEL[h.kind] ?? h.kind}: ${h.text || h.detail || ""}`,
        hint: h.workspace,
        run: () => openAny(h.workspaceId),
      })),
    [openAny],
  );

  const ask = useCallback(
    (kind: "capture" | "restore", workspaceId: string, note?: string, park?: string) => {
      setView("workspace");
      setSelectedId(workspaceId);
      setPending({ kind, workspaceId, key: Date.now(), note, park });
    },
    [],
  );

  const resume = async () => {
    try {
      // It stays parked until the restore it leads to succeeds.
      const next = await api.takeResume();
      if (next) ask("restore", next.id);
    } catch (e) {
      toast.show(`Couldn't resume: ${toCommandError(e).message}`, { tone: "bad" });
    } finally {
      parked.reload();
    }
  };

  const putWindowsBack = async (name: string) => {
    try {
      const r = await api.putWindowsBack();
      if (r.problems.length > 0) {
        toast.show(
          `Put windows back for “${r.workspace}” with ${r.problems.length} ${r.problems.length === 1 ? "problem" : "problems"}: ${r.problems[0]}`,
          { tone: "bad", ms: 10000 },
        );
      } else if (r.movedWindows > 0) {
        toast.show(
          `Put ${r.movedWindows} ${r.movedWindows === 1 ? "window" : "windows"} back for “${r.workspace}” (v${r.version}).`,
        );
      } else {
        toast.show(`“${r.workspace}” windows are already in place.`);
      }
    } catch (e) {
      toast.show(`Couldn't put windows back for “${name}”: ${toCommandError(e).message}`, { tone: "bad" });
    }
  };

  useEffect(() => {
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    const keep = (u: () => void) => (disposed ? u() : unlisteners.push(u));

    // The tray and the switcher leave an action for the window (which may have
    // only just been opened for it): take it now, and whenever another arrives.
    const take = () =>
      void api
        .takeUiAction()
        .then((a) => {
          if (!a) return;
          if (a.kind === "report" && a.report) {
            setView("workspace");
            setSelectedId(a.workspaceId);
            setPending({ kind: "report", workspaceId: a.workspaceId, key: Date.now(), report: a.report });
            latest.current.reload();
          } else if (a.kind === "recover") {
            setRecoverId(a.workspaceId);
          } else if (a.kind === "capture" || a.kind === "restore") {
            ask(a.kind, a.workspaceId);
          }
        })
        .catch(() => {});
    api.onCloseAsked(() => setCloseAsked(true)).then(keep);
    take();
    api.onUiPending(take).then(keep);
    // A quick capture (shortcut or tray) saved a snapshot: show the new version.
    api.onCaptureSaved(() => latest.current.reload()).then(keep);
    // Coming back to the window: a switch made meanwhile from the command line
    // may have resumed a parked workspace.
    const onFocus = () => {
      // A CLI archive could unmount an open editor. Leave its draft alone
      // and refresh the workspace list on the next focus outside a dialog.
      if (document.querySelector('[aria-modal="true"]')) return reloadParked();
      // Keep even the default selection if a CLI save changes the order.
      if (latest.current.showing) setSelectedId(latest.current.showing);
      latest.current.reload();
    };
    window.addEventListener("focus", onFocus);
    unlisteners.push(() => window.removeEventListener("focus", onFocus));
    return () => {
      disposed = true;
      unlisteners.forEach((u) => u());
    };
  }, [ask, reloadParked]);

  // Keep the tray's "Restore recent" list in step with the workspaces after
  // initial mount (startup already populated the tray menu).
  const traySynced = useRef(false);
  useEffect(() => {
    if (!workspaces.data) return;
    if (!traySynced.current) {
      traySynced.current = true;
      return;
    }
    void api.refreshTrayMenu().catch(() => {});
  }, [workspaces.data]);

  // App-wide keyboard shortcuts.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = /^(INPUT|TEXTAREA|SELECT)$/.test((e.target as HTMLElement)?.tagName ?? "");
      // Behind an open dialog nothing happens: a second dialog would close with
      // the first on one Escape, and going elsewhere would drop what was ticked
      // or typed. Ctrl+K still closes the palette it opened.
      const dialog = document.querySelector('[aria-modal="true"]');
      if (dialog && !(dialog.classList.contains("palette") && e.key.toLowerCase() === "k")) {
        // Still not the web view's own Ctrl+K, Ctrl+N and so on.
        if ((e.ctrlKey || e.metaKey) && !e.altKey && /^[kn,/1-9]$/i.test(e.key)) e.preventDefault();
        return;
      }
      if (e.key === "?" && !typing && !e.ctrlKey && !e.metaKey) {
        e.preventDefault();
        setHelp(true);
        return;
      }
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      if (e.key === "/") {
        e.preventDefault();
        setHelp(true);
        return;
      }
      if (e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPalette((p) => !p);
      } else if (e.key.toLowerCase() === "n" && !typing) {
        e.preventDefault();
        setCreating(true);
      } else if (e.key === ",") {
        e.preventDefault();
        setView("settings");
      } else if (/^[1-9]$/.test(e.key) && !typing) {
        // Counted as the sidebar lists them: archived ones are apart, below.
        const ws = latest.current.list?.filter((w) => !w.isArchived)[Number(e.key) - 1];
        if (ws) {
          e.preventDefault();
          open(ws.id);
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open]);

  // First run: one click saves the desk as it is into a first workspace.
  const [savingDesk, setSavingDesk] = useState(false);
  const [deskError, setDeskError] = useState<CommandError>();
  const saveDesk = async () => {
    setSavingDesk(true);
    setDeskError(undefined);
    let ws: WorkspaceSummary | undefined;
    try {
      ws = await createFirstWorkspace();
      const report = await api.capture({ workspace: ws.id });
      workspaces.reload();
      open(ws.id);
      toast.show(
        `Saved ${plural(report.snapshot.applications.length, "app")} as “${ws.name}”. Press F2 to rename it.`,
        { ms: 8000 },
      );
    } catch (e) {
      const error = toCommandError(e);
      workspaces.reload();
      if (ws) {
        // The workspace exists now, so this first-run page is about to go and
        // would take the error with it: open the workspace and say so there.
        open(ws.id);
        toast.show(`“${ws.name}” was created, but your desk could not be saved: ${error.message}`, {
          tone: "bad",
          ms: 15000,
        });
      } else {
        setDeskError(error);
      }
    } finally {
      setSavingDesk(false);
    }
  };

  const created = (ws: WorkspaceSummary, captureNow: boolean) => {
    workspaces.reload();
    if (captureNow) ask("capture", ws.id);
    else open(ws.id);
  };

  const activeWorkspace = workspaces.data?.find((w) => w.isActive && w.latest && w.isTrusted && !w.isArchived);
  const commands: PaletteCommand[] = [
    ...(activeWorkspace
      ? [{
            id: "put-windows-back",
            label: "Put windows back",
            hint: activeWorkspace.name,
            run: () => void putWindowsBack(activeWorkspace.name),
          }]
      : []),
    ...(workspaces.data ?? []).flatMap<PaletteCommand>((w) => [
      { id: `open:${w.id}`, label: w.name, hint: "Open", run: () => open(w.id) },
      ...(w.latest && w.isTrusted && !w.isArchived
        ? [{
              id: `restore:${w.id}`,
              label: w.isActive ? `Restore ${w.name}` : `Switch to ${w.name}`,
              hint: w.isActive ? "Restore" : "Switch",
              run: () => ask("restore", w.id),
            }]
        : []),
    ]),
    { id: "new", label: "New workspace…", hint: "Ctrl+N", run: () => setCreating(true) },
    { id: "settings", label: "Settings", hint: "Ctrl+,", run: () => setView("settings") },
    { id: "timeline", label: "Timeline", hint: "History", run: () => setView("timeline") },
    {
      id: "theme",
      label: `Change theme (now: ${themeLabel(theme)})`,
      hint: themeLabel(nextTheme(theme)),
      run: () => setTheme(nextTheme(theme)),
    },
    ...(parked.data?.length
      ? [{ id: "resume", label: `Resume ${parked.data[0]!.name}`, hint: "Parked", run: () => void resume() }]
      : []),
    { id: "shortcuts", label: "Keyboard shortcuts", hint: "Ctrl+/", run: () => setHelp(true) },
  ];

  return (
    <div className="app">
      <a className="skip-link" href="#main" onClick={(e) => { e.preventDefault(); document.querySelector<HTMLElement>("main")?.focus(); }}>
        Skip to content
      </a>
      <div className="shell">
        <Sidebar
          workspaces={workspaces.data}
          loading={workspaces.loading}
          selected={view === "workspace" ? current?.id : undefined}
          onSelect={open}
          showArchived={showArchived}
          onShowArchived={(show) => {
            // Hiding the one being looked at would leave the first-run page.
            if (!show && current?.isArchived) setSelectedId(undefined);
            setShowArchived(show);
          }}
          settingsOpen={view === "settings"}
          onSettings={() => setView("settings")}
          onHelp={() => setHelp(true)}
          timelineOpen={view === "timeline"}
          onTimeline={() => setView("timeline")}
          parked={parked.data ?? []}
          onResume={() => void resume()}
          onNew={() => setCreating(true)}
          onPalette={() => setPalette(true)}
        />
        {view === "settings" ? (
          <SettingsView
            info={info.data}
            edit={settingsEdit}
            setEdit={setSettingsEdit}
            onWorkspacesChanged={() => workspaces.reload()}
            onDataReplaced={() => {
              // The one that was open may not be in the backup.
              setSelectedId(undefined);
              reloadAll();
            }}
          />
        ) : view === "timeline" ? (
          <TimelineView onGoTo={openAny} />
        ) : workspaces.error ? (
          <main id="main" tabIndex={-1} className="content">
            <ErrorBanner error={workspaces.error} />
          </main>
        ) : current ? (
          <WorkspaceView
            key={current.id}
            workspace={current}
            onChanged={() => {
              workspaces.reload();
              parked.reload();
            }}
            onSwitchTo={(id, note, park) => ask("restore", id, note, park)}
            others={(workspaces.data ?? []).filter((w) => w.id !== current.id && w.latest && w.isTrusted && !w.isArchived)}
            onGone={() => {
              setSelectedId(undefined);
              workspaces.reload();
            }}
            showArchived={showArchived}
            pending={pending?.workspaceId === current.id ? pending : undefined}
            onPendingHandled={() => setPending(undefined)}
            restore={restores.runs[current.id]}
            onRestore={(run) => restores.start(current.id, current.name, run)}
            onCancelRestore={() => restores.cancel(current.id)}
            onFinishRestore={() => restores.finish(current.id)}
            onCloseRestore={() => restores.close(current.id)}
            captureHotkey={settings.data?.app.captureHotkey}
            switcherHotkey={settings.data?.app.switcherHotkey}
            onNew={() => setCreating(true)}
          />
        ) : (
          <main id="main" tabIndex={-1} className="content">
            {workspaces.loading && !workspaces.data ? (
              <div className="page">
                <SkeletonText lines={4} />
              </div>
            ) : (
              <Empty
                icon={Layers}
                title="Save your desk as it is"
                actions={
                  <>
                    <button className="primary" onClick={() => void saveDesk()} disabled={savingDesk}>
                      <Camera size={15} aria-hidden /> {savingDesk ? "Saving…" : "Save what's open now"}
                    </button>
                    <button onClick={() => setCreating(true)} disabled={savingDesk}>
                      <Plus size={15} aria-hidden /> New workspace
                    </button>
                  </>
                }
              >
                A workspace remembers your open apps, where their windows sit, your browser tabs and your
                project folders. Save what is open now as your first one, and you can always come back to it
                in one keystroke.
                {deskError && <ErrorBanner error={deskError} />}
              </Empty>
            )}
          </main>
        )}
      </div>
      {creating && <NewWorkspaceDialog onCreated={created} onClose={() => setCreating(false)} />}
      {palette && (
        <Palette
          commands={commands}
          onClose={() => setPalette(false)}
          onSearch={searchPalette}
        />
      )}
      {help && <ShortcutsDialog onClose={() => setHelp(false)} />}
      {recovering && (
        <ResumeDialog
          workspace={recovering}
          onResume={() => {
            setRecoverId(undefined);
            ask("restore", recovering.id);
          }}
          onClose={() => setRecoverId(undefined)}
        />
      )}
      {closeAsked && (
        <CloseDialog switcherHotkey={settings.data?.app.switcherHotkey} onClose={() => setCloseAsked(false)} />
      )}
    </div>
  );
}

/** A new workspace for the first-run save, named so it can't clash with an archived one. */
async function createFirstWorkspace(): Promise<WorkspaceSummary> {
  for (let n = 1; ; n++) {
    try {
      return await api.createWorkspace(n === 1 ? "My desk" : `My desk ${n}`);
    } catch (e) {
      if ((e as { code?: string }).code !== "conflict" || n >= 20) throw e;
    }
  }
}

import { Database, Globe, KeyRound, RotateCcw, SlidersHorizontal, Wrench, type LucideIcon } from "lucide-react";
import { useEffect, useMemo, useState } from "react";

import type { HealthCheck } from "../bindings/HealthCheck";
import { ConfirmDialog } from "../components/dialogs";
import { ExportDialog, ImportFlow } from "../components/ExportDialogs";
import { ErrorBanner, Notice, SkeletonText } from "../components/ui";
import { plural } from "../format";
import { useCommand } from "../hooks";
import {
  api,
  toCommandError,
  type AppInfo,
  type CommandError,
  type RetentionResult,
  type Settings,
  type VerifyResult,
} from "../ipc/client";
import { useTheme } from "../theme";
import { AdvancedTab } from "./settings/AdvancedTab";
import { CaptureTab } from "./settings/CaptureTab";
import { DataTab } from "./settings/DataTab";
import { GeneralTab } from "./settings/GeneralTab";
import { RestoreTab } from "./settings/RestoreTab";

type SettingsTab = "general" | "capture" | "restore" | "data" | "advanced";

const NAV: Array<[SettingsTab, string, LucideIcon]> = [
  ["general", "General", SlidersHorizontal],
  ["capture", "Capture", Globe],
  ["restore", "Restore", KeyRound],
  ["data", "Your data", Database],
  ["advanced", "Advanced", Wrench],
];

export function SettingsView({
  info,
  onWorkspacesChanged,
}: {
  info: AppInfo | undefined;
  onWorkspacesChanged?: () => void;
}) {
  const [theme, setTheme] = useTheme();
  const loaded = useCommand(() => api.getSettings(), []);
  const hotkeys = useCommand(() => api.getHotkeyStatus(), []);
  const [draft, setDraft] = useState<Settings>();
  const [saved, setSaved] = useState<Settings>();
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<CommandError>();
  const [notice, setNotice] = useState<string>();
  const [retention, setRetention] = useState<RetentionResult>();
  const [verify, setVerify] = useState<VerifyResult>();
  const [busy, setBusy] = useState<string>();
  const [health, setHealth] = useState<HealthCheck[]>();
  const [dataDialog, setDataDialog] = useState<"export" | "import">();
  const [tab, setTab] = useState<SettingsTab>("general");

  useEffect(() => {
    if (loaded.data) {
      setDraft(loaded.data);
      setSaved(loaded.data);
    }
  }, [loaded.data]);

  const savedJson = useMemo(() => (saved ? JSON.stringify(saved) : ""), [saved]);
  const dirty = useMemo(
    () => Boolean(draft && saved && JSON.stringify(draft) !== savedJson),
    [draft, saved, savedJson],
  );

  if (loaded.error) {
    return (
      <main id="main" tabIndex={-1} className="content">
        <ErrorBanner error={loaded.error} />
      </main>
    );
  }
  if (!draft || !saved) {
    return (
      <main id="main" tabIndex={-1} className="content">
        <div className="page">
          <SkeletonText lines={5} />
        </div>
      </main>
    );
  }

  const set = (patch: (s: Settings) => Settings) => {
    setNotice(undefined);
    setDraft((d) => (d ? patch(d) : d));
  };

  async function save() {
    setSaving(true);
    setError(undefined);
    try {
      const next = await api.saveSettings(draft!);
      setDraft(next);
      setSaved(next);
      hotkeys.reload();
      setNotice("Settings saved.");
    } catch (e) {
      setError(toCommandError(e));
    } finally {
      setSaving(false);
    }
  }

  /** Run a data action and show what it did. */
  async function action<T>(name: string, run: () => Promise<T>, message: (r: NonNullable<T>) => string) {
    setBusy(name);
    setError(undefined);
    setNotice(undefined);
    try {
      const r = await run();
      if (r) setNotice(message(r as NonNullable<T>));
    } catch (e) {
      setError(toCommandError(e));
    } finally {
      setBusy(undefined);
    }
  }

  return (
    <main id="main" tabIndex={-1} className="content settings">
      <div className="page">
        <header className="page-head">
          <h1>Settings</h1>
        </header>

        {error && <ErrorBanner error={error} onDismiss={() => setError(undefined)} />}
        {notice && <Notice onDismiss={() => setNotice(undefined)}>{notice}</Notice>}

        <div className="settings-layout">
          <nav className="settings-nav" aria-label="Settings sections">
            {NAV.map(([key, label, Icon]) => (
              <button key={key} aria-current={tab === key ? "page" : undefined} onClick={() => setTab(key)}>
                <Icon size={15} aria-hidden /> {label}
              </button>
            ))}
          </nav>
          <div className="settings-panels">
            {tab === "general" && (
              <GeneralTab
                draft={draft}
                set={set}
                theme={theme}
                setTheme={setTheme}
                hotkeys={hotkeys.data}
              />
            )}
            {tab === "capture" && (
              <CaptureTab
                draft={draft}
                set={set}
                busy={busy}
                action={action}
                onError={setError}
              />
            )}
            {tab === "restore" && <RestoreTab draft={draft} set={set} />}
            {tab === "data" && (
              <DataTab
                draft={draft}
                set={set}
                info={info}
                dirty={dirty}
                busy={busy}
                verify={verify}
                setVerify={setVerify}
                setRetention={setRetention}
                setDataDialog={setDataDialog}
                clearNotice={() => setNotice(undefined)}
                action={action}
                onError={setError}
              />
            )}
            {tab === "advanced" && (
              <AdvancedTab
                draft={draft}
                set={set}
                info={info}
                busy={busy}
                health={health}
                setHealth={setHealth}
                action={action}
                onError={setError}
              />
            )}

            {dataDialog === "export" && (
              <ExportDialog
                title="Export all workspaces"
                onDone={(r) => setNotice(`${r.message} ${r.path}`)}
                onClose={() => setDataDialog(undefined)}
              />
            )}
            {dataDialog === "import" && (
              <ImportFlow
                onDone={(r) => {
                  if (r.length > 0) onWorkspacesChanged?.();
                  setNotice(
                    r.length === 0
                      ? "Nothing imported."
                      : `Imported ${r.map((w) => `“${w.name}”`).join(", ")}. Imported workspaces must be approved before they can be restored.`,
                  );
                }}
                onClose={() => setDataDialog(undefined)}
              />
            )}
            {retention && (
              <ConfirmDialog
                title="Delete old snapshots?"
                confirmLabel={retention.items.length ? "Delete them" : "Close"}
                danger={retention.items.length > 0}
                action={async () => {
                  if (retention.items.length === 0) return;
                  const done = await api.applyRetention(retention.items);
                  const n = done.items.reduce((sum, i) => sum + i.versions.length, 0);
                  setNotice(`Deleted ${plural(n, "snapshot")}.`);
                }}
                onClose={() => setRetention(undefined)}
              >
                {retention.items.length === 0 ? (
                  <p>Nothing to delete: every snapshot is kept by your rules.</p>
                ) : (
                  <>
                    <p>These snapshots break your rules and would be permanently deleted:</p>
                    <ul className="cleanup-confirm">
                      {retention.items.map((i) => (
                        <li key={i.workspaceId}>
                          <strong>{i.workspace}</strong>: {i.versions.map((v) => `v${v}`).join(", ")}
                        </li>
                      ))}
                    </ul>
                    <p className="muted small">This can't be undone.</p>
                  </>
                )}
              </ConfirmDialog>
            )}
          </div>
        </div>

        {dirty && (
          <div className="savebar" role="region" aria-label="Unsaved changes">
            <span className="muted">You have unsaved changes.</span>
            <div className="actions">
              <button disabled={saving} onClick={() => setDraft(saved)}>
                <RotateCcw size={14} aria-hidden /> Discard
              </button>
              <button className="primary" disabled={saving} onClick={save}>
                {saving ? "Saving…" : "Save changes"}
              </button>
            </div>
          </div>
        )}
      </div>
    </main>
  );
}

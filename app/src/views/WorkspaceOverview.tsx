import { Camera, Clock, GitBranch, Image, Plus, X } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";

import { CaptureReview } from "../components/CaptureReview";
import { DeskPicture } from "../components/DeskPicture";
import { AppIcon, Badge, Kbd, Notice, useToast } from "../components/ui";
import { PICTURES_PRIVATE_BROWSING, PICTURES_WHY } from "../pictures";
import { absoluteTime, captureStatusTone, friendlyAppName, plural, relativeTime } from "../format";
import { useCommand, type AsyncState } from "../hooks";
import {
  api,
  toCommandError,
  type CaptureReport,
  type DeskPreview,
  type SaveMode,
  type SnapshotDetail,
  type WorkspaceSummary,
} from "../ipc/client";

export const statusLabel = { complete: "Complete", partial: "Partial", failed: "Failed" } as const;

/** "Where you left off": the first thing you see when you open a workspace. */
export function Overview({
  snapshot,
  picture,
  canEdit,
  onChoose,
  onRemoveApp,
}: {
  snapshot: SnapshotDetail;
  /** How the desk looked ({@link DeskCard}). */
  picture: ReactNode;
  canEdit: boolean;
  onChoose: () => void;
  onRemoveApp: (applicationId: string) => void;
}) {
  const windows = snapshot.applications.reduce((n, a) => n + a.windowCount, 0);
  const note = snapshot.ownNote;
  const repo = snapshot.repositories[0];
  const dirty = repo ? repo.staged + repo.modified + repo.untracked : 0;

  return (
    <>
      <section className="resume-card" aria-label="Where you left off">
        <span className="eyebrow">Where you left off</span>
        <p className="resume-note">
          {note ?? "No note on this save. Add one when you save or switch away to remember what's next."}
        </p>
        <div className="resume-meta">
          <span title={absoluteTime(snapshot.createdAt)}>
            <Clock size={13} aria-hidden /> Saved {relativeTime(snapshot.createdAt)}
          </span>
          {repo && (
            <span>
              <GitBranch size={13} aria-hidden /> {repo.branch ?? "detached"}
              {dirty > 0 ? ` · ${plural(dirty, "changed file")}` : " · clean"}
            </span>
          )}
          {snapshot.captureStatus !== "complete" && (
            <Badge tone={captureStatusTone[snapshot.captureStatus]}>{statusLabel[snapshot.captureStatus]} save</Badge>
          )}
        </div>
      </section>

      {picture}

      <section className="card">
        <header className="card-header">
          <div>
            <h3>What comes back</h3>
            <p className="muted small num">
              {plural(snapshot.applications.length, "app")}, {plural(windows, "window")} on{" "}
              {plural(snapshot.monitorCount, "monitor")}
            </p>
          </div>
          {canEdit && (
            <button
              className="ghost small"
              onClick={onChoose}
              data-tip="Take apps, tabs, folders or repositories out (saves a new version)"
            >
              Choose what to keep…
            </button>
          )}
        </header>
        <AppList applications={snapshot.applications} onRemove={canEdit ? onRemoveApp : undefined} />
        {snapshot.repositories.length > 0 && (
          <>
            <h4>Repositories</h4>
            <ul className="repos">
              {snapshot.repositories.map((r) => (
                <li key={r.path} className="repo-row">
                  <GitBranch size={14} className="faint" aria-hidden />
                  <span className="mono repo-path" title={r.path}>
                    {r.path}
                  </span>
                  <Badge tone="muted">{r.branch ?? "detached"}</Badge>
                  <span className="muted small">
                    {r.staged} staged, {r.modified} modified, {r.untracked} untracked
                  </span>
                </li>
              ))}
            </ul>
          </>
        )}
      </section>
    </>
  );
}

/** A drawing of `desk`, the version Restore would use now, with the pictures of its windows if there are any. */
export function DeskCard({ workspace, desk }: { workspace: string; desk: AsyncState<DeskPreview | undefined> }) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  // After the drawing, which never waits for them.
  const photos = useCommand(async () => {
    if (!desk.data) return undefined;
    const { version } = desk.data;
    return { version, ...(await api.getDeskPictures(workspace, version)) };
  }, [workspace, desk.data]);
  if (!desk.data && !desk.error) return null;
  const pictures = photos.data?.version === desk.data?.version ? photos.data : undefined;
  const turnOn = async () => {
    setBusy(true);
    try {
      await api.setWindowPictures(true);
      photos.reload();
    } catch (e) {
      toast.show(toCommandError(e).message, { tone: "bad" });
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="card" aria-label="How it looked">
      <header className="card-header">
        <div>
          <h3>How it looked</h3>
          {desk.data && (
            <p className="muted small num">
              Where the windows were in v{desk.data.version}, the version Restore uses now
              {desk.data.fitsDisplays && " because it was saved with the displays you have connected"}
            </p>
          )}
        </div>
      </header>
      {desk.data ? (
        <DeskPicture desk={desk.data} photos={pictures} />
      ) : (
        <p className="muted small">There is no picture: {desk.error!.message}</p>
      )}
      {desk.data && pictures && !pictures.on && (
        <div className="capture gap-top">
          <div className="muted small">
            <p>{PICTURES_WHY}</p>
            <p>{PICTURES_PRIVATE_BROWSING}</p>
          </div>
          <button disabled={busy} onClick={() => void turnOn()}>
            <Image size={15} aria-hidden /> Show real pictures
          </button>
        </div>
      )}
      {desk.data && pictures?.on && !pictures.taken && (
        <p className="muted small">
          There are no pictures of this version. They are taken when ContextFlow saves a workspace, and kept for its
          newest versions. You can turn them off in Settings → Capture.
        </p>
      )}
    </section>
  );
}

/** The applications a version brings back, one row each. */
export function AppList({
  applications,
  className,
  onRemove,
}: {
  applications: SnapshotDetail["applications"];
  className?: string;
  /** Shows a remove button on each row. */
  onRemove?: (applicationId: string) => void;
}) {
  return (
    <ul className={className ? `app-list ${className}` : "app-list"}>
      {applications.map((a) => (
        <li className="app-row" key={a.applicationId}>
          <AppIcon applicationId={a.applicationId} />
          <span className="app-name" title={a.applicationId}>
            {friendlyAppName(a.applicationId)}
          </span>
          <span className="muted small">{appSummary(a)}</span>
          {onRemove && (
            <button
              className="ghost icon"
              aria-label={`Remove ${friendlyAppName(a.applicationId)} from this workspace`}
              data-tip="Stop bringing this back (saves a new version)"
              onClick={() => onRemove(a.applicationId)}
            >
              <X size={14} aria-hidden />
            </button>
          )}
        </li>
      ))}
    </ul>
  );
}

/** "2 windows · 7 tabs · 2 folders": what comes back of one application. */
function appSummary(a: SnapshotDetail["applications"][number]): string {
  return [
    plural(a.windowCount, "window"),
    a.tabCount > 0 && plural(a.tabCount, "tab"),
    a.folderCount > 0 && plural(a.folderCount, "folder"),
  ]
    .filter(Boolean)
    .join(" · ");
}

export function CaptureCard({
  workspace,
  label,
  disabled,
  first,
  youAreIn,
  captureHotkey,
  openKey,
  onOpenKeyHandled,
  onCaptured,
}: {
  workspace: string;
  label: string;
  disabled: boolean;
  /** Nothing is saved yet, so capturing is the main thing to do here. */
  first: boolean;
  /** The other workspace you are in now, if any. */
  youAreIn?: string;
  captureHotkey?: string;
  /** Changes to open the review (the tray's "Capture current…"). */
  openKey?: number;
  onOpenKeyHandled: () => void;
  onCaptured: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [report, setReport] = useState<CaptureReport>();
  const hotkey = captureHotkey;

  useEffect(() => {
    if (openKey !== undefined) {
      setOpen(true);
      onOpenKeyHandled();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [openKey]);

  return (
    <section className="card">
      <div className="capture">
        <div>
          <h3>Save what's open now</h3>
          <p className="muted small">
            {hotkey ? (
              <>
                You choose what goes in. Or press <Kbd>{hotkey}</Kbd> anywhere to save instantly.
              </>
            ) : (
              "You choose what goes in."
            )}
          </p>
        </div>
        <button className={first ? "primary" : undefined} disabled={disabled} onClick={() => setOpen(true)}>
          <Camera size={15} aria-hidden /> Capture…
        </button>
      </div>
      {report && (
        <div className="gap-top">
          <Notice onDismiss={() => setReport(undefined)}>
            Saved v{report.snapshot.version}
            {report.identicalToPrevious && " (identical to the previous version)"}.
            {report.entered && ` ${report.entered}`}
            {report.pinnedVersion !== null && ` Restore still uses pinned v${report.pinnedVersion}.`}
            {report.leftOutWindows > 0 &&
              ` Left out ${plural(report.leftOutWindows, "window")} of other workspaces.`}
            {report.autoPruned.length > 0 && ` Removed ${plural(report.autoPruned.length, "old snapshot")}.`}
          </Notice>
          {report.warnings.length > 0 && (
            <ul className="warnings">
              {report.warnings.map((w) => (
                <li key={w}>{w}</li>
              ))}
            </ul>
          )}
        </div>
      )}
      {open && (
        <CaptureReview
          workspace={workspace}
          label={label}
          youAreIn={first ? youAreIn : undefined}
          onSaved={(r) => {
            setReport(r);
            onCaptured();
          }}
          onClose={() => setOpen(false)}
        />
      )}
    </section>
  );
}

/** Workspaces with browsers only get their tabs back once the extension is connected. */
export function BrowserNotice({ snapshot }: { snapshot: SnapshotDetail }) {
  const hasBrowser = snapshot.applications.some((a) => /^(chrome|msedge)$/i.test(a.applicationId));
  const status = useCommand(
    () => (hasBrowser ? api.getBrowserStatus() : Promise.resolve(undefined)),
    [hasBrowser],
  );
  const connected = status.data?.browsers.some((b) => b.connected);
  if (!hasBrowser || !status.data || connected) return null;
  return (
    <Notice tone="warn">
      Browser tabs aren't being saved yet: the ContextFlow browser extension isn't connected. Set it up in Settings →
      Capture → Browser tabs. Windows still come back without it.
    </Notice>
  );
}

const NEXT_KEY = "contextflow.tip.second";

/**
 * What to do after the first save. ContextFlow only becomes useful with a second
 * workspace, so this stays until there is one (or it is dismissed).
 */
export function NextStep({ switcherHotkey, onNew }: { switcherHotkey?: string; onNew: () => void }) {
  const [hidden, setHidden] = useState(() => localStorage.getItem(NEXT_KEY) === "1");
  if (hidden) return null;
  return (
    <section className="card" aria-label="What to do next">
      <div className="capture">
        <div>
          <h3>Next: save a second workspace</h3>
          <p className="muted small">
            Open the apps, tabs and folders you use for something else. Then press New workspace and tick only those.
            {switcherHotkey && (
              <>
                {" "}
                After that, <Kbd>{switcherHotkey}</Kbd> switches between the two.
              </>
            )}
          </p>
        </div>
        <div className="next-actions">
          <button className="primary" onClick={onNew}>
            <Plus size={15} aria-hidden /> New workspace
          </button>
          <button
            className="ghost icon"
            aria-label="Dismiss"
            data-tip="Dismiss"
            onClick={() => {
              localStorage.setItem(NEXT_KEY, "1");
              setHidden(true);
            }}
          >
            <X size={14} aria-hidden />
          </button>
        </div>
      </div>
    </section>
  );
}

const TIP_KEY = "contextflow.tip.switcher";

/** A one-time pointer to the switcher, the fastest way to use ContextFlow. */
export function SwitcherTip({ switcherHotkey }: { switcherHotkey?: string }) {
  const [hidden, setHidden] = useState(() => localStorage.getItem(TIP_KEY) === "1");
  const hotkey = switcherHotkey;
  if (hidden || !hotkey) return null;
  return (
    <Notice
      tone="muted"
      onDismiss={() => {
        localStorage.setItem(TIP_KEY, "1");
        setHidden(true);
      }}
    >
      Tip: press <Kbd>{hotkey}</Kbd> anywhere in Windows to switch workspaces without opening this window.
    </Notice>
  );
}

/** How a workspace that is being saved says so. (Not saving at all is the switch above them.) */
const SAVE_STYLES: Array<{ mode: SaveMode; title: string; hint: string }> = [
  {
    mode: "notify",
    title: "Tell me when it is saved",
    hint: "A notification says which version, each time.",
  },
  {
    mode: "auto",
    title: "Save quietly",
    hint: "No notification.",
  },
];

/** What happens to this workspace when you switch away from it or leave it. */
export function SaveModeCard({ workspace, onChanged }: { workspace: WorkspaceSummary; onChanged: () => void }) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const choose = async (mode: SaveMode) => {
    if (mode === workspace.saveMode) return;
    setBusy(true);
    try {
      await api.setSaveMode(workspace.id, mode);
      onChanged();
    } catch (e) {
      toast.show(toCommandError(e).message, { tone: "bad" });
    } finally {
      setBusy(false);
    }
  };
  const saving = workspace.saveMode !== "fixed";
  return (
    <section className="card">
      <header className="card-header">
        <h3>When you leave this workspace</h3>
      </header>
      {/* One switch: save changes as you leave, or never (it then always comes
          back as captured, and leaving it says nothing about not saving). */}
      <label className="toggle">
        <input
          type="checkbox"
          role="switch"
          aria-label="Save this workspace when I leave it"
          checked={saving}
          disabled={busy}
          onChange={(e) => void choose(e.target.checked ? "auto" : "fixed")}
        />
        <span>
          Save this workspace when I leave it
          <span className="muted small block">
            {saving
              ? "Your layout is kept up to date as you switch away, so it comes back the way you left it."
              : "Off: it always comes back exactly as you captured it. Leaving it never saves anything or shows a message. Capture again to change it."}
          </span>
        </span>
      </label>
      {saving && (
        <div className="choice-list" role="radiogroup" aria-label="How a save is reported">
          {SAVE_STYLES.map((o) => (
            <label key={o.mode} className="choice">
              <input
                type="radio"
                name={`save-mode-${workspace.id}`}
                checked={workspace.saveMode === o.mode}
                disabled={busy}
                onChange={() => void choose(o.mode)}
              />
              <span>
                <span className="choice-title">{o.title}</span>
                <span className="choice-hint">{o.hint}</span>
              </span>
            </label>
          ))}
        </div>
      )}
    </section>
  );
}

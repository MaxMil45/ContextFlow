import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";

import {
  api,
  toCommandError,
  type CleanupRuleEntry,
  type CommandEntry,
  type CommandError,
  type DeleteOutcome,
  type OpenedEntry,
  type TrustReview,
  type WorkspaceSummary,
  type WorkspaceUpdate,
} from "../ipc/client";
import { plural } from "../format";
import { HotkeyField } from "./settingsControls";
import { ErrorBanner, Notice, Spinner } from "./ui";
import { useCommand } from "../hooks";

const FOCUSABLE = 'a[href], button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), summary, [tabindex]:not([tabindex="-1"])';

/**
 * A centred dialog over a dimmed backdrop. Escape and a backdrop click close it,
 * Tab stays inside it, focus moves in when it opens and returns to whatever
 * opened it when it closes.
 */
export function Modal({
  title,
  onClose,
  busy = false,
  children,
}: {
  title: string;
  onClose: () => void;
  busy?: boolean;
  children: ReactNode;
}) {
  const box = useRef<HTMLDivElement>(null);
  // Callers pass inline handlers; keep the latest without re-running the focus logic.
  const latest = useRef({ onClose, busy });
  latest.current = { onClose, busy };

  // Runs once per dialog: remember the opener, take focus, give it back afterwards.
  useEffect(() => {
    const opener = document.activeElement as HTMLElement | null;
    const el = box.current;
    // Never auto-focus destructive `.danger-fill` buttons so pressing Enter or
    // Space immediately after opening a confirmation cannot delete data.
    (el?.querySelector<HTMLElement>("input:not([type=checkbox]), button.primary") ??
      el?.querySelector<HTMLElement>(FOCUSABLE))?.focus();
    return () => opener?.focus?.();
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Escape while an input method is composing cancels that, not the dialog.
      if (e.isComposing) return;
      // While a shortcut is being recorded, every key belongs to its box.
      if ((e.target as Element | null)?.closest?.(".hotkey-box.recording")) return;
      if (e.key === "Escape" && !latest.current.busy) {
        e.stopPropagation();
        latest.current.onClose();
      }
      if (e.key === "Tab" && box.current) {
        const items = [...box.current.querySelectorAll<HTMLElement>(FOCUSABLE)];
        if (!items.length) return;
        const first = items[0]!;
        const last = items[items.length - 1]!;
        // A button that was disabled while working drops the focus to the page.
        if (!box.current.contains(document.activeElement)) {
          (e.shiftKey ? last : first).focus();
          e.preventDefault();
        } else if (e.shiftKey && document.activeElement === first) {
          last.focus();
          e.preventDefault();
        } else if (!e.shiftKey && document.activeElement === last) {
          first.focus();
          e.preventDefault();
        }
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, []);

  return (
    <div
      className="backdrop"
      onMouseDown={(e) => e.target === e.currentTarget && !busy && onClose()}
    >
      <div className="modal" role="dialog" aria-modal="true" aria-label={title} ref={box}>
        <h2>{title}</h2>
        {children}
      </div>
    </div>
  );
}

/** Runs `action`, keeps the dialog open and shows the error if it fails. */
function useAction(onDone: () => void) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<CommandError>();
  async function run(action: () => Promise<unknown>) {
    setBusy(true);
    setError(undefined);
    try {
      await action();
      onDone();
    } catch (e) {
      setError(toCommandError(e));
      setBusy(false);
    }
  }
  return { busy, error, run };
}

export function ConfirmDialog({
  title,
  children,
  confirmLabel,
  danger = false,
  disabled = false,
  action,
  onClose,
}: {
  title: string;
  children: ReactNode;
  confirmLabel: string;
  danger?: boolean;
  /** The confirm button can't be pressed yet (the form isn't complete). */
  disabled?: boolean;
  action: () => Promise<unknown>;
  onClose: () => void;
}) {
  const { busy, error, run } = useAction(onClose);
  return (
    <Modal title={title} onClose={onClose} busy={busy}>
      <div className="modal-body">{children}</div>
      {error && <ErrorBanner error={error} />}
      <div className="modal-actions">
        <button onClick={onClose} disabled={busy}>
          Cancel
        </button>
        <button
          className={danger ? "danger-fill" : "primary"}
          disabled={busy || disabled}
          onClick={() => run(action)}
        >
          {busy ? "Working…" : confirmLabel}
        </button>
      </div>
    </Modal>
  );
}

/** Name, description and shortcut together. A rename also renames the desktop icon. */
export function EditWorkspaceDialog({
  workspace,
  onSaved,
  onClose,
}: {
  workspace: WorkspaceSummary;
  onSaved: (update: WorkspaceUpdate) => void;
  onClose: () => void;
}) {
  const [name, setName] = useState(workspace.name);
  const [description, setDescription] = useState(workspace.description ?? "");
  const savedHotkey = workspace.hotkey ?? "";
  const [hotkey, setHotkey] = useState(savedHotkey);
  const status = useCommand(() => api.getHotkeyStatus(), []);
  const problem = status.data?.workspaces.find((w) => w.workspaceId === workspace.id)?.message;
  const { busy, error, run } = useAction(onClose);
  const unchanged =
    name.trim() === workspace.name &&
    description.trim() === (workspace.description ?? "") &&
    hotkey === savedHotkey;
  const tooLong = description.trim().length > 500;

  function submit(e: FormEvent) {
    e.preventDefault();
    if (unchanged || !name.trim() || tooLong) return;
    void run(async () =>
      onSaved(
        await api.updateWorkspace(
          workspace.id,
          name.trim(),
          description.trim() || null,
          hotkey === savedHotkey ? undefined : hotkey,
        ),
      ),
    );
  }

  return (
    <Modal title="Edit workspace" onClose={onClose} busy={busy}>
      <form className="modal-body" onSubmit={submit}>
        <label className="field">
          <span className="field-label">Name</span>
          <input
            className="wide"
            value={name}
            onChange={(e) => setName(e.target.value)}
            maxLength={120}
            disabled={busy}
            onFocus={(e) => e.currentTarget.select()}
          />
        </label>
        <label className="field">
          <span className="field-label">Description</span>
          <input
            className="wide"
            value={description}
            onChange={(e) => setDescription(e.target.value)}
            placeholder="What this workspace is for (optional)"
            disabled={busy}
          />
          {tooLong && <span className="small" style={{ color: "var(--bad)" }}>At most 500 characters.</span>}
        </label>
        <div className="field">
          <span className="field-label">Shortcut</span>
          <HotkeyField value={hotkey} label="Shortcut" reset={null} onChange={setHotkey} disabled={busy} />
          <span className="muted small">
            Press it anywhere in Windows to switch to this workspace, as if you had chosen it in the switcher.
            {!workspace.isTrusted && " It works once you have approved the workspace."}
            {workspace.isArchived && " It works once the workspace is out of the archive."}
          </span>
          {problem && hotkey === savedHotkey && <Notice tone="warn">{problem}</Notice>}
        </div>
        <p className="muted small">Snapshots, the pinned version and its desktop icon are kept.</p>
        {error && <ErrorBanner error={error} />}
        <div className="modal-actions">
          <button type="button" onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <button type="submit" className="primary" disabled={busy || unchanged || !name.trim() || tooLong}>
            {busy ? "Saving…" : "Save"}
          </button>
        </div>
      </form>
    </Modal>
  );
}

/** One group of things an imported workspace would open (nothing is shown when empty). */
function TrustGroup({ title, items }: { title: string; items: OpenedEntry[] }) {
  if (items.length === 0) return null;
  return (
    <>
      <div className="trust-heading muted small">{title}</div>
      {items.map((o) => (
        <div className="program" key={`${o.applicationId}|${o.target}`}>
          <div className="mono">
            {o.target}
            {o.network && <span className="trust-unc"> network</span>}
          </div>
          <div className="muted small">
            {o.applicationId && `${o.applicationId}, `}in {o.versions.map((v) => `v${v}`).join(", ")}
          </div>
        </div>
      ))}
    </>
  );
}

/** The start or stop commands of a workspace from a backup (nothing is shown when there are none). */
function TrustCommands({ title, items }: { title: string; items: CommandEntry[] }) {
  if (items.length === 0) return null;
  return (
    <>
      <div className="trust-heading muted small">{title}</div>
      {items.map((c, i) => (
        <div className="program" key={i}>
          <div className="mono">{c.program}</div>
          {c.arguments && <div className="muted small mono">arguments: {c.arguments}</div>}
          {c.folder && <div className="muted small mono">working folder: {c.folder}</div>}
        </div>
      ))}
    </>
  );
}

/** The Focus rules (programs closed on entering or leaving) of a workspace from a backup. */
function TrustCleanup({ title, items }: { title: string; items: CleanupRuleEntry[] }) {
  if (items.length === 0) return null;
  return (
    <>
      <div className="trust-heading muted small">{title}</div>
      {items.map((r, i) => (
        <div className="program" key={i}>
          <div className="mono">
            {r.process}
            {r.force && <span className="trust-unc"> force close</span>}
          </div>
          <div className="muted small">
            {r.force
              ? "Force close (ends the program if it stays open; unsaved work can be lost)"
              : "Close nicely"}
          </div>
        </div>
      ))}
    </>
  );
}

/**
 * Review and approve an imported workspace. Approval lets it start every
 * program listed here (from any of its snapshots), so they are all shown.
 */
export function TrustDialog({
  workspace,
  name,
  onApproved,
  onClose,
}: {
  /** The workspace id. */
  workspace: string;
  name: string;
  onApproved: () => void;
  onClose: () => void;
}) {
  const [review, setReview] = useState<TrustReview>();
  const [loadError, setLoadError] = useState<CommandError>();
  const [networkOk, setNetworkOk] = useState(false);
  const { busy, error, run } = useAction(onClose);
  const usesNetwork = (review?.networkPaths.length ?? 0) > 0;

  useEffect(() => {
    api
      .getTrustReview(workspace)
      .then(setReview)
      .catch((e) => setLoadError(toCommandError(e)));
  }, [workspace]);

  return (
    <Modal title="Approve imported workspace" onClose={onClose} busy={busy}>
      <p>
        <strong>{review?.workspace ?? name}</strong> came from a file. If you approve it, restoring can start these
        programs on this computer. Approve it only if you recognise all of them.
      </p>
      {loadError && <ErrorBanner error={loadError} />}
      {!review && !loadError && <Spinner label="Reading the workspace…" />}
      {review && review.networkPaths.length > 0 && (
        <div className="banner banner-warn" role="alert">
          <div>
            <strong>This workspace uses network paths.</strong> A network path (starting{" "}
            <span className="mono">\\</span>) can run a program that lives on another computer,
            and opening one can send this computer's sign-in details to it. Approve only if you
            trust where this workspace came from.
            <ul className="trust-network">
              {review.networkPaths.map((w) => (
                <li className="mono" key={w}>
                  {w}
                </li>
              ))}
            </ul>
          </div>
        </div>
      )}
      {review && review.cleanup.some((r) => r.force) && (
        <div className="banner banner-warn" role="alert">
          <div>
            <strong>This workspace has Focus rules that force-close programs.</strong> Force close ends a
            program if it doesn't close when asked, and unsaved work in it can be lost.
          </div>
        </div>
      )}
      {review && (
        <div className="program-list">
          {review.programs.length === 0 && review.commands.length === 0 && review.cleanup.length === 0 && (
            <p className="muted">It doesn't start any programs.</p>
          )}
          {review.programs.map((p) => (
            <div
              className="program"
              key={`${p.applicationId}|${p.executablePath}|${p.arguments}|${p.workingDirectory ?? ""}|${p.aumid ?? ""}`}
            >
              <div className="mono">{p.executablePath}</div>
              {p.startsInstead && <div>Starts instead: <code>{p.startsInstead}</code></div>}
              {p.aumid && <div className="muted small mono">Store package: {p.aumid}</div>}
              {p.arguments && <div className="muted small mono">arguments: {p.arguments}</div>}
              {p.workingDirectory && (
                <div className="muted small mono">working folder: {p.workingDirectory}</div>
              )}
              <div className="muted small">in {p.versions.map((v) => `v${v}`).join(", ")}</div>
            </div>
          ))}
          <TrustCommands title="Commands it would run when you enter it" items={review.commands.filter((c) => !c.onLeave)} />
          <TrustCommands title="Commands it would run when you leave it" items={review.commands.filter((c) => c.onLeave)} />
          <TrustCleanup title="Focus rules when you enter it" items={review.cleanup.filter((r) => !r.onLeave)} />
          <TrustCleanup title="Focus rules when you leave it" items={review.cleanup.filter((r) => r.onLeave)} />
          <TrustGroup title="Folders, projects and files it would open" items={review.opened} />
          <TrustGroup title="Web addresses it would open" items={review.addresses} />
          <TrustGroup title="Git repositories it would look at" items={review.repos} />
        </div>
      )}
      {usesNetwork && (
        <label className="check">
          <input type="checkbox" checked={networkOk} onChange={(e) => setNetworkOk(e.target.checked)} />
          <span>I trust where this workspace came from and allow its network paths</span>
        </label>
      )}
      {error && <ErrorBanner error={error} />}
      <div className="modal-actions">
        <button onClick={onClose} disabled={busy}>
          Cancel
        </button>
        <button
          className="primary"
          disabled={busy || !review || (usesNetwork && !networkOk)}
          onClick={() =>
            run(async () => {
              await api.approveWorkspace(workspace, usesNetwork && networkOk);
              onApproved();
            })
          }
        >
          {busy ? "Approving…" : "Approve"}
        </button>
      </div>
    </Modal>
  );
}

/** Delete a workspace, and optionally its desktop icon(s). */
export function DeleteWorkspaceDialog({
  workspace,
  name,
  snapshotCount,
  onDeleted,
  onClose,
}: {
  /** The workspace id. */
  workspace: string;
  name: string;
  snapshotCount: number;
  /** Called after a successful delete; `outcome.shortcutError` may still be set. */
  onDeleted: (outcome: DeleteOutcome) => void;
  onClose: () => void;
}) {
  const [shortcuts, setShortcuts] = useState<string[]>();
  const [alsoShortcuts, setAlsoShortcuts] = useState(true);
  const [exportFirst, setExportFirst] = useState(false);
  /** The lookup failed or is taking too long: delete without it. */
  const [unknown, setUnknown] = useState(false);
  const { busy, error, run } = useAction(onClose);

  useEffect(() => {
    // Not being able to look is not a reason to block the dialog.
    const timer = window.setTimeout(() => setUnknown(true), 5000);
    api
      .getWorkspaceShortcuts(workspace)
      .then((found) => {
        setShortcuts(found);
        setUnknown(false);
      })
      .catch(() => setUnknown(true))
      .finally(() => window.clearTimeout(timer));
    return () => window.clearTimeout(timer);
  }, [workspace]);

  const fileName = (p: string) => p.split("\\").pop() ?? p;

  return (
    <Modal title={`Delete "${name}"?`} onClose={onClose} busy={busy}>
      <div className="modal-body">
        <p>
          {snapshotCount > 0
            ? `This permanently deletes the workspace and its ${plural(snapshotCount, "snapshot")}.`
            : "This permanently deletes the workspace."}{" "}
          It can't be undone.
        </p>
        {shortcuts && shortcuts.length > 0 ? (
          <label className="check">
            <input
              type="checkbox"
              checked={alsoShortcuts}
              onChange={(e) => setAlsoShortcuts(e.target.checked)}
              disabled={busy}
            />
            <span>
              Also move its desktop {shortcuts.length === 1 ? "icon" : "icons"} to the Recycle Bin (
              {shortcuts.map(fileName).join(", ")})
            </span>
          </label>
        ) : (
          <p className="muted small">
            To keep the workspace but hide it, archive it instead.
          </p>
        )}
        {unknown && (
          <p className="muted small">
            Couldn't check for desktop icons. Any it has will stay on the desktop and stop working.
          </p>
        )}
        {snapshotCount > 0 && (
          <label className="check">
            <input
              type="checkbox"
              checked={exportFirst}
              onChange={(e) => setExportFirst(e.target.checked)}
              disabled={busy}
            />
            <span>Export a copy to a file first</span>
          </label>
        )}
        {shortcuts && shortcuts.length > 0 && !alsoShortcuts && (
          <p className="muted small">The icon will stop working; you'd need to delete it yourself.</p>
        )}
      </div>
      {error && <ErrorBanner error={error} />}
      <div className="modal-actions">
        <button onClick={onClose} disabled={busy}>
          Cancel
        </button>
        <button
          className="danger-fill"
          // Not before the icons are known, or they would be left behind unasked.
          disabled={busy || (!shortcuts && !unknown)}
          onClick={() =>
            run(async () => {
              if (exportFirst) {
                // Cancelling the save dialog cancels the delete too.
                const saved = await api.exportWorkspaces([workspace]);
                if (!saved) throw { code: "conflict", message: "Not deleted: the export was cancelled." };
              }
              onDeleted(await api.deleteWorkspace(workspace, alsoShortcuts && !!shortcuts?.length));
            })
          }
        >
          {busy ? "Deleting…" : "Delete workspace"}
        </button>
      </div>
    </Modal>
  );
}

/** Name a new workspace; optionally review and save what is open right now into it. */
export function NewWorkspaceDialog({
  onCreated,
  onClose,
}: {
  onCreated: (workspace: WorkspaceSummary, captureNow: boolean) => void;
  onClose: () => void;
}) {
  const [name, setName] = useState("");
  const [captureNow, setCaptureNow] = useState(true);
  const { busy, error, run } = useAction(onClose);

  function submit(e: FormEvent) {
    e.preventDefault();
    if (!name.trim()) return;
    void run(async () => onCreated(await api.createWorkspace(name.trim()), captureNow));
  }

  return (
    <Modal title="New workspace" onClose={onClose} busy={busy}>
      <form className="modal-body" onSubmit={submit}>
        <input
          className="wide"
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="e.g. University project"
          aria-label="Workspace name"
          maxLength={120}
          disabled={busy}
        />
        <label className="check">
          <input
            type="checkbox"
            checked={captureNow}
            onChange={(e) => setCaptureNow(e.target.checked)}
            disabled={busy}
          />
          <span>Save the apps I have open now into it</span>
        </label>
        <p className="muted small">
          {captureNow
            ? "You'll choose which windows, tabs and folders go in before anything is saved."
            : "It starts empty. Arrange your apps later and capture when you're ready."}
        </p>
        {error && <ErrorBanner error={error} />}
        <div className="modal-actions">
          <button type="button" onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <button type="submit" className="primary" disabled={busy || !name.trim()}>
            {busy ? "Creating…" : captureNow ? "Create and review" : "Create"}
          </button>
        </div>
      </form>
    </Modal>
  );
}

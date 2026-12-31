import { Clock, History } from "lucide-react";

import { plural, relativeTime } from "../format";
import { useCommand } from "../hooks";
import { api, type WorkspaceSummary } from "../ipc/client";
import { Modal } from "./dialogs";
import { SkeletonText } from "./ui";

/** After a restart: offer to bring back the workspace you were in, once. */
export function ResumeDialog({
  workspace,
  onResume,
  onClose,
}: {
  workspace: WorkspaceSummary;
  onResume: () => void;
  onClose: () => void;
}) {
  // What "Bring it back" restores: the pinned version, if there is one.
  const pinned = workspace.pinnedVersion ?? undefined;
  const snapshot = useCommand(() => api.getSnapshot(workspace.id, pinned), [workspace.id, pinned]);
  const note = snapshot.data?.ownNote;
  return (
    <Modal title="Pick up where you left off?" onClose={onClose}>
      <div className="modal-body">
        <p>
          ContextFlow didn't close normally last time (Windows restarted, or it stopped unexpectedly). You were in{" "}
          <strong>{workspace.name}</strong>.
        </p>
        {snapshot.loading && !snapshot.data && <SkeletonText lines={2} />}
        {snapshot.data && (
          <section className="resume-card">
            <span className="eyebrow">
              <History size={12} aria-hidden /> {pinned === undefined ? "Its last save" : `Its pinned version (v${pinned})`}
            </span>
            <p className="resume-note">{note ?? "No note was saved with it."}</p>
            <div className="resume-meta">
              <span>
                <Clock size={13} aria-hidden /> Saved {relativeTime(snapshot.data.createdAt)}
              </span>
              <span>{plural(snapshot.data.applications.length, "app")}</span>
            </div>
          </section>
        )}
      </div>
      <div className="modal-actions">
        <button onClick={onClose}>Not now</button>
        <button className="primary" onClick={onResume}>
          Bring it back
        </button>
      </div>
    </Modal>
  );
}

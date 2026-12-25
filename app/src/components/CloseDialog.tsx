import { useState } from "react";

import { api } from "../ipc/client";
import { Modal } from "./dialogs";

/** The first time the window is closed: keep running in the tray, or quit? Asked once. */
export function CloseDialog({ switcherHotkey, onClose }: { switcherHotkey?: string; onClose: () => void }) {
  const [busy, setBusy] = useState(false);
  const answer = (keepRunning: boolean | null) => {
    setBusy(true);
    // The window goes with the answer. If it doesn't, don't leave the question in the way.
    void api
      .answerCloseQuestion(keepRunning)
      .catch(() => {})
      .finally(onClose);
  };
  return (
    <Modal title="Keep ContextFlow running?" onClose={() => answer(null)} busy={busy}>
      <div className="modal-body">
        <p>
          {switcherHotkey ? <strong>{switcherHotkey}</strong> : "Switching from the tray"} and the automatic saves only
          work while ContextFlow is running. It can stay in the tray, next to the clock, with this window closed.
        </p>
        <p className="muted small">You're asked this once. You can change it in Settings → General.</p>
      </div>
      <div className="modal-actions">
        <button onClick={() => answer(false)} disabled={busy}>
          Quit
        </button>
        <button className="primary" onClick={() => answer(true)} disabled={busy}>
          Keep running
        </button>
      </div>
    </Modal>
  );
}

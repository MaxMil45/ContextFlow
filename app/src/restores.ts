import { useEffect, useRef, useState } from "react";

import { api, toCommandError, type CommandError, type RestoreReport } from "./ipc/client";

/** What to run: a restore, a switch, a preview, or a report to show. */
export type RestoreRun = {
  dryRun: boolean;
  mode: "restore" | "switch";
  version?: number;
  /** Restore only these programs (a retry). */
  only?: string[];
  key: number;
  /** Already finished elsewhere (the switcher): just show it. */
  report?: RestoreReport;
  /** A note for the workspace being left. */
  leaveNote?: string;
  /** The workspace that must still be active when the switch starts. */
  expectedFrom?: string;
};

export type Restore = RestoreRun & {
  /** The workspace's name when it started. */
  label: string;
  /** Progress so far. */
  lines: string[];
  error?: CommandError;
  cancelling: boolean;
};

export const isRunning = (r: Restore) => !r.report && !r.error;

/**
 * The restores by workspace id, each kept until it is closed. Held by the app
 * shell, so one keeps running, and keeps its progress and result, while its
 * page isn't showing.
 */
export function useRestores(onFinished: (workspaceId: string, restore: Restore) => void) {
  const [runs, setRuns] = useState<Record<string, Restore>>({});
  // Read and written at once, so asking twice (StrictMode) starts only once.
  const now = useRef(runs);
  const finished = useRef(onFinished);
  finished.current = onFinished;

  const put = (id: string, run: Restore | undefined) => {
    const next = { ...now.current };
    if (run) next[id] = run;
    else delete next[id];
    now.current = next;
    setRuns(next);
  };
  /** Change the run with this key, unless it was closed or replaced since. */
  const change = (id: string, key: number, to: (r: Restore) => Partial<Restore>) => {
    const run = now.current[id];
    if (run?.key !== key) return undefined;
    const next = { ...run, ...to(run) };
    put(id, next);
    return next;
  };

  // One listener for as long as the app is open, so no line is missed.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    api
      .onRestoreProgress((p) => {
        const run = now.current[p.workspace];
        if (!disposed && run && isRunning(run)) change(p.workspace, run.key, (r) => ({ lines: [...r.lines, p.message] }));
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
    // Everything it touches is a ref or a state setter.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const start = (id: string, label: string, run: RestoreRun) => {
    if (now.current[id]?.key === run.key) return;
    put(id, { ...run, label, lines: [], cancelling: false });
    if (run.report) return;
    const { dryRun, mode, version, only, leaveNote, expectedFrom, key } = run;
    const request = { workspace: id, version, dryRun, only, leaveNote, expectedFrom };
    void (async () => {
      let result: Pick<Restore, "report" | "error">;
      try {
        result = {
          report: await (mode === "switch" && !dryRun && !only ? api.switchWorkspace(request) : api.restore(request)),
        };
      } catch (e) {
        result = { error: toCommandError(e) };
      }
      const done = change(id, key, () => result);
      if (done) finished.current(id, done);
    })();
  };

  const cancel = (id: string) => {
    const run = now.current[id];
    if (!run) return;
    change(id, run.key, () => ({ cancelling: true }));
    void api.cancelRestore().catch(() => {});
  };

  const close = (id: string) => put(id, undefined);

  /** Previews are dropped when their page is left. */
  const dropPreviews = (showing: string | undefined) => {
    for (const [id, run] of Object.entries(now.current)) {
      if (run.dryRun && id !== showing) put(id, undefined);
    }
  };

  return { runs, start, cancel, close, dropPreviews };
}

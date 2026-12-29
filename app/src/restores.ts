import { useEffect, useRef, useState } from "react";

import { api, toCommandError, type CommandError, type OutsideRestore, type RestoreReport } from "./ipc/client";
import type { WaitingWindow } from "./bindings/WaitingWindow";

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
  /** Park and switch: the workspace to put aside for Resume once it is left. */
  park?: string;
};

export type Restore = RestoreRun & {
  /** The workspace's name when it started. */
  label: string;
  /** Progress so far. */
  lines: string[];
  error?: CommandError;
  cancelling: boolean;
  /** The windows it is waiting for, once nothing else is left to do. */
  waiting: WaitingWindow[];
  /** Asked to finish without them. */
  finishing: boolean;
  /** Started from the switcher, a desktop icon or the command line, and shown only while it runs. */
  outside?: boolean;
};

export const isRunning = (r: Restore) => !r.report && !r.error;

/**
 * The restores by workspace id, each kept until it is closed. Held by the app
 * shell, so one keeps running, and keeps its progress and result, while its
 * page isn't showing.
 */
export function useRestores(
  onFinished: (workspaceId: string, restore: Restore) => void,
  /** A switch to `to` began outside this window, and these workspaces' results went away for it. */
  onSwitchedAway: (to: string, dropped: string[]) => void,
) {
  const [runs, setRuns] = useState<Record<string, Restore>>({});
  // Read and written at once, so asking twice (StrictMode) starts only once.
  const now = useRef(runs);
  const finished = useRef(onFinished);
  finished.current = onFinished;
  const switchedAway = useRef(onSwitchedAway);
  switchedAway.current = onSwitchedAway;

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

  /** You are switching to workspace `to`: what became of the restores before is no longer about this desk. */
  const dropResults = (to: string) => {
    const old = Object.keys(now.current).filter((id) => id !== to && !isRunning(now.current[id]!));
    old.forEach((id) => put(id, undefined));
    return old;
  };

  const outsideKey = useRef(0);
  /** Show the restore running outside this window as it is now; `null` when there is none (any more). */
  const showOutside = (at: OutsideRestore | null) => {
    for (const [id, run] of Object.entries(now.current)) {
      if (run.outside && isRunning(run) && id !== at?.workspace) put(id, undefined);
    }
    if (!at) return;
    const { workspace: id, label, lines, waiting } = at;
    const run = now.current[id];
    if (run?.outside && isRunning(run)) {
      const same = JSON.stringify(waiting) === JSON.stringify(run.waiting);
      change(id, run.key, () => ({ lines, waiting, finishing: run.finishing && same }));
    } else {
      // Counted down, so it is never the key of a run started here.
      const key = --outsideKey.current;
      put(id, {
        dryRun: false, mode: "switch", key, label, lines, waiting, cancelling: false, finishing: false, outside: true,
      });
      switchedAway.current(id, dropResults(id));
    }
  };

  // One listener for as long as the app is open, so no line is missed.
  useEffect(() => {
    let disposed = false;
    const unlisten: (() => void)[] = [];
    const update = (id: string, to: (r: Restore) => Partial<Restore>) => {
      const run = now.current[id];
      if (!disposed && run && isRunning(run)) change(id, run.key, to);
    };
    let heard = false;
    const listeners = [
      api.onRestoreProgress((p) => update(p.workspace, (r) => ({ lines: [...r.lines, p.message] }))),
      api.onRestoreWaiting((w) => update(w.workspace, () => ({ waiting: w.windows, finishing: false }))),
      api.onOutsideRestore((at) => {
        heard = true;
        if (!disposed) showOutside(at);
      }),
    ];
    // This window may open halfway through one. What an event says is newer.
    void listeners[2]!
      .then(() => api.outsideRestore())
      .then((at) => {
        if (!disposed && !heard) showOutside(at);
      })
      .catch(() => {});
    for (const listening of listeners) {
      listening
        .then((fn) => {
          if (disposed) fn();
          else unlisten.push(fn);
        })
        .catch(() => {});
    }
    return () => {
      disposed = true;
      unlisten.forEach((fn) => fn());
    };
    // Everything it touches is a ref or a state setter.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const start = (id: string, label: string, run: RestoreRun) => {
    if (now.current[id]?.key === run.key) return;
    // Not for a preview, or a second try of a few programs: you stay where you are.
    if (!run.dryRun && !run.only) dropResults(id);
    put(id, { ...run, label, lines: [], cancelling: false, waiting: [], finishing: false });
    if (run.report) return;
    const { dryRun, mode, version, only, leaveNote, park, key } = run;
    const request = { workspace: id, version, dryRun, only, leaveNote, park };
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

  const finish = (id: string) => {
    const run = now.current[id];
    if (!run || run.finishing) return;
    change(id, run.key, () => ({ finishing: true }));
    void api.finishRestore().catch(() => change(id, run.key, () => ({ finishing: false })));
  };

  const close = (id: string) => put(id, undefined);

  /** Previews are dropped when their page is left. */
  const dropPreviews = (showing: string | undefined) => {
    for (const [id, run] of Object.entries(now.current)) {
      if (run.dryRun && id !== showing) put(id, undefined);
    }
  };

  return { runs, start, cancel, finish, close, dropPreviews };
}

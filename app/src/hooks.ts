import { useCallback, useEffect, useRef, useState } from "react";

import { toCommandError, type CommandError } from "./ipc/client";

export type AsyncState<T> = {
  data: T | undefined;
  error: CommandError | undefined;
  loading: boolean;
  reload: () => void;
};

/**
 * Load data from a command and reload on demand. A response that arrives after
 * a newer request was started is dropped, so fast switching never shows stale data.
 */
export function useCommand<T>(load: () => Promise<T>, deps: unknown[]): AsyncState<T> {
  const [data, setData] = useState<T>();
  const [error, setError] = useState<CommandError>();
  const [loading, setLoading] = useState(true);
  const [tick, setTick] = useState(0);
  const seq = useRef(0);

  useEffect(() => {
    const id = ++seq.current;
    setLoading(true);
    load()
      .then((d) => {
        if (id !== seq.current) return;
        setData(d);
        setError(undefined);
      })
      .catch((e) => {
        if (id !== seq.current) return;
        setData(undefined);
        setError(toCommandError(e));
      })
      .finally(() => {
        if (id === seq.current) setLoading(false);
      });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [...deps, tick]);

  const reload = useCallback(() => setTick((t) => t + 1), []);
  return { data, error, loading, reload };
}

/**
 * Edit loaded data that is saved whole: each change shows at once and is
 * written after the one before it finishes, so two quick edits never race
 * and the second never overwrites the first with older data. Once the last
 * write is done the data is loaded again.
 */
export function useQueuedSave<T>(
  loaded: AsyncState<T>,
  write: (next: T) => Promise<unknown>,
  onError: (e: unknown) => void,
): { data: T | undefined; save: (next: T) => Promise<boolean>; saving: boolean; revision: number } {
  const [draft, setDraft] = useState<T>();
  // Writes not finished yet, and how many batches of writes have finished:
  // what depends on the saved data (a preview) waits for and follows them.
  const [saving, setSaving] = useState(false);
  const [revision, setRevision] = useState(0);
  const chain = useRef<Promise<unknown>>(Promise.resolve());
  const pending = useRef(0);
  // What was loaded again replaces the draft (unless more edits are on the way).
  useEffect(() => {
    if (pending.current === 0) setDraft(undefined);
  }, [loaded.data]);
  const save = (next: T) => {
    setDraft(next);
    pending.current++;
    setSaving(true);
    const run = chain.current.then(() => write(next));
    chain.current = run.catch(() => undefined);
    // Resolves to whether the write worked (a failure also goes to `onError`).
    return run.then(
      () => true,
      (e) => {
        onError(e);
        return false;
      },
    ).finally(() => {
      if (--pending.current === 0) {
        setSaving(false);
        setRevision((r) => r + 1);
        loaded.reload();
      }
    });
  };
  return { data: draft ?? loaded.data, save, saving, revision };
}

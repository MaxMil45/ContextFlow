import { Eye, EyeOff, KeyRound, Trash2 } from "lucide-react";
import { useEffect, useState, type FormEvent } from "react";

import { useCommand } from "../hooks";
import { api, toCommandError, type EnvEntryDto } from "../ipc/client";
import { ErrorBanner, SkeletonText } from "./ui";

/**
 * Per-workspace environment variables (in the Focus rules tab).
 * Values are never loaded into the UI until explicitly revealed per row.
 */
export function EnvSection({ workspace, trusted }: { workspace: string; trusted: boolean }) {
  const loaded = useCommand(() => api.getWorkspaceEnv(workspace), [workspace]);
  const [entries, setEntries] = useState<EnvEntryDto[]>();
  const [revealed, setRevealed] = useState<Record<string, string>>({});
  const [name, setName] = useState("");
  const [value, setValue] = useState("");
  const [showDraft, setShowDraft] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();

  useEffect(() => {
    setEntries(loaded.data);
  }, [loaded.data]);

  useEffect(() => {
    setRevealed({});
    setName("");
    setValue("");
    setShowDraft(false);
    setError(undefined);
  }, [workspace]);

  const list = entries ?? loaded.data ?? [];

  async function toggleReveal(varName: string) {
    setError(undefined);
    if (varName in revealed) {
      setRevealed((prev) => {
        const next = { ...prev };
        delete next[varName];
        return next;
      });
      return;
    }
    try {
      const plain = await api.revealWorkspaceEnvValue(workspace, varName);
      setRevealed((prev) => ({ ...prev, [varName]: plain }));
    } catch (e) {
      setError(toCommandError(e).message);
    }
  }

  async function save(e: FormEvent) {
    e.preventDefault();
    const trimmed = name.trim();
    if (!trimmed) return;
    setBusy(true);
    setError(undefined);
    try {
      const next = await api.setWorkspaceEnvVar(workspace, trimmed, value);
      setEntries(next);
      setRevealed((prev) => {
        const copy = { ...prev };
        for (const key of Object.keys(copy)) {
          if (key.toUpperCase() === trimmed.toUpperCase()) delete copy[key];
        }
        return copy;
      });
      setName("");
      setValue("");
      setShowDraft(false);
    } catch (e) {
      setError(toCommandError(e).message);
    } finally {
      setBusy(false);
    }
  }

  async function remove(varName: string) {
    setBusy(true);
    setError(undefined);
    try {
      const next = await api.removeWorkspaceEnvVar(workspace, varName);
      setEntries(next);
      setRevealed((prev) => {
        const copy = { ...prev };
        delete copy[varName];
        return copy;
      });
    } catch (e) {
      setError(toCommandError(e).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="card">
      <header className="card-header">
        <div>
          <h3>
            <KeyRound size={15} aria-hidden /> Environment variables
          </h3>
          <p className="muted small">
            Passed to terminals, editors and start/stop commands ContextFlow starts for this workspace (best effort
            for Windows Terminal). Already-running apps keep their current environment, and later windows of an app
            ContextFlow started may inherit these values. Windows encrypts stored values for your account.
            Exports and backups omit them. Keep a separate copy if you plan to change computers.
          </p>
        </div>
      </header>
      {!trusted && <p className="muted">Approve this imported workspace before giving it environment variables.</p>}
      {loaded.error && <ErrorBanner error={loaded.error} />}
      {error && <ErrorBanner error={{ code: "conflict", message: error }} onDismiss={() => setError(undefined)} />}
      {loaded.loading && !loaded.data && <SkeletonText lines={2} />}
      {trusted && (!loaded.loading || loaded.data) && (
        <>
          {list.length === 0 && <p className="muted">No environment variables.</p>}
          {list.length > 0 && (
            <ul className="cleanup-list">
              {list.map((v) => {
                const shown = v.name in revealed;
                return (
                  <li key={v.name} className="command-row env-row">
                    <code className="env-name">{v.name}</code>
                    <span className="env-value mono">
                      {shown ? revealed[v.name] || <em className="muted">(empty)</em> : v.hasValue ? "••••••••" : <em className="muted">(empty)</em>}
                    </span>
                    <button
                      type="button"
                      className="ghost icon"
                      disabled={busy}
                      aria-label={shown ? `Hide value for ${v.name}` : `Show value for ${v.name}`}
                      data-tip={shown ? "Hide value" : "Show value"}
                      onClick={() => void toggleReveal(v.name)}
                    >
                      {shown ? <EyeOff size={14} aria-hidden /> : <Eye size={14} aria-hidden />}
                    </button>
                    <button
                      type="button"
                      className="ghost icon"
                      disabled={busy}
                      aria-label={`Remove ${v.name}`}
                      data-tip="Remove"
                      onClick={() => void remove(v.name)}
                    >
                      <Trash2 size={14} aria-hidden />
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
          <form className="env-form" onSubmit={(e) => void save(e)}>
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="NAME (e.g. AWS_PROFILE)"
              aria-label="Environment variable name"
              spellCheck={false}
              autoComplete="off"
              autoCorrect="off"
              autoCapitalize="off"
              disabled={busy}
            />
            <div className="env-input-wrap">
              <input
                type={showDraft ? "text" : "password"}
                value={value}
                onChange={(e) => setValue(e.target.value)}
                placeholder="Value"
                aria-label="Environment variable value"
                spellCheck={false}
                autoComplete="off"
                autoCorrect="off"
                autoCapitalize="off"
                disabled={busy}
              />
              <button
                type="button"
                className="ghost icon"
                aria-label={showDraft ? "Hide draft value" : "Show draft value"}
                data-tip={showDraft ? "Hide value" : "Show value"}
                onClick={() => setShowDraft((s) => !s)}
              >
                {showDraft ? <EyeOff size={14} aria-hidden /> : <Eye size={14} aria-hidden />}
              </button>
            </div>
            <button type="submit" disabled={busy || !name.trim()}>
              Save variable
            </button>
          </form>
        </>
      )}
    </section>
  );
}

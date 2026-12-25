import { useEffect, useRef, useState, type ReactNode } from "react";

import { api } from "../ipc/client";

/** A list of text values (program names, patterns) with add and remove. */
export function ListEditor({
  label,
  hint,
  values,
  placeholder,
  onChange,
}: {
  label: string;
  hint?: string;
  values: string[];
  placeholder: string;
  onChange: (values: string[]) => void;
}) {
  const [text, setText] = useState("");
  const add = () => {
    const v = text.trim();
    if (v && !values.includes(v)) onChange([...values, v]);
    setText("");
  };
  return (
    <div className="field">
      <div className="field-label">{label}</div>
      {hint && <div className="muted small">{hint}</div>}
      <div className="chips">
        {values.map((v) => (
          <span className="chip" key={v}>
            {v}
            <button className="link" onClick={() => onChange(values.filter((x) => x !== v))} aria-label={`Remove ${v}`}>
              ×
            </button>
          </span>
        ))}
        {values.length === 0 && <span className="muted small">None</span>}
      </div>
      <form
        className="inline-form"
        onSubmit={(e) => {
          e.preventDefault();
          add();
        }}
      >
        <input value={text} onChange={(e) => setText(e.target.value)} placeholder={placeholder} aria-label={label} />
        <button type="submit" disabled={!text.trim()}>
          Add
        </button>
      </form>
    </div>
  );
}

export function Toggle({
  checked,
  onChange,
  children,
  hint,
}: {
  checked: boolean;
  onChange: (v: boolean) => void;
  children: ReactNode;
  hint?: string;
}) {
  return (
    <label className="toggle">
      <input type="checkbox" role="switch" checked={checked} onChange={(e) => onChange(e.target.checked)} />
      <span>
        {children}
        {hint && <span className="muted small block">{hint}</span>}
      </span>
    </label>
  );
}

/** A whole number, or empty for "not set" when `optional`. */
export function NumberField({
  label,
  value,
  min,
  max,
  optional = false,
  suffix,
  onChange,
}: {
  label: string;
  value: number | null;
  min: number;
  max?: number;
  optional?: boolean;
  suffix?: string;
  onChange: (v: number | null) => void;
}) {
  const [raw, setRaw] = useState(value === null ? "" : String(value));
  useEffect(() => {
    setRaw(value === null ? "" : String(value));
  }, [value]);
  return (
    <label className="field number-field">
      <span className="field-label">{label}</span>
      <span>
        <input
          type="number"
          min={min}
          max={max}
          value={raw}
          placeholder={optional ? "not set" : undefined}
          onChange={(e) => {
            const next = e.target.value;
            setRaw(next);
            if (next === "") {
              if (optional) onChange(null);
              return;
            }
            const parsed = Math.trunc(Number(next));
            if (Number.isFinite(parsed)) onChange(parsed);
          }}
          onBlur={() => {
            if (raw === "" && !optional) {
              setRaw(String(min));
              onChange(min);
            }
          }}
        />
        {suffix && <span className="muted small"> {suffix}</span>}
      </span>
    </label>
  );
}

/** A key name the shortcut system understands, from a keyboard event's `code`. */
function keyName(code: string, key: string): string | undefined {
  // Some input methods give no key code; the key's own name will do then.
  if (code === "") {
    if (/^[a-zA-Z0-9]$/.test(key)) return key.toUpperCase();
    if (/^F([1-9]|1[0-9]|2[0-4])$/.test(key)) return key;
    return key === " " ? "Space" : undefined;
  }
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  if (code === "Space") return "Space";
  return undefined;
}

/**
 * Records a key combination: click it, then press the keys you want. Needs
 * Ctrl, Alt or Shift as well as a letter, number or F-key, so it can't fire
 * while you type.
 */
export function HotkeyField({
  value,
  onChange,
  label = "Quick capture shortcut",
  reset = "Ctrl+Alt+X",
  disabled = false,
}: {
  value: string;
  onChange: (v: string) => void;
  label?: string;
  /** What "Reset" puts back; `null` for a shortcut that has no default. */
  reset?: string | null;
  disabled?: boolean;
}) {
  const [recording, setRecording] = useState(false);
  const [hint, setHint] = useState<string>();

  // Windows gives keys that are already a ContextFlow shortcut to ContextFlow,
  // not to this page. While recording, it passes them on instead of acting.
  const latest = useRef(onChange);
  latest.current = onChange;
  useEffect(() => {
    if (!recording) return;
    const heard = api.onHotkeyRecorded((keys) => {
      latest.current(keys);
      setRecording(false);
      setHint(undefined);
    });
    void api.recordHotkey(true).catch(() => {});
    return () => {
      void api.recordHotkey(false).catch(() => {});
      void heard.then((stop) => stop()).catch(() => {});
    };
  }, [recording]);

  function onKeyDown(e: React.KeyboardEvent<HTMLButtonElement>) {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") {
      setRecording(false);
      setHint(undefined);
      return;
    }
    if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return; // wait for the real key
    const key = keyName(e.code, e.key);
    const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(Boolean);
    if (!key) return setHint("Use a letter, a number or an F-key.");
    if (mods.length === 0) return setHint("Hold Ctrl, Alt or Shift too, or it would trigger while you type.");
    onChange([...mods, key].join("+"));
    setRecording(false);
    setHint(undefined);
  }

  return (
    <div className="hotkey">
      <button
        type="button"
        disabled={disabled}
        className={`hotkey-box${recording ? " recording" : ""}`}
        onClick={() => setRecording(true)}
        onKeyDown={onKeyDown}
        onBlur={() => {
          setRecording(false);
          setHint(undefined);
        }}
        // The label alone would hide the current keys from a screen reader.
        aria-label={`${label}: ${recording ? "Press the keys…" : value || "Off"}`}
      >
        {recording ? "Press the keys…" : value || "Off"}
      </button>
      {reset !== null && (
        <button type="button" onClick={() => onChange(reset)} disabled={disabled || value === reset}>
          Reset
        </button>
      )}
      <button type="button" onClick={() => onChange("")} disabled={disabled || value === ""}>
        Turn off
      </button>
      {hint && <span className="muted small">{hint}</span>}
    </div>
  );
}

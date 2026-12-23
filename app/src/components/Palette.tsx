import { CornerDownLeft, Search } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";

import { Kbd } from "./ui";

export type PaletteCommand = { id: string; label: string; hint?: string; run: () => void };

const optionId = (i: number) => `palette-option-${i}`;

/** Ctrl+K: type to find a workspace or an action, Enter to run it. */
export function Palette({
  commands,
  onClose,
  onSearch,
}: {
  commands: PaletteCommand[];
  onClose: () => void;
  /** Extra results for a query (things inside saved workspaces). */
  onSearch?: (query: string) => Promise<PaletteCommand[]>;
}) {
  const [found, setFound] = useState<PaletteCommand[]>([]);
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const opener = document.activeElement as HTMLElement | null;
    input.current?.focus();
    return () => opener?.focus?.();
  }, []);

  const matches = useMemo(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (!words.length) return commands;
    return commands.filter((c) => words.every((w) => c.label.toLowerCase().includes(w)));
  }, [commands, query]);

  useEffect(() => setIndex(0), [query]);

  // Search inside saved workspaces as you type (after a short pause).
  useEffect(() => {
    if (!onSearch || query.trim().length < 2) {
      setFound([]);
      return;
    }
    let live = true;
    const t = window.setTimeout(() => {
      void onSearch(query).then((r) => live && setFound(r)).catch(() => live && setFound([]));
    }, 160);
    return () => {
      live = false;
      window.clearTimeout(t);
    };
  }, [onSearch, query]);

  const all = useMemo(() => [...matches, ...found], [matches, found]);
  const activeIndex = all.length > 0 ? Math.min(index, all.length - 1) : 0;
  useEffect(() => {
    list.current?.children[activeIndex]?.scrollIntoView({ block: "nearest" });
  }, [activeIndex]);

  const run = (c: PaletteCommand | undefined) => {
    if (!c) return;
    onClose();
    c.run();
  };

  return (
    <div
      className="backdrop palette-backdrop"
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <div
        className="palette"
        role="dialog"
        aria-modal="true"
        aria-label="Command palette"
        // A click on anything but the search box leaves the focus in it, so
        // Escape and the arrows keep working.
        onMouseDown={(e) => e.target !== input.current && e.preventDefault()}
        onKeyDown={(e) => {
          // While an input method is composing, these keys are its own.
          if (e.nativeEvent.isComposing) return;
          if (e.key === "Escape") onClose();
          else if (e.key === "Tab") {
            // The rows are reached with the arrow keys, so Tab has nowhere to
            // go inside: keep the focus here instead of on the page behind.
            e.preventDefault();
            input.current?.focus();
          } else if (e.key === "ArrowDown") {
            e.preventDefault();
            setIndex((i) => Math.min(Math.min(i, Math.max(0, all.length - 1)) + 1, Math.max(0, all.length - 1)));
          } else if (e.key === "ArrowUp") {
            e.preventDefault();
            setIndex((i) => Math.max(Math.min(i, Math.max(0, all.length - 1)) - 1, 0));
          } else if (e.key === "Enter") {
            // Closing hands the focus back to the button used before, and this
            // same Enter would then press it.
            e.preventDefault();
            run(all[activeIndex]);
          }
        }}
      >
        <div className="palette-input-wrap">
          <Search size={16} aria-hidden />
          <input
            ref={input}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Find a workspace, action, or a tab, folder or note you saved…"
            aria-label="Search workspaces and actions"
            role="combobox"
            aria-expanded
            aria-controls="palette-list"
            // The focus stays in the box, so this is what says which row is picked.
            aria-activedescendant={all.length ? optionId(activeIndex) : undefined}
          />
        </div>
        <div className="palette-list" id="palette-list" role="listbox" ref={list}>
          {all.length === 0 && <div className="palette-empty">Nothing matches “{query}”.</div>}
          {all.map((c, i) => (
            <button
              key={c.id}
              id={optionId(i)}
              role="option"
              aria-selected={i === activeIndex}
              className="palette-item"
              tabIndex={-1}
              onMouseMove={() => setIndex(i)}
              onClick={() => run(c)}
            >
              {c.label}
              {c.hint && <span className="hint">{c.hint}</span>}
            </button>
          ))}
        </div>
        <div className="palette-foot">
          <span>
            <Kbd>↑↓</Kbd> to move
          </span>
          <span>
            <Kbd>
              <CornerDownLeft size={10} style={{ verticalAlign: "-1px" }} aria-hidden />
            </Kbd>{" "}
            to run
          </span>
          <span>
            <Kbd>Esc</Kbd> to close
          </span>
        </div>
      </div>
    </div>
  );
}

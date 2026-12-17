"use client";

import { useRef, useState } from "react";
import { parts } from "@/content/showcase";

export default function Showcase() {
  const [activeId, setActiveId] = useState(parts[0].id);
  const active = parts.find((p) => p.id === activeId);
  const lit = (name) => active.windows.includes(name);
  const tabRefs = useRef([]);

  // Tabs pattern: one tab stop; arrows, Home and End move and select.
  function onTabKey(e, i) {
    const last = parts.length - 1;
    const next = {
      ArrowRight: i === last ? 0 : i + 1,
      ArrowDown: i === last ? 0 : i + 1,
      ArrowLeft: i === 0 ? last : i - 1,
      ArrowUp: i === 0 ? last : i - 1,
      Home: 0,
      End: last,
    }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    setActiveId(parts[next].id);
    tabRefs.current[next]?.focus();
  }

  return (
    <section className="section" id="workspace">
      <p className="section-label">
        <span className="section-idx">02</span> One workspace
      </p>
      <div className="showcase">
        <div className="showcase-text">
          <h2>Four kinds of context, saved as one workspace.</h2>
          <div
            className="tabs"
            role="tablist"
            aria-label="Parts of a workspace"
            aria-orientation="vertical"
          >
            {parts.map((p, i) => (
              <button
                key={p.id}
                ref={(el) => (tabRefs.current[i] = el)}
                id={`showcase-tab-${p.id}`}
                type="button"
                role="tab"
                aria-selected={p.id === activeId}
                aria-controls="showcase-panel"
                tabIndex={p.id === activeId ? 0 : -1}
                className={p.id === activeId ? "tab active" : "tab"}
                onClick={() => setActiveId(p.id)}
                onKeyDown={(e) => onTabKey(e, i)}
              >
                <span className="num">{String(i + 1).padStart(2, "0")}</span>
                <span className="tab-label">{p.label}</span>
                <span className="tab-arrow" aria-hidden="true">→</span>
              </button>
            ))}
          </div>
          <div
            className="showcase-copy"
            role="tabpanel"
            id="showcase-panel"
            tabIndex={0}
            aria-labelledby={`showcase-tab-${activeId}`}
            aria-live="polite"
          >
            <h3>{active.title}</h3>
            <p>{active.text}</p>
          </div>
        </div>

        <div className="showcase-visual">
          <div className="desk-stage">
            <div className="desk-stage-head">
              <span className="desk-ws-pill">
                <span className="desk-ws-dot" aria-hidden="true" />
                Workspace · Dev
              </span>
              <span className="desk-stage-hint">1920 × 1080 · 3 windows</span>
            </div>

            <svg
              className="desk"
              viewBox="0 0 600 374"
              role="img"
              aria-label="Schematic of a Windows desk with VS Code on the left, Chrome top right, Windows Terminal bottom right, and a Welcome back card"
            >
              {/* Monitor bezel & screen */}
              <rect className="screen-outer" x="6" y="6" width="588" height="332" rx="8" />
              <rect className="screen-inner" x="14" y="14" width="572" height="316" rx="4" />
              {/* Subtle monitor stand */}
              <path className="stand-neck" d="M276 338 L324 338 L330 364 L270 364 Z" />
              <line className="stand-base" x1="226" y1="365" x2="374" y2="365" />

              {/* Windows taskbar strip */}
              <rect className="taskbar" x="14" y="308" width="572" height="22" rx="2" />
              <rect className="tb-pill" x="24" y="314" width="56" height="10" rx="2" />
              <text className="tb-text" x="31" y="322">Dev</text>
              <rect className="tb-app" x="266" y="314" width="14" height="10" rx="2" />
              <rect className="tb-app" x="288" y="314" width="14" height="10" rx="2" />
              <rect className="tb-app" x="310" y="314" width="14" height="10" rx="2" />
              <text className="tb-text" x="546" y="322">14:22</text>

              {/* VS Code window (left 55%) */}
              <g
                className={lit("code") ? "win on" : "win"}
                onClick={() => setActiveId("editors")}
              >
                <rect className="win-bg" x="24" y="24" width="298" height="274" rx="4" />
                {/* Title bar */}
                <path className="win-head" d="M24 28 Q24 24 28 24 L318 24 Q322 24 322 28 L322 46 L24 46 Z" />
                <line className="win-sep" x1="24" y1="46" x2="322" y2="46" />
                <circle className="win-dot" cx="35" cy="35" r="2.5" />
                <circle className="win-dot" cx="44" cy="35" r="2.5" />
                <circle className="win-dot" cx="53" cy="35" r="2.5" />
                <text className="win-title" x="66" y="39">VS Code · ContextFlow</text>

                {/* Explorer sidebar */}
                <line className="win-sep" x1="88" y1="46" x2="88" y2="282" />
                {[0, 1, 2, 3, 4, 5].map((n) => (
                  <line
                    key={n}
                    className="code-side"
                    x1={34 + (n % 2) * 8}
                    y1={64 + n * 18}
                    x2={74 - (n % 3) * 8}
                    y2={64 + n * 18}
                  />
                ))}

                {/* File tabs */}
                <rect className="sub-tab" x="96" y="52" width="66" height="15" rx="2" />
                <text className="micro" x="103" y="63">restore.rs</text>
                <text className="micro-dim" x="172" y="63">main.rs</text>
                <line className="win-sep" x1="88" y1="71" x2="322" y2="71" />

                {/* Code lines */}
                {[
                  [102, 88, 198],
                  [114, 106, 256],
                  [114, 124, 224],
                  [128, 142, 272],
                  [128, 160, 210],
                  [114, 178, 240],
                  [102, 196, 176],
                  [102, 220, 248],
                  [114, 238, 286],
                  [114, 256, 204],
                ].map(([x1, y, x2], idx) => (
                  <line
                    key={idx}
                    className={idx === 0 || idx === 7 ? "code-accent" : "code-line"}
                    x1={x1}
                    y1={y}
                    x2={x2}
                    y2={y}
                  />
                ))}

                {/* Status bar */}
                <line className="win-sep" x1="24" y1="282" x2="322" y2="282" />
                <text className="micro" x="34" y="293">main · Rust 1.90</text>
              </g>

              {/* Chrome window (top right) */}
              <g
                className={lit("chrome") ? "win on" : "win"}
                onClick={() => setActiveId("tabs")}
              >
                <rect className="win-bg" x="332" y="24" width="244" height="136" rx="4" />
                <path className="win-head" d="M332 28 Q332 24 336 24 L572 24 Q576 24 576 28 L576 48 L332 48 Z" />
                <line className="win-sep" x1="332" y1="48" x2="576" y2="48" />

                {/* Pinned tab + Docs tab group */}
                <rect className="chrome-pin" x="340" y="30" width="18" height="14" rx="2" />
                <circle className="pin-dot" cx="349" cy="37" r="2.5" />
                <rect className="tab-group-pill" x="364" y="30" width="34" height="14" rx="3" />
                <text className="tab-group-text" x="371" y="40">Docs</text>
                <rect className="sub-tab" x="402" y="30" width="62" height="14" rx="2" />
                <text className="micro" x="409" y="40">docs.rs</text>
                <rect className="sub-tab-dim" x="468" y="30" width="54" height="14" rx="2" />
                <text className="micro-dim" x="475" y="40">MDN</text>

                {/* Address bar */}
                <rect className="addr-bar" x="342" y="56" width="224" height="18" rx="3" />
                <text className="micro" x="350" y="68">docs.rs/windows/latest</text>

                {/* Page lines */}
                <line className="code-accent" x1="344" y1="90" x2="462" y2="90" />
                <line className="code-line" x1="344" y1="106" x2="548" y2="106" />
                <line className="code-line" x1="344" y1="120" x2="520" y2="120" />
                <line className="code-line" x1="344" y1="134" x2="486" y2="134" />
              </g>

              {/* Windows Terminal (bottom right) */}
              <g
                className={lit("terminal") ? "win term on" : "win term"}
                onClick={() => setActiveId("editors")}
              >
                <rect className="win-bg" x="332" y="170" width="244" height="128" rx="4" />
                <path className="win-head" d="M332 174 Q332 170 336 170 L572 170 Q576 170 576 174 L576 194 L332 194 Z" />
                <line className="win-sep" x1="332" y1="194" x2="576" y2="194" />
                <rect className="sub-tab" x="340" y="176" width="56" height="14" rx="2" />
                <text className="micro" x="348" y="186">app</text>
                <rect className="sub-tab-dim" x="400" y="176" width="60" height="14" rx="2" />
                <text className="micro-dim" x="408" y="186">crates</text>

                <text className="prompt" x="344" y="216">PS C:\code\ContextFlow\app&gt;</text>
                <text className="prompt-cmd" x="344" y="234">cargo test --workspace</text>
                <text className="prompt-ok" x="344" y="252">ok. 42 passed; 0 failed</text>
              </g>

              {/* ContextFlow "Welcome back" toast card */}
              <g
                className={lit("note") ? "note on" : "note"}
                onClick={() => setActiveId("note")}
              >
                <rect className="note-bg" x="358" y="232" width="212" height="62" rx="5" />
                <rect className="note-bar" x="358" y="232" width="4" height="62" rx="2" />
                <text className="note-kicker" x="372" y="248">WELCOME BACK · DEV</text>
                <text className="note-title" x="372" y="266">Fixing Terminal restore…</text>
                <text className="note-meta" x="372" y="283">main · saved before switch</text>
              </g>
            </svg>
          </div>

          <div className="record-card">
            <div className="record-head">
              <span>Saved snapshot · “Dev”</span>
              <span className="record-count">{active.record.length} highlighted</span>
            </div>
            {/* Clicking a window above or a row here is a mouse shortcut for the
                tabs, which are the keyboard way to the same thing. */}
            <table className="record" aria-label="What the snapshot holds">
              <tbody>
                {parts.map((p) =>
                  p.record.map(([kind, value, detail]) => (
                    <tr
                      key={p.id + value}
                      className={p.id === activeId ? "on" : ""}
                      onClick={() => setActiveId(p.id)}
                    >
                      <td className="kind">
                        <span className="kind-pill">{kind}</span>
                      </td>
                      <td className="value">{value}</td>
                      <td className="detail">{detail}</td>
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
        </div>
      </div>
    </section>
  );
}

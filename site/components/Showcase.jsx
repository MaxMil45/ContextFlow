"use client";

import { useState } from "react";
import { parts } from "@/content/showcase";

// One window in the desk drawing. `on` lights it up in the accent colour.
function DeskWindow({ x, y, w, h, label, on, children }) {
  return (
    <g className={on ? "win on" : "win"}>
      <rect x={x} y={y} width={w} height={h} />
      <line x1={x} y1={y + 22} x2={x + w} y2={y + 22} />
      <text x={x + 10} y={y + 15}>{label}</text>
      {children}
    </g>
  );
}

export default function Showcase() {
  const [activeId, setActiveId] = useState(parts[0].id);
  const active = parts.find((p) => p.id === activeId);
  const lit = (name) => active.windows.includes(name);

  return (
    <section className="section" id="workspace">
      <p className="section-label">02 / One workspace</p>
      <div className="showcase">
        <div className="showcase-text">
          <h2>Four kinds of context, saved as one workspace.</h2>
          <div className="tabs" role="tablist" aria-label="Parts of a workspace">
            {parts.map((p, i) => (
              <button
                key={p.id}
                role="tab"
                aria-selected={p.id === activeId}
                className={p.id === activeId ? "tab active" : "tab"}
                onClick={() => setActiveId(p.id)}
              >
                <span className="num">{String(i + 1).padStart(2, "0")}</span>
                {p.label}
              </button>
            ))}
          </div>
          <div className="showcase-copy" role="tabpanel">
            <h3>{active.title}</h3>
            <p>{active.text}</p>
          </div>
        </div>

        <div className="showcase-visual">
          <svg className="desk" viewBox="0 0 600 390" role="img" aria-label="Drawing of a desk with VS Code on the left, Chrome top right and Windows Terminal bottom right">
            <rect className="screen" x="6" y="6" width="588" height="334" />
            <line className="stand" x1="300" y1="340" x2="300" y2="372" />
            <line className="stand" x1="240" y1="374" x2="360" y2="374" />

            <DeskWindow x={20} y={20} w={300} h={306} label="VS Code · ContextFlow" on={lit("code")}>
              {[0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map((n) => (
                <line key={n} className="content" x1={40 + (n % 3) * 14} y1={52 + n * 24} x2={140 + ((n * 37) % 140)} y2={52 + n * 24} />
              ))}
            </DeskWindow>

            <DeskWindow x={332} y={20} w={248} h={148} label="Chrome · 3 tabs" on={lit("chrome")}>
              <line className="content" x1={344} y1={58} x2={560} y2={58} />
              {[0, 1, 2, 3].map((n) => (
                <line key={n} className="content" x1={344} y1={84 + n * 20} x2={470 + ((n * 41) % 90)} y2={84 + n * 20} />
              ))}
            </DeskWindow>

            <DeskWindow x={332} y={178} w={248} h={148} label="Terminal · 2 tabs" on={lit("terminal")}>
              <text className="prompt" x={344} y={222}>PS C:\code\ContextFlow\app&gt;</text>
              <text className="prompt" x={344} y={242}>_</text>
            </DeskWindow>

            <g className={lit("note") ? "note on" : "note"}>
              <rect x={372} y={262} width={198} height={54} />
              <text className="note-title" x={384} y={282}>Welcome back</text>
              <text x={384} y={302}>Fixing Terminal restore…</text>
            </g>
          </svg>

          <table className="record">
            <caption>Example workspace “Dev”</caption>
            <tbody>
              {parts.map((p) =>
                p.record.map(([kind, value, detail]) => (
                  <tr key={p.id + value} className={p.id === activeId ? "on" : ""}>
                    <td className="kind">{kind}</td>
                    <td className="value">{value}</td>
                    <td className="detail">{detail}</td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>
      </div>
    </section>
  );
}

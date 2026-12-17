"use client";

import { useState } from "react";

const ALT =
  "Screen recording: on the Writing desk, Ctrl+Alt+W and “de” switch to Dev; Calculator closes, VS Code, Chrome and Windows Terminal come back in place, and a card says “Dev” is ready, 3 apps, 3.4 s. Then Ctrl+Alt+W and “wr” switch back to Writing.";

// The hero recording. A GIF can't be paused, so pausing shows a still frame;
// people who ask the system for less motion get the still from the start.
export default function StageMedia() {
  const [paused, setPaused] = useState(false);
  return (
    <div className="stage-media">
      <picture>
        {!paused && (
          <source media="(prefers-reduced-motion: reduce)" srcSet="/assets/switch-still.webp" />
        )}
        <img
          src={paused ? "/assets/switch-still.webp" : "/assets/switch-real.gif"}
          width="960"
          height="540"
          alt={ALT}
        />
      </picture>
      <button
        type="button"
        className="stage-pause"
        aria-pressed={paused}
        onClick={() => setPaused((p) => !p)}
      >
        {paused ? "Play recording" : "Pause recording"}
      </button>
    </div>
  );
}

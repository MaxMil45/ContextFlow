import { DOWNLOAD, VERSION } from "@/content/links";

export default function Hero() {
  return (
    <section className="hero" id="top">
      <div className="hero-text">
        <p className="kicker">
          <span className="kicker-dot" aria-hidden="true" />
          ContextFlow · for Windows 10 and 11
        </p>
        <h1>
          Never lose project <em>context</em> again.
        </h1>
        <p className="hero-sub">
          ContextFlow saves the apps, windows, browser tabs and folders of each piece of work, and
          brings them back exactly where they were, with a note on where you left off.
        </p>
        <div className="hero-actions">
          <a className="button" href="#workspace">Explore ContextFlow</a>
          <a className="button-secondary" href={DOWNLOAD}>
            Download for Windows <span aria-hidden="true">↓</span>
          </a>
        </div>
      </div>

      <aside className="hero-facts-card" aria-label="Release details">
        <div className="facts-head">
          <span>Release spec</span>
          <span className="facts-badge">x64</span>
        </div>
        <dl className="hero-facts">
          <div><dt>Version</dt><dd>{VERSION} preview</dd></div>
          <div><dt>Installer</dt><dd>8 MB, no admin prompt</dd></div>
          <div><dt>Licence</dt><dd>Free, MIT or Apache-2.0</dd></div>
          <div><dt>Account</dt><dd>None. Data stays on your PC</dd></div>
        </dl>
      </aside>

      <figure className="hero-figure">
        <div className="stage-frame">
          <div className="stage-bar" aria-hidden="true">
            <span className="stage-dots">
              <i /><i /><i />
            </span>
            <span className="stage-title">Writing → Dev · real desk switch</span>
            <span className="stage-meta">3 apps · 3.4 s</span>
          </div>
          <div className="stage-media">
            <img
              src="/assets/switch-real.gif"
              width="960"
              height="540"
              alt="Screen recording: on the Writing desk, Ctrl+Alt+W and “de” switch to Dev; Calculator closes, VS Code, Chrome and Windows Terminal come back in place, and a card says “Dev” is ready, 3 apps, 3.4 s. Then Ctrl+Alt+W and “wr” switch back to Writing."
            />
          </div>
        </div>
        <figcaption>
          <span className="fig">Fig. 01</span>
          <p>
            A real switch from Writing to Dev and back: <kbd>Ctrl</kbd> <kbd>Alt</kbd> <kbd>W</kbd>,
            two letters, Enter. Recorded on a real desk and not sped up.
          </p>
        </figcaption>
      </figure>
    </section>
  );
}

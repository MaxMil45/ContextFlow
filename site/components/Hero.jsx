import { DOWNLOAD } from "@/content/links";

export default function Hero() {
  return (
    <section className="hero" id="top">
      <div className="hero-text">
        <p className="kicker">ContextFlow · for Windows 10 and 11</p>
        <h1>
          Never lose project <em>context</em> again.
        </h1>
        <p className="hero-sub">
          ContextFlow saves the apps, windows, browser tabs and folders of each piece of work, and
          brings them back exactly where they were, with a note on where you left off.
        </p>
        <div className="hero-actions">
          <a className="button" href="#workspace">Explore ContextFlow</a>
          <a className="text-link" href={DOWNLOAD}>Download for Windows ↓</a>
        </div>
      </div>

      <dl className="hero-facts">
        <div><dt>Version</dt><dd>0.1.0 preview</dd></div>
        <div><dt>Installer</dt><dd>8 MB, no admin prompt</dd></div>
        <div><dt>Licence</dt><dd>Free, MIT or Apache-2.0</dd></div>
        <div><dt>Account</dt><dd>None. Data stays on your PC</dd></div>
      </dl>

      <figure className="hero-figure">
        <img
          src="/assets/switch-real.gif"
          width="960"
          height="540"
          alt="Screen recording: on the Writing desk, Ctrl+Alt+W and “de” switch to Dev; Calculator closes, VS Code, Chrome and Windows Terminal come back in place, and a card says “Dev” is ready, 3 apps, 3.4 s. Then Ctrl+Alt+W and “wr” switch back to Writing."
        />
        <figcaption>
          <span className="fig">Fig. 1</span>
          A real switch from Writing to Dev and back: <kbd>Ctrl</kbd> <kbd>Alt</kbd> <kbd>W</kbd>,
          two letters, Enter. Recorded on a real desk and not sped up.
        </figcaption>
      </figure>
    </section>
  );
}

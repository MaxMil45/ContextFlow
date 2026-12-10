const architecture = `Chrome / Edge extension ── native messaging ──┐
contextflow (command line) ───────────────────┤
Desktop app (Tauri) ──────────────────────────┴─▶ engine ─▶ Windows
                                                    │
                                              SQLite, on your PC`;

const goals = [
  ["Local only.", "No account and no cloud. Workspaces live in one database file on your computer."],
  ["Nothing runs unapproved.", "An imported workspace is reviewed before it can open anything. Start commands run exactly as written, never through a shell, never elevated."],
  ["Everything scriptable.", "The command line does what the app does, so a switch can be part of any script."],
  ["Honest results.", "Anything that didn't come back is named, with the reason."],
];

const next = [
  "A code-signed installer, so Windows SmartScreen stops warning.",
  "An updater, which needs signed update files first.",
  "The browser extension in the Chrome and Edge stores.",
  "Every tab of a File Explorer window. Only the front tab is saved today.",
];

export default function ProjectDetails() {
  return (
    <section className="section" id="details">
      <p className="section-label">04 / Under the hood</p>
      <div className="details">
        <div className="details-arch">
          <h2>Architecture</h2>
          <p>
            A Rust workspace of thirteen small crates: one for the data model, one for storage, one
            for browsers, one for editors and folders, one for Windows itself. The app, the command line
            and the browser extension all go through the same engine.
          </p>
          <pre className="diagram">{architecture}</pre>
        </div>
        <div className="details-goals">
          <h3>Technical goals</h3>
          <dl>
            {goals.map(([title, text]) => (
              <div key={title}>
                <dt>{title}</dt>
                <dd>{text}</dd>
              </div>
            ))}
          </dl>
        </div>
        <div className="details-next">
          <h3>Not done yet</h3>
          <ul>
            {next.map((item) => (
              <li key={item}>{item}</li>
            ))}
          </ul>
        </div>
      </div>
    </section>
  );
}

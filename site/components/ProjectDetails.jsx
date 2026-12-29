const goals = [
  ["Local only.", "No account and no cloud. Workspaces live in one database file on your computer."],
  ["Nothing runs unapproved.", "An imported workspace is reviewed before it can open anything. Start commands run exactly as written, never through a shell, never elevated."],
  ["Everything scriptable.", "The command line does what the app does, so a switch can be part of any script."],
  ["Honest results.", "Anything that didn't come back is named, with the reason."],
];

const before = [
  "The installer is not code-signed yet, so Windows may show “Windows protected your PC”. Click More info, then Run anyway.",
  "The browser extension is not in the Chrome or Edge store yet. You add it by hand, once, and the app shows you how.",
  "Unsaved work is never restored. Save your files before you switch or close anything.",
];

const next = [
  "A code-signed installer, and the extension in the Chrome and Edge stores.",
  "An updater, which needs signed update files first.",
  "Every tab of a File Explorer window. Only the front tab is saved today.",
];

export default function ProjectDetails() {
  return (
    <section className="section" id="details">
      <p className="section-label">
        <span className="section-idx">05</span> Practical details
      </p>
      <div className="details">
        <div className="details-arch trust-intro">
          <p className="product-view-kicker">Your workspace belongs to you</p>
          <h2>Local by design. Clear about its limits.</h2>
          <p>
            ContextFlow is a Windows desktop tool. Your saved workspaces stay in a local SQLite
            database on your PC; there is no account or cloud sync.
          </p>
          <div className="data-stamp"><span className="stamp-mark">CF</span><span>Local database<br /><strong>On this PC</strong></span></div>
        </div>

        <div className="details-panel">
          <h3>What happens to your data</h3>
          <dl>
            {goals.slice(0, 3).map(([title, text]) => (
              <div key={title}>
                <dt>{title}</dt>
                <dd>{text}</dd>
              </div>
            ))}
          </dl>
        </div>

        <div className="details-panel">
          <h3>What works today</h3>
          <ul className="support-list">
            <li>Windows 10 and 11 · 64-bit desktop app</li>
            <li>Chrome and Edge tabs with the companion extension</li>
            <li>VS Code, Visual Studio, JetBrains, Terminal and Explorer context</li>
          </ul>
          <h3 className="limits-heading">Before you install</h3>
          <ul>
            {before.map((item) => (
              <li key={item}>{item}</li>
            ))}
          </ul>
          <h3 className="limits-heading">Still in progress</h3>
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

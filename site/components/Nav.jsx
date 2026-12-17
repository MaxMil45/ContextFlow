import { DOWNLOAD, REPO, VERSION } from "@/content/links";
import ThemeToggle from "@/components/ThemeToggle";

export default function Nav() {
  return (
    <header className="nav-wrap">
      <a className="skip-link" href="#main">Skip to content</a>
      <nav className="nav" aria-label="Primary">
        <a className="nav-brand" href="#top">
          <span className="nav-icon">
            <img src="/assets/icon.png" alt="" width="22" height="22" />
          </span>
          <span>ContextFlow</span>
          <span className="nav-ver">{VERSION}</span>
        </a>
        <div className="nav-links">
          <a href="#problem">Problem</a>
          <a href="#workspace">Workspace</a>
          <a href="#app-view">The app</a>
          <a href="#features">Features</a>
          <a href="#details">Your data</a>
        </div>
        <div className="nav-right">
          <a className="nav-github" href={REPO}>GitHub</a>
          <ThemeToggle />
          <a className="nav-download" href={DOWNLOAD}>
            Download <span aria-hidden="true">↓</span>
          </a>
        </div>
      </nav>
    </header>
  );
}

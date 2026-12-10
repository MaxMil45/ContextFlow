import { DOWNLOAD } from "@/content/links";

export default function Nav() {
  return (
    <nav className="nav">
      <a className="nav-brand" href="#top">
        <img src="/assets/icon.png" alt="" width="22" height="22" />
        ContextFlow
      </a>
      <div className="nav-links">
        <a href="#problem">Problem</a>
        <a href="#workspace">Workspace</a>
        <a href="#features">Features</a>
        <a href="#details">Under the hood</a>
      </div>
      <a className="nav-download" href={DOWNLOAD}>Download</a>
    </nav>
  );
}

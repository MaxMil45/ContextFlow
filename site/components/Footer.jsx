import { DOWNLOAD, REPO } from "@/content/links";

export default function Footer() {
  return (
    <footer className="footer">
      <div className="footer-inner">
        <p className="footer-eyebrow">Global workspace switcher</p>
        <div className="keys" aria-label="Ctrl + Alt + W">
          <kbd><span>Ctrl</span></kbd>
          <span className="key-plus" aria-hidden="true">+</span>
          <kbd><span>Alt</span></kbd>
          <span className="key-plus" aria-hidden="true">+</span>
          <kbd className="key-accent"><span>W</span></kbd>
        </div>
        <p className="footer-line">Press it from anywhere. Type a few letters. Enter.</p>
        <div className="footer-links">
          <a className="button" href={DOWNLOAD}>
            Download for Windows <span aria-hidden="true">↓</span>
          </a>
          <div className="footer-sublinks">
            <a href={REPO}>Source on GitHub</a>
            <a href={`${REPO}/blob/main/CHANGELOG.md`}>Changelog</a>
            <a href={`${REPO}/issues`}>Report a problem</a>
          </div>
        </div>
        <p className="footer-small">
          ContextFlow · Open source under MIT or Apache-2.0 · Local-first on Windows 10 &amp; 11
        </p>
      </div>
    </footer>
  );
}

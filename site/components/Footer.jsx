import { DOWNLOAD, REPO } from "@/content/links";

export default function Footer() {
  return (
    <footer className="footer">
      <div className="keys" aria-label="Ctrl + Alt + W">
        <kbd>Ctrl</kbd>
        <span>+</span>
        <kbd>Alt</kbd>
        <span>+</span>
        <kbd>W</kbd>
      </div>
      <p className="footer-line">Press it from anywhere. Type a few letters. Enter.</p>
      <div className="footer-links">
        <a className="button" href={DOWNLOAD}>Download for Windows</a>
        <a href={REPO}>Source on GitHub</a>
        <a href={`${REPO}/blob/main/CHANGELOG.md`}>Changelog</a>
        <a href={`${REPO}/issues`}>Report a problem</a>
      </div>
      <p className="footer-small">ContextFlow is open source under MIT or Apache-2.0.</p>
    </footer>
  );
}

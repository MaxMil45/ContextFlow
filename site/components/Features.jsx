import { features } from "@/content/features";

function FeatureExample({ feature }) {
  if (feature.kind === "card") {
    const { kicker, quote, meta } = feature.example;
    return (
      <div className="ex-card">
        <p className="ex-card-kicker">{kicker}</p>
        <p className="ex-card-quote">{quote}</p>
        <div className="ex-card-meta">
          {meta.map((m) => (
            <span key={m}>{m}</span>
          ))}
        </div>
      </div>
    );
  }

  if (feature.kind === "search") {
    const { shortcut, query, workspace, match } = feature.example;
    return (
      <div className="ex-search">
        <div className="ex-search-input">
          <span className="ex-search-icon" aria-hidden="true">⌕</span>
          <span className="ex-search-query">{query}</span>
          <kbd>{shortcut}</kbd>
        </div>
        <div className="ex-search-result">
          <span className="ex-search-ws">{workspace}</span>
          <span className="ex-search-sep" aria-hidden="true">·</span>
          <span className="ex-search-match">{match}</span>
        </div>
      </div>
    );
  }

  return (
    <div className="ex-cli">
      <div className="ex-cli-head" aria-hidden="true">
        <span>terminal</span>
        <span>contextflow</span>
      </div>
      <pre>
        {feature.example.map((line, idx) => (
          <div className="ex-cli-line" key={idx}>
            <span className="ex-cli-prompt" aria-hidden="true">&gt;</span>
            <code>{line}</code>
          </div>
        ))}
      </pre>
    </div>
  );
}

// Native <details> panels: they open and close without any JavaScript.
export default function Features() {
  return (
    <section className="section" id="features">
      <p className="section-label">
        <span className="section-idx">03</span> In practice
      </p>
      <div className="features">
        <h2>What it looks like day to day.</h2>
        <div className="feature-list">
          {features.map((f, i) => (
            <details key={f.title} open={i === 0}>
              <summary>
                <span className="num">{String(i + 1).padStart(2, "0")}</span>
                <span className="feature-title">{f.title}</span>
                <span className="feature-meta">
                  <span className="tag">{f.tag}</span>
                  <span className="toggle-icon" aria-hidden="true" />
                </span>
              </summary>
              <div className="feature-body">
                <p>{f.text}</p>
                <FeatureExample feature={f} />
              </div>
            </details>
          ))}
        </div>
      </div>
    </section>
  );
}

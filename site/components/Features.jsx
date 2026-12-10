import { features } from "@/content/features";

// Native <details> panels: they open and close without any JavaScript.
export default function Features() {
  return (
    <section className="section" id="features">
      <p className="section-label">03 / In practice</p>
      <div className="features">
        <h2>What it looks like day to day.</h2>
        {features.map((f, i) => (
          <details key={f.title} open={i === 0}>
            <summary>
              <span className="num">{String(i + 1).padStart(2, "0")}</span>
              <span className="feature-title">{f.title}</span>
              <span className="tag">{f.tag}</span>
            </summary>
            <div className="feature-body">
              <p>{f.text}</p>
              <pre>{f.example}</pre>
            </div>
          </details>
        ))}
      </div>
    </section>
  );
}

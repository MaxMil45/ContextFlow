import { REPO } from "@/content/links";

export default function ProductView() {
  return (
    <section className="section" id="app-view">
      <p className="section-label">
        <span className="section-idx">03</span> Inside ContextFlow
      </p>
      <div className="product-view">
        <div className="product-view-intro">
          <p className="product-view-kicker">A workspace, with its place intact</p>
          <h2>Pick up the thread without rebuilding your desk.</h2>
          <p>
            Each workspace keeps its open apps, folders, tabs and the note you left behind
            together. Review what will return, then restore it when you’re ready.
          </p>
          <a className="text-link" href={`${REPO}#readme`}>
            See how it works on GitHub <span aria-hidden="true">↗</span>
          </a>
        </div>
        <figure className="product-screen" id="overview-film">
          <div className="product-screen-bar" aria-hidden="true">
            <span><i /><i /><i /></span>
            <span>ContextFlow / 0.5.0 overview</span>
            <span className="screen-live">1:35 · 1080p</span>
          </div>
          <video
            controls
            playsInline
            preload="metadata"
            poster="/assets/contextflow-overview-poster.webp"
            width="1920"
            height="1080"
            aria-label="95-second overview of ContextFlow combining motion graphics with real desktop recordings"
          >
            <source src="/assets/contextflow-overview.mp4" type="video/mp4" />
            Your browser does not support embedded video.{" "}
            <a href="/assets/contextflow-overview.mp4">Download the overview video (MP4).</a>
          </video>
          <figcaption>
            95-second overview · Motion graphics plus real desktop recordings (includes a labeled 0.5.1 preview near the end)
          </figcaption>
        </figure>
        <figure className="product-screen">
          <div className="product-screen-bar" aria-hidden="true">
            <span><i /><i /><i /></span>
            <span>ContextFlow / Spider</span>
            <span className="screen-live">Workspace saved</span>
          </div>
          <img
            src="/assets/app.png"
            width="1400"
            height="880"
            alt="ContextFlow workspace screen showing a saved note, five apps, six windows, two monitors, browser tabs, folders, and repository status."
          />
          <figcaption>From the app · a saved workspace ready to restore</figcaption>
        </figure>
      </div>
    </section>
  );
}

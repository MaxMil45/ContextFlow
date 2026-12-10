const points = [
  ["Context is spread out.", "A task lives in an editor, two terminals, a browser window with nine tabs and a folder. None of them know about each other."],
  ["Every switch costs a rebuild.", "Moving to other work means closing it all. Coming back means finding it and arranging it again, by hand."],
  ["Interruptions erase the layout.", "A meeting, a restart or an urgent bug, and the arrangement you had is gone."],
  ["The reasoning goes first.", "You can reread the code. What you were about to try next is the part nobody wrote down."],
];

export default function Problem() {
  return (
    <section className="section" id="problem">
      <p className="section-label">01 / The problem</p>
      <div className="problem">
        <blockquote className="pull">
          You remember the code. You forget <em>where you were.</em>
        </blockquote>
        <ol className="problem-list">
          {points.map(([title, text], i) => (
            <li key={title}>
              <span className="num">{String(i + 1).padStart(2, "0")}</span>
              <h3>{title}</h3>
              <p>{text}</p>
            </li>
          ))}
        </ol>
      </div>
    </section>
  );
}

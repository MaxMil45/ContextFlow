// Feature panels. Each one is a real feature with a real command or example.

export const features = [
  {
    title: "Your branch comes with you",
    tag: "Git",
    text:
      "A workspace remembers its repositories. When it comes back, the app shows the branch you were on and which files you had changed, so you know where the code stood before you open it.",
    example:
      "Welcome back · where you left off\n“Fixing Terminal restore when some windows are open”\nSaved 2 hours ago · main · 3 changed files",
  },
  {
    title: "A history of every switch",
    tag: "Timeline",
    text:
      "Every save is kept as a version. The Timeline lists each switch, park, resume and leave with its note, and the command line shows exactly what changed between two versions.",
    example: 'contextflow snapshots "Dev"\ncontextflow diff "Dev" --from 3',
  },
  {
    title: "Notes that outlive your memory",
    tag: "Notes",
    text:
      "Leave a line when you switch away, in the switcher or from a terminal. It is saved with the workspace and shown first when you return, even weeks later.",
    example: 'contextflow leave --note "Paused before running the tests"',
  },
  {
    title: "Hand a workspace to someone else",
    tag: "Export",
    text:
      "Export a workspace and a teammate imports it. Before anything in it runs, they see every program, folder and web address it would open and approve it. Start commands are never exported.",
    example: 'contextflow export "Dev" --out dev.json\ncontextflow import dev.json\ncontextflow workspace trust "Dev"',
  },
  {
    title: "Search what you saved",
    tag: "Ctrl+K",
    text:
      "Ctrl+K finds any workspace or action, and also searches inside them: tabs, folders, notes and branches. Finding the workspace with that one article open takes a few letters.",
    example: "Ctrl+K  →  “websocket”  →  Dev · tab in group “Docs”",
  },
];

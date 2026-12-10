// Feature panels. Each one is a real feature with a real command or example.

export const features = [
  {
    title: "Your branch comes with you",
    tag: "Git",
    kind: "card",
    text:
      "A workspace remembers its repositories. When it comes back, the app shows the branch you were on and which files you had changed, so you know where the code stood before you open it.",
    example: {
      kicker: "Welcome back · where you left off",
      quote: "“Fixing Terminal restore when some windows are open”",
      meta: ["Saved 2 hours ago", "main", "3 changed files"],
    },
  },
  {
    title: "A history of every switch",
    tag: "Timeline",
    kind: "cli",
    text:
      "Every save is kept as a version. The Timeline lists each switch, park, resume and leave with its note, and the command line shows exactly what changed between two versions.",
    example: [
      'contextflow snapshots "Dev"',
      'contextflow diff "Dev" --from 3',
    ],
  },
  {
    title: "Notes that outlive your memory",
    tag: "Notes",
    kind: "cli",
    text:
      "Leave a line when you switch away, in the switcher or from a terminal. It is saved with the workspace and shown first when you return, even weeks later.",
    example: [
      'contextflow leave --note "Paused before running the tests"',
    ],
  },
  {
    title: "Hand a workspace to someone else",
    tag: "Export",
    kind: "cli",
    text:
      "Export a workspace and a teammate imports it. Before anything in it runs, they see every program, folder and web address it would open and approve it. Start commands are never exported.",
    example: [
      'contextflow export "Dev" --out dev.json',
      "contextflow import dev.json",
      'contextflow workspace trust "Dev"',
    ],
  },
  {
    title: "Search what you saved",
    tag: "Ctrl+K",
    kind: "search",
    text:
      "Ctrl+K finds any workspace or action, and also searches inside them: tabs, folders, notes and branches. Finding the workspace with that one article open takes a few letters.",
    example: {
      shortcut: "Ctrl+K",
      query: "websocket",
      workspace: "Dev",
      match: "tab in group “Docs”",
    },
  },
];

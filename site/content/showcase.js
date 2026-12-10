// The four parts of one example workspace, shown in the interactive showcase.
// `windows` names the shapes in the desk drawing that light up for each part.

export const parts = [
  {
    id: "apps",
    label: "Windows & apps",
    title: "Every app, back where it was.",
    text:
      "ContextFlow records which programs were open and where each window sat, screen by screen. Apps that aren't running are started; apps that are get moved into place at once.",
    windows: ["code", "chrome", "terminal"],
    record: [
      ["app", "Code.exe", "left, 55% of the screen"],
      ["app", "chrome.exe", "top right"],
      ["app", "WindowsTerminal.exe", "bottom right"],
    ],
  },
  {
    id: "tabs",
    label: "Browser tabs",
    title: "Tabs, pins and groups.",
    text:
      "With the Chrome or Edge extension, each browser window comes back with its tabs, in the profile it came from. Pinned tabs stay pinned and tab groups keep their name and colour.",
    windows: ["chrome"],
    record: [
      ["tab", "github.com/MaxMil45/ContextFlow", "pinned"],
      ["tab", "docs.rs/windows", "group “Docs”, blue"],
      ["tab", "developer.mozilla.org/…/WebSocket", "group “Docs”, blue"],
    ],
  },
  {
    id: "editors",
    label: "Editors & terminals",
    title: "The folder, not just the program.",
    text:
      "VS Code, Visual Studio, JetBrains IDEs and File Explorer reopen the folder, solution or project they had open. Windows Terminal comes back with a tab per folder.",
    windows: ["code", "terminal"],
    record: [
      ["folder", "C:\\code\\ContextFlow", "VS Code"],
      ["tab", "C:\\code\\ContextFlow\\app", "Terminal"],
      ["tab", "C:\\code\\ContextFlow\\crates", "Terminal"],
    ],
  },
  {
    id: "note",
    label: "Where you left off",
    title: "A note from your past self.",
    text:
      "When you switch away you can leave a line about what you were doing. Coming back, it is the first thing you see, next to the Git branch and how long ago you saved.",
    windows: ["note"],
    record: [
      ["note", "“Fixing Terminal restore when some windows are open”", ""],
      ["git", "main", "changed files listed"],
      ["saved", "before the last switch", "automatically"],
    ],
  },
];

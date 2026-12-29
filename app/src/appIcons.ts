// Which icon stands for which program, without a framework: the main window
// makes components of these (components/ui.tsx), the desk preview draws them.
// The shapes are Lucide's own (ISC licence), drawn on a 24 by 24 grid.

type Shape = ["path", { d: string }] | ["circle", { cx: string; cy: string; r: string }] | [
  "rect",
  { x: string; y: string; width: string; height: string; rx: string },
];
export type IconName = "browser" | "code" | "terminal" | "chat" | "music" | "git" | "app";

export const ICON_SHAPES: Record<IconName, Shape[]> = {
  browser: [
    ["circle", { cx: "12", cy: "12", r: "10" }],
    ["path", { d: "M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20" }],
    ["path", { d: "M2 12h20" }],
  ],
  code: [
    ["path", { d: "m18 16 4-4-4-4" }],
    ["path", { d: "m6 8-4 4 4 4" }],
    ["path", { d: "m14.5 4-5 16" }],
  ],
  terminal: [
    ["path", { d: "M12 19h8" }],
    ["path", { d: "m4 17 6-6-6-6" }],
  ],
  chat: [
    [
      "path",
      {
        d: "M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z",
      },
    ],
  ],
  music: [
    ["path", { d: "m19 6-5.2-3.9a.5.5 0 0 0-.8.4V18" }],
    ["circle", { cx: "9", cy: "18", r: "4" }],
  ],
  git: [
    ["path", { d: "M18 19a5 5 0 0 1-5-5v8" }],
    [
      "path",
      {
        d: "M9 20H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H20a2 2 0 0 1 2 2v5",
      },
    ],
    ["circle", { cx: "13", cy: "12", r: "2" }],
    ["circle", { cx: "20", cy: "19", r: "2" }],
  ],
  app: [
    ["rect", { x: "2", y: "4", width: "20", height: "16", rx: "2" }],
    ["path", { d: "M14 4v4" }],
    ["path", { d: "M18 4v4" }],
    ["path", { d: "M2 8h20" }],
  ],
};

const APP_ICONS: Array<[RegExp, IconName]> = [
  [/^(chrome|msedge|firefox|brave|opera|vivaldi|arc)$/, "browser"],
  [/^(code|code - insiders|cursor|windsurf|devenv|idea64|pycharm64|rider64|webstorm64|sublime_text|notepad\+\+|zed)$/, "code"],
  [/^(windowsterminal|wt|powershell|pwsh|cmd|wezterm|alacritty|warp|conhost)$/, "terminal"],
  [/^(discord|slack|teams|ms-teams|telegram|whatsapp|claude)$/, "chat"],
  [/^(spotify|vlc|musicbee)$/, "music"],
  [/^(github desktop|githubdesktop|gitkraken|sourcetree)$/, "git"],
];

export function appIconName(applicationId: string): IconName {
  const id = applicationId.toLowerCase();
  return APP_ICONS.find(([re]) => re.test(id))?.[1] ?? "app";
}

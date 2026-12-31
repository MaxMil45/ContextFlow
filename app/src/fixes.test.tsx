// Faults found by reading the screens' code, against the sample backend.

import { emit } from "@tauri-apps/api/event";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { App } from "./App";
import { DeleteWorkspaceDialog, TrustDialog } from "./components/dialogs";
import { CaptureReview } from "./components/CaptureReview";
import { CaptureCard } from "./views/WorkspaceOverview";
import { KeepDialog } from "./components/KeepDialog";
import { ResumeDialog } from "./components/ResumeDialog";
import { api, type RestoreReport, type Settings } from "./ipc/client";

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

async function open(name: string) {
  const user = userEvent.setup();
  render(<App />);
  await user.click(await screen.findByText(name, { selector: ".ws-name" }));
  await screen.findByRole("heading", { level: 1, name: new RegExp(`^${name}`) });
  return user;
}

const workspaceNamed = async (name: string) => (await api.listWorkspaces(true)).find((w) => w.name === name)!;

/** The list with one workspace archived. */
async function archive(name: string) {
  const all = await api.listWorkspaces(true);
  vi.spyOn(api, "listWorkspaces").mockImplementation(async (includeArchived) =>
    all.map((w) => (w.name === name ? { ...w, isArchived: true } : w)).filter((w) => includeArchived || !w.isArchived),
  );
}

describe("Approving a workspace from a file", () => {
  it("shows the start and stop commands it would run", async () => {
    vi.spyOn(api, "getTrustReview").mockResolvedValue({
      workspace: "Work",
      programs: [],
      commands: [
        { onLeave: false, program: "powershell", arguments: "-File C:\\x\\a.ps1", folder: null },
        { onLeave: true, program: "docker", arguments: "stop db", folder: "C:\\work" },
      ],
      cleanup: [],
      opened: [],
      addresses: [],
      repos: [],
      networkPaths: [],
    });
    render(<TrustDialog workspace="1" name="Work" onApproved={() => {}} onClose={() => {}} />);
    expect(await screen.findByText("powershell")).toBeInTheDocument();
    expect(screen.getByText("arguments: -File C:\\x\\a.ps1")).toBeInTheDocument();
    expect(screen.getByText("Commands it would run when you leave it")).toBeInTheDocument();
    expect(screen.getByText("working folder: C:\\work")).toBeInTheDocument();
    expect(screen.queryByText("It doesn't start any programs.")).not.toBeInTheDocument();
  });

  it("shows Focus rules and warns about force close", async () => {
    vi.spyOn(api, "getTrustReview").mockResolvedValue({
      workspace: "Work",
      programs: [],
      commands: [],
      cleanup: [
        { onLeave: false, process: "discord", force: true },
        { onLeave: true, process: "docker", force: false },
      ],
      opened: [],
      addresses: [],
      repos: [],
      networkPaths: [],
    });
    render(<TrustDialog workspace="1" name="Work" onApproved={() => {}} onClose={() => {}} />);
    expect(await screen.findByText("Focus rules when you enter it")).toBeInTheDocument();
    expect(screen.getByText("discord")).toBeInTheDocument();
    expect(screen.getByText("force close")).toBeInTheDocument();
    expect(screen.getByText("This workspace has Focus rules that force-close programs.")).toBeInTheDocument();
    expect(screen.getByText("Focus rules when you leave it")).toBeInTheDocument();
    expect(screen.getByText("docker")).toBeInTheDocument();
    expect(screen.getByText("Close nicely")).toBeInTheDocument();
    expect(screen.queryByText("It doesn't start any programs.")).not.toBeInTheDocument();
  });
});

describe("Archive", () => {
  it("says so when Undo fails", async () => {
    const chess = await workspaceNamed("Chess");
    vi.spyOn(api, "setWorkspaceArchived")
      .mockResolvedValueOnce(chess)
      .mockRejectedValueOnce({ code: "conflict", message: "The database is busy." });
    const user = await open("Chess");
    await user.click(screen.getByRole("button", { name: "More actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Archive" }));
    await user.click(await screen.findByRole("button", { name: "Undo" }));
    expect(await screen.findByText("The database is busy.")).toBeInTheDocument();
  });

  it("opens an archived workspace from the timeline, and hiding it again doesn't show the first-run page", async () => {
    await archive("Uni");
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: "Timeline" }));
    await user.click(await screen.findByRole("button", { name: "Go back" }));
    expect(await screen.findByRole("heading", { level: 1, name: /^Uni/ })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /^Archived/ }));
    expect(await screen.findByRole("heading", { level: 1, name: /^Spider/ })).toBeInTheDocument();
    expect(screen.queryByText("Save your desk as it is")).not.toBeInTheDocument();
  });
});

describe("Keys and dialogs", () => {
  it("leaves shortcuts alone behind an open dialog", async () => {
    const user = await open("Spider");
    await user.click(await screen.findByRole("button", { name: "Choose what to keep…" }));
    await user.keyboard("?");
    await user.keyboard("{Control>}k{/Control}{Control>},{/Control}{Control>}2{/Control}");
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    expect(screen.getByRole("heading", { level: 1, name: /^Spider/ })).toBeInTheDocument();
  });

  it("still closes the palette with Ctrl+K", async () => {
    const user = await open("Spider");
    await user.keyboard("{Control>}k{/Control}");
    await screen.findByRole("dialog", { name: "Command palette" });
    await user.keyboard("{Control>}k{/Control}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("leaves Escape and Enter to an input method while it is composing", async () => {
    const user = await open("Spider");
    await user.keyboard("{Control>}k{/Control}");
    const search = within(await screen.findByRole("dialog")).getByRole("combobox");
    fireEvent.keyDown(search, { key: "Escape", isComposing: true });
    fireEvent.keyDown(search, { key: "Enter", isComposing: true });
    expect(screen.getByRole("dialog", { name: "Command palette" })).toBeInTheDocument();
    await user.keyboard("{Escape}");

    await user.keyboard("{Control>}n{/Control}");
    const name = await screen.findByRole("textbox", { name: "Workspace name" });
    fireEvent.keyDown(name, { key: "Escape", isComposing: true });
    expect(screen.getByRole("dialog", { name: "New workspace" })).toBeInTheDocument();
  });

  it("brings Tab back into a dialog that lost the focus", async () => {
    const user = await open("Spider");
    await user.click(await screen.findByRole("button", { name: "Choose what to keep…" }));
    const dialog = await screen.findByRole("dialog");
    (document.activeElement as HTMLElement).blur();
    await user.tab();
    expect(dialog).toContainElement(document.activeElement as HTMLElement);
  });
});

describe("Dialogs", () => {
  it("won't delete a workspace before its desktop icons are known", async () => {
    vi.spyOn(api, "getWorkspaceShortcuts").mockReturnValue(new Promise(() => {}));
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: "More actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Delete…" }));
    expect(screen.getByRole("button", { name: "Delete workspace" })).toBeDisabled();
  });

  it("says nothing will be closed when the preview for leaving fails", async () => {
    vi.spyOn(api, "previewCleanup").mockRejectedValue({ code: "internal", message: "no process list" });
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: /Leave/ }));
    expect(await screen.findByText(/so nothing will be: no process list/)).toBeInTheDocument();
  });

  it("keeps the ticks on the version it opened with", async () => {
    const spider = await workspaceNamed("Spider");
    const snapshot = await api.getSnapshot(spider.id);
    const remove = vi
      .spyOn(api, "removeFromWorkspace")
      .mockResolvedValue({ version: 6, fromVersion: snapshot.version, note: "", pinned: null });
    const user = userEvent.setup();
    const dialog = (v: typeof snapshot) => (
      <KeepDialog workspace={spider.id} label="Spider" snapshot={v} onSaved={() => {}} onClose={() => {}} />
    );
    const { rerender } = render(dialog(snapshot));
    await user.click(screen.getByText("7 tabs"));
    await user.click(screen.getByRole("checkbox", { name: "Mail" }));
    // A checkpoint saves a newer version while the dialog is open.
    rerender(dialog({ ...snapshot, version: snapshot.version + 1 }));
    await user.click(screen.getByRole("button", { name: "Save without 1" }));
    expect(remove).toHaveBeenCalledWith(spider.id, snapshot.version, expect.anything());
  });

  it("lists windows of another workspace unticked, and saves only the ticked ones", async () => {
    const other = (key: string, title: string) => ({ key, applicationId: "chrome", title, workspace: "Uni" });
    vi.spyOn(api, "discoverCapture").mockResolvedValue({
      apps: [{ applicationId: "code", windowCount: 1, windows: [{ key: "101:1:app", title: "main.rs" }], tabCount: 0, folderCount: 0 }],
      otherWindows: [other("1:10:chrome", "Essay"), other("2:10:chrome", "Library")],
      repositories: [],
      monitorCount: 1,
      warnings: [],
      excludedWindows: 0,
      minimizedWindows: 0,
    });
    const capture = vi.spyOn(api, "capture").mockRejectedValue({ code: "conflict", message: "stop here" });
    const user = userEvent.setup();
    render(<CaptureReview workspace="w" label="Spider" onSaved={() => {}} onClose={() => {}} />);
    const essay = await screen.findByRole("checkbox", { name: /Essay/ });
    expect(essay).not.toBeChecked();
    expect(screen.getByRole("checkbox", { name: /Library/ })).not.toBeChecked();
    expect(screen.getAllByText("belongs to “Uni”")).toHaveLength(2);
    await user.click(essay);
    await user.click(screen.getByRole("button", { name: "Save snapshot" }));
    expect(capture).toHaveBeenCalledWith(
      expect.objectContaining({ only: ["code"], includeWindows: ["1:10:chrome"] }),
    );
  });

  it("leaves out one of a program's windows, and goes with the program's own box", async () => {
    const window = (n: number, title: string) => ({ key: `${n}:9:explorer`, title });
    vi.spyOn(api, "discoverCapture").mockResolvedValue({
      apps: [
        { applicationId: "explorer", windowCount: 2, windows: [window(1, "Work"), window(2, "Private")], tabCount: 0, folderCount: 2 },
        { applicationId: "code", windowCount: 1, windows: [{ key: "3:8:code", title: "main.rs" }], tabCount: 0, folderCount: 0 },
      ],
      otherWindows: [],
      repositories: [],
      monitorCount: 1,
      warnings: [],
      excludedWindows: 0,
      minimizedWindows: 0,
    });
    const capture = vi.spyOn(api, "capture").mockRejectedValue({ code: "conflict", message: "stop here" });
    const user = userEvent.setup();
    render(<CaptureReview workspace="w" label="Spider" onSaved={() => {}} onClose={() => {}} />);
    const explorer = await screen.findByRole("checkbox", { name: /Explorer/ });
    await user.click(screen.getByText("Choose windows"));
    // A program with one window has just its own box.
    expect(screen.queryByRole("checkbox", { name: "main.rs" })).not.toBeInTheDocument();
    const work = screen.getByRole("checkbox", { name: "Work" });
    const secret = screen.getByRole("checkbox", { name: "Private" });
    const save = async () => {
      await user.click(screen.getByRole("button", { name: "Save snapshot" }));
      return capture.mock.lastCall![0];
    };
    expect(await save()).toMatchObject({ only: ["explorer", "code"], withoutWindows: [] });

    await user.click(secret);
    expect(explorer).toBeChecked();
    expect(explorer).toBePartiallyChecked();
    expect(await save()).toMatchObject({ only: ["explorer", "code"], withoutWindows: ["2:9:explorer"] });

    await user.click(work);
    expect(explorer).not.toBeChecked();
    expect(await save()).toMatchObject({ only: ["code"], withoutWindows: ["1:9:explorer", "2:9:explorer"] });

    await user.click(work);
    expect(secret).not.toBeChecked();
    expect(await save()).toMatchObject({ only: ["code", "explorer"], withoutWindows: ["2:9:explorer"] });

    await user.click(explorer);
    await user.click(explorer);
    expect(work).toBeChecked();
    expect(secret).toBeChecked();
    expect(await save()).toMatchObject({ withoutWindows: [] });
  });

  it("says so when every open window belongs to another workspace", async () => {
    vi.spyOn(api, "discoverCapture").mockResolvedValue({
      apps: [],
      otherWindows: [{ key: "1:10:chrome", applicationId: "chrome", title: "Essay", workspace: "Uni" }],
      repositories: [],
      monitorCount: 1,
      warnings: [],
      excludedWindows: 0,
      minimizedWindows: 0,
    });
    render(<CaptureReview workspace="w" label="Spider" onSaved={() => {}} onClose={() => {}} />);
    expect(await screen.findByText("The windows open now belong to other workspaces.")).toBeInTheDocument();
    expect(screen.queryByText("No windows were found to save.")).not.toBeInTheDocument();
  });

  it("says when a save put you in the workspace", async () => {
    vi.spyOn(api, "discoverCapture").mockResolvedValue({
      apps: [{ applicationId: "code", windowCount: 1, windows: [], tabCount: 0, folderCount: 0 }],
      otherWindows: [],
      repositories: [],
      monitorCount: 1,
      warnings: [],
      excludedWindows: 0,
      minimizedWindows: 0,
    });
    const snapshot = await api.getSnapshot((await workspaceNamed("Spider")).id);
    const entered = "You are now in “Spider”. “Uni” keeps its last save (v3).";
    vi.spyOn(api, "capture").mockResolvedValue({
      snapshot,
      identicalToPrevious: false,
      warnings: [],
      excludedWindows: 0,
      minimizedWindows: 0,
      leftOutWindows: 0,
      entered,
      pinnedVersion: null,
      autoPruned: [],
    });
    const user = userEvent.setup();
    render(
      <CaptureCard workspace="w" label="Spider" disabled={false} first onOpenKeyHandled={() => {}} onCaptured={() => {}} />,
    );
    await user.click(screen.getByRole("button", { name: /Capture/ }));
    await user.click(await screen.findByRole("button", { name: "Save snapshot" }));
    expect(await screen.findByText(new RegExp(entered.replace(/[().]/g, "\\$&")))).toBeInTheDocument();
  });

  it("counts one app as one app when offering to resume", async () => {
    const spider = await workspaceNamed("Spider");
    const snapshot = await api.getSnapshot(spider.id);
    vi.spyOn(api, "getSnapshot").mockResolvedValue({ ...snapshot, applications: snapshot.applications.slice(0, 1) });
    render(<ResumeDialog workspace={spider} onResume={() => {}} onClose={() => {}} />);
    expect(await screen.findByText("1 app")).toBeInTheDocument();
  });

  it("shows the pinned version when offering to resume, as that is what comes back", async () => {
    const spider = await workspaceNamed("Spider");
    const get = vi.spyOn(api, "getSnapshot");
    render(<ResumeDialog workspace={{ ...spider, pinnedVersion: 1 }} onResume={() => {}} onClose={() => {}} />);
    expect(await screen.findByText("Its pinned version (v1)")).toBeInTheDocument();
    expect(get).toHaveBeenCalledWith(spider.id, 1);
  });
});

describe("Failures and values that were not shown", () => {
  it("says why the start and stop commands couldn't be read", async () => {
    vi.spyOn(api, "getWorkspaceCommands").mockRejectedValue({ code: "internal", message: "commands unreadable" });
    const user = await open("Spider");
    await user.click(screen.getByRole("tab", { name: "Focus rules" }));
    expect(await screen.findByText("commands unreadable")).toBeInTheDocument();
  });

  it("says why the browser extension's state couldn't be read", async () => {
    vi.spyOn(api, "getBrowserStatus").mockRejectedValue({ code: "internal", message: "registry unreadable" });
    const user = await open("Chess");
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await user.click(await screen.findByRole("button", { name: "Capture" }));
    expect(await screen.findByText("registry unreadable")).toBeInTheDocument();
  });

  it("shows a checkpoint interval set by hand, and reads out the current shortcut", async () => {
    const settings = await api.getSettings();
    vi.spyOn(api, "getSettings").mockResolvedValue({ ...settings, app: { ...settings.app, checkpointMinutes: 15 } });
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: "Settings" }));
    expect(await screen.findByDisplayValue("Every 15 minutes")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Switcher shortcut: Ctrl+Alt+W" })).toBeInTheDocument();
  });
});

describe("Nothing lost or stranded", () => {
  it("keeps a running restore when the same one is asked for again", async () => {
    const never = new Promise<never>(() => {});
    const restore = vi.spyOn(api, "restore").mockReturnValue(never);
    const switched = vi.spyOn(api, "switchWorkspace").mockReturnValue(never);
    const user = await open("Spider");
    await user.keyboard("{Control>}{Enter}{/Control}");
    await screen.findByRole("button", { name: "Cancel" });
    await user.keyboard("{Control>}k{/Control}");
    await user.keyboard("to spider{Enter}");
    if (screen.queryByRole("dialog")) throw new Error("the palette found no restore for Spider");
    expect(await screen.findByText(/A restore is already running here/)).toBeInTheDocument();
    expect(restore.mock.calls.length + switched.mock.calls.length).toBe(1);
    expect(screen.getByRole("button", { name: "Cancel" })).toBeInTheDocument();
  });

  it("keeps unsaved settings when you go elsewhere and come back", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await user.click(await screen.findByRole("switch", { name: /^Notifications/ }));
    const changed = (screen.getByRole("switch", { name: /^Notifications/ }) as HTMLInputElement).checked;
    await user.click(screen.getByText("Chess", { selector: ".ws-name" }));
    await screen.findByRole("heading", { level: 1, name: /^Chess/ });
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const toggle = await screen.findByRole("switch", { name: /^Notifications/ });
    expect((toggle as HTMLInputElement).checked).toBe(changed);
    expect(screen.getByRole("region", { name: "Unsaved changes" })).toBeInTheDocument();
  });

  it("keeps edits made while settings are being saved, and takes what the backend tidied", async () => {
    let reply!: () => void;
    vi.spyOn(api, "saveSettings").mockImplementation(
      (sent: Settings) =>
        new Promise((resolve) => {
          reply = () => resolve({ ...sent, logLevel: "warn" });
        }),
    );
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const notifications = () => screen.getByRole("switch", { name: /^Notifications/ }) as HTMLInputElement;
    const tray = () => screen.getByRole("switch", { name: /^Keep running in the tray/ }) as HTMLInputElement;
    await screen.findByRole("switch", { name: /^Notifications/ });
    await user.click(notifications());
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    const before = tray().checked;
    await user.click(tray());
    await act(async () => reply());
    expect(tray().checked).toBe(!before);
    expect(screen.getByRole("region", { name: "Unsaved changes" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Advanced" }));
    expect(screen.getByRole("combobox", { name: "Detail level" })).toHaveValue("warn");
  });

  it("returns the focus to the menu button after a dialog from the menu", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: "More actions" }));
    await user.click(screen.getByRole("menuitem", { name: "Delete…" }));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("button", { name: "More actions" })).toHaveFocus();
  });

  it("keeps the palette's keys working after a click on blank space in it", async () => {
    const user = await open("Spider");
    await user.keyboard("{Control>}k{/Control}");
    await user.click(await screen.findByText("to move", { exact: false }));
    expect(screen.getByRole("combobox")).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("keeps a typed command when it could not be saved", async () => {
    vi.spyOn(api, "setWorkspaceCommands").mockRejectedValue({ code: "conflict", message: "Not saved." });
    const user = await open("Spider");
    await user.click(screen.getByRole("tab", { name: "Focus rules" }));
    const line = await screen.findByRole("textbox", { name: "Command to run when entering" });
    await user.type(line, "npm start{Enter}");
    expect(await screen.findByText("Not saved.")).toBeInTheDocument();
    expect(line).toHaveValue("npm start");
  });

  it("keeps a typed program name when its rule could not be saved", async () => {
    vi.spyOn(api, "setCleanupConfig").mockRejectedValue({ code: "conflict", message: "Not saved." });
    const user = await open("Spider");
    await user.click(screen.getByRole("tab", { name: "Focus rules" }));
    await user.click((await screen.findAllByRole("button", { name: "Add program…" }))[0]!);
    const typed = screen.getByRole("textbox", { name: "Program name" });
    await user.type(typed, "explorer{Enter}");
    expect(await within(screen.getByRole("dialog")).findByText("Not saved.")).toBeInTheDocument();
    expect(typed).toHaveValue("explorer");
  });

  it.each([
    ["fails", () => Promise.reject({ code: "internal", message: "no desktop" })],
    ["never answers", () => new Promise<string[]>(() => {})],
  ])("lets a workspace be deleted when the desktop icon lookup %s", async (_, lookup) => {
    vi.useFakeTimers();
    vi.spyOn(api, "getWorkspaceShortcuts").mockImplementation(lookup);
    render(<DeleteWorkspaceDialog workspace="w" name="Spider" snapshotCount={1} onDeleted={() => {}} onClose={() => {}} />);
    await act(() => vi.advanceTimersByTimeAsync(5000));
    expect(screen.getByRole("button", { name: "Delete workspace" })).toBeEnabled();
    expect(screen.getByText(/Couldn't check for desktop icons/)).toBeInTheDocument();
  });
});

describe("A restore while its page isn't showing", () => {
  /** A restore that ends when the test says so. */
  async function held() {
    const spider = await workspaceNamed("Spider");
    const report = await api.restore({ workspace: spider.id });
    let finish!: (r: RestoreReport) => void;
    let fail!: (e: unknown) => void;
    const promise = new Promise<RestoreReport>((resolve, reject) => {
      finish = resolve;
      fail = reject;
    });
    const restore = vi.spyOn(api, "restore").mockReturnValue(promise);
    const progress = (message: string) => act(() => emit("restore://progress", { workspace: spider.id, message }));
    const waiting = (...windows: string[]) =>
      act(() =>
        emit("restore://waiting", {
          workspace: spider.id,
          windows: windows.map((w, i) => ({ applicationId: `notes${i}`, windows: w })),
        }),
      );
    return { report, finish, fail, restore, progress, waiting };
  }

  type User = ReturnType<typeof userEvent.setup>;
  async function goTo(user: User, name: string) {
    await user.click(screen.getByText(name, { selector: ".ws-name" }));
    await screen.findByRole("heading", { level: 1, name: new RegExp(`^${name}`) });
  }

  /** Starts from Spider's page, or from another one through the palette. */
  async function startSpider(from = "Spider") {
    const user = userEvent.setup();
    render(
      <StrictMode>
        <App />
      </StrictMode>,
    );
    await user.click(await screen.findByText(from, { selector: ".ws-name" }));
    await screen.findByRole("heading", { level: 1, name: new RegExp(`^${from}`) });
    if (from === "Spider") await user.keyboard("{Control>}{Enter}{/Control}");
    // (The Enter must not also press the sidebar button that gets the focus back.)
    else await user.keyboard("{Control>}k{/Control}restore spider{Enter}");
    await screen.findByRole("button", { name: "Cancel" });
    return user;
  }

  it("is still running on return, with its lines and a working Cancel", async () => {
    const { restore, progress } = await held();
    const cancel = vi.spyOn(api, "cancelRestore");
    const user = await startSpider();
    await progress("Opening the editor");
    await goTo(user, "Chess");
    expect(screen.queryByRole("button", { name: "Cancel" })).not.toBeInTheDocument();
    await progress("Opening the browser");
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await goTo(user, "Spider");

    const lines = screen.getAllByRole("listitem").map((l) => l.textContent);
    expect(lines.filter((l) => l?.startsWith("Opening"))).toEqual(["Opening the editor", "Opening the browser"]);
    expect(restore).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(cancel).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Cancelling…" })).toBeDisabled();
  });

  it("names what it is waiting for and finishes without it from the keyboard, once", async () => {
    const { waiting } = await held();
    const ask = vi.spyOn(api, "finishRestore");
    const user = await startSpider();
    expect(screen.queryByRole("button", { name: /^Finish without/ })).not.toBeInTheDocument();

    await waiting("“Oak”");
    const button = screen.getByRole("button", { name: "Finish without it" });
    // Read out: inside the panel's live region, and describing the button.
    expect(button.closest("[aria-live='polite']")).not.toBeNull();
    expect(button).toHaveAccessibleDescription(/Still waiting for:.*“Oak”/);
    for (let i = 0; i < 60 && document.activeElement !== button; i++) await user.tab();
    expect(button).toHaveFocus();
    await user.keyboard("{Enter}");
    await user.keyboard("{Enter}");
    expect(ask).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Finishing…" })).toBeDisabled();
  });

  it("takes the offer back when the window arrives, and words it for several", async () => {
    const { waiting } = await held();
    await startSpider();
    await waiting("“Oak”", "“Elm”");
    expect(screen.getByRole("button", { name: "Finish without them" })).toBeEnabled();
    await waiting();
    expect(screen.queryByRole("button", { name: /^Finish/ })).not.toBeInTheDocument();
    expect(screen.queryByText("Still waiting for:")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeEnabled();
  });

  it("says when it finished elsewhere, and keeps the report until closed", async () => {
    const { report, finish } = await held();
    const user = await startSpider();
    await goTo(user, "Chess");
    await act(async () => finish(report));
    expect(await screen.findByText("“Spider” needs attention: 1 problem")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Open" }));
    expect(await screen.findByRole("heading", { name: /^Restore finished/ })).toBeInTheDocument();
    await goTo(user, "Chess");
    await goTo(user, "Spider");
    // The old report doesn't stand in the way of the next restore.
    expect(screen.getByRole("button", { name: /^Restore Ctrl/ })).toBeEnabled();
    await user.click(screen.getByRole("button", { name: "Close" }));
    await goTo(user, "Chess");
    await goTo(user, "Spider");
    expect(screen.queryByRole("heading", { name: /^Restore finished/ })).not.toBeInTheDocument();
  });

  it("shows on return why it failed while away", async () => {
    const { fail, restore } = await held();
    // The page mounts with the request waiting, so StrictMode runs it twice.
    const user = await startSpider("Chess");
    await user.click(screen.getByRole("button", { name: "Timeline" }));
    await act(async () => fail({ code: "conflict", message: "Another restore holds the lock." }));
    expect(
      await screen.findByText("“Spider” could not be restored: Another restore holds the lock."),
    ).toBeInTheDocument();
    await goTo(user, "Spider");
    expect(screen.getByText("Another restore holds the lock.")).toBeInTheDocument();
    expect(restore).toHaveBeenCalledTimes(1);
  });
});

describe("A restore started outside the window", () => {
  const at = async (lines: string[], ...waiting: string[]) => {
    const spider = await workspaceNamed("Spider");
    return {
      workspace: spider.id,
      label: "Spider",
      lines,
      waiting: waiting.map((windows) => ({ applicationId: "notes", windows })),
    };
  };
  const tell = (now: Awaited<ReturnType<typeof at>> | null) => act(() => emit("restore://outside", now));
  const openSpider = async () => {
    const user = userEvent.setup();
    render(
      <StrictMode>
        <App />
      </StrictMode>,
    );
    await user.click(await screen.findByText("Spider", { selector: ".ws-name" }));
    await screen.findByRole("heading", { level: 1, name: /^Spider/ });
    return user;
  };

  it("shows its progress with Finish and Cancel, and goes when it ends", async () => {
    const cancel = vi.spyOn(api, "cancelRestore");
    const finish = vi.spyOn(api, "finishRestore");
    const user = await openSpider();
    await tell(await at([]));
    expect(screen.getByRole("heading", { name: /^Switching to · Spider/ })).toBeInTheDocument();
    await tell(await at(["starting code"]));
    expect(screen.getByText("starting code")).toBeInTheDocument();

    await tell(await at(["starting code"], "“Oak”"));
    await user.click(screen.getByRole("button", { name: "Finish without it" }));
    expect(finish).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(cancel).toHaveBeenCalledTimes(1);
    await tell(await at(["starting code", "one more line"], "“Oak”"));
    expect(screen.getByRole("button", { name: "Cancelling…" })).toBeDisabled();

    await tell(null);
    expect(screen.queryByRole("heading", { name: /^Switching to/ })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Restore Ctrl/ })).toBeEnabled();
  });

  it("is there when the window only opens halfway through", async () => {
    vi.spyOn(api, "outsideRestore").mockResolvedValue(await at(["starting code"], "“Oak”"));
    await openSpider();
    expect(await screen.findByRole("button", { name: "Finish without it" })).toBeEnabled();
  });

  it("takes the place of the result of the workspace you are leaving", async () => {
    const user = await openSpider();
    await user.click(screen.getByRole("button", { name: /^Restore Ctrl/ }));
    await screen.findByRole("heading", { name: /^Restore finished/ });
    const uni = await workspaceNamed("Uni");
    await tell({ workspace: uni.id, label: "Uni", lines: ["starting code"], waiting: [] });
    expect(await screen.findByRole("heading", { level: 1, name: /^Uni/ })).toBeInTheDocument();
    expect(screen.getByText("starting code")).toBeInTheDocument();
    await tell(null);
    await user.click(screen.getByText("Spider", { selector: ".ws-name" }));
    await screen.findByRole("heading", { level: 1, name: /^Spider/ });
    expect(screen.queryByRole("heading", { name: /^Restore finished/ })).not.toBeInTheDocument();
  });

  it("leaves the page you are on alone when it shows no old result", async () => {
    await openSpider();
    const uni = await workspaceNamed("Uni");
    await tell({ workspace: uni.id, label: "Uni", lines: [], waiting: [] });
    expect(screen.getByRole("heading", { level: 1, name: /^Spider/ })).toBeInTheDocument();
  });

  it("leaves a finished report alone when none is running", async () => {
    const user = await openSpider();
    await user.click(screen.getByRole("button", { name: /^Restore Ctrl/ }));
    expect(await screen.findByRole("heading", { name: /^Restore finished/ })).toBeInTheDocument();
    await tell(null);
    expect(screen.getByRole("heading", { name: /^Restore finished/ })).toBeInTheDocument();
  });
});

describe("Closing the window for the first time", () => {
  it.each([
    ["Keep running", true],
    ["Quit", false],
  ])("answers with '%s'", async (button, keepRunning) => {
    const answer = vi.spyOn(api, "answerCloseQuestion").mockResolvedValue(undefined);
    const user = await open("Spider");
    await act(() => emit("ui://close-asked"));
    expect(await screen.findByRole("dialog", { name: "Keep ContextFlow running?" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: button }));
    expect(answer).toHaveBeenCalledWith(keepRunning);
  });

  it("goes away on Escape, even if the answer can't be sent", async () => {
    const answer = vi.spyOn(api, "answerCloseQuestion").mockRejectedValue({ code: "internal", message: "no" });
    const user = await open("Spider");
    await act(() => emit("ui://close-asked"));
    await screen.findByRole("dialog", { name: "Keep ContextFlow running?" });
    await user.keyboard("{Escape}");
    expect(answer).toHaveBeenCalledWith(null);
    await vi.waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });
});

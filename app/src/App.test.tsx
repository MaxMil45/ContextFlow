// The interface against the sample backend. Each test guards something that
// was fixed by looking at the real screens, so it can't quietly come back.

import { emit } from "@tauri-apps/api/event";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { App } from "./App";
import { mockCalls } from "./dev/mockBackend";
import { PICTURES_PRIVATE_BROWSING, PICTURES_WHY } from "./pictures";
import { api, type OldVersions, type Settings } from "./ipc/client";

/** Open the app and pick a workspace in the sidebar by name. */
async function open(name: string) {
  const user = userEvent.setup();
  render(<App />);
  await user.click(await screen.findByText(name, { selector: ".ws-name" }));
  await screen.findByRole("heading", { level: 1, name: new RegExp(`^${name}`) });
  return user;
}

describe("Overview", () => {
  it("refreshes on focus without switching workspaces or losing a rename", async () => {
    const list = await api.listWorkspaces(false);
    const first = list[0]!;
    const spy = vi.spyOn(api, "listWorkspaces").mockResolvedValue(list);
    try {
      const user = userEvent.setup();
      render(<App />);
      await screen.findByRole("heading", { level: 1, name: new RegExp("^" + first.name) });
      await user.keyboard("{F2}");
      const dialog = within(await screen.findByRole("dialog"));
      const input = dialog.getByDisplayValue(first.name);
      await user.type(input, " draft");
      spy.mockResolvedValue([{ ...first, id: "outside", name: "Meadow" }, ...list]);
      spy.mockClear();
      fireEvent.focus(window);
      expect(spy).not.toHaveBeenCalled();
      expect(input).toHaveValue(first.name + " draft");
      expect(input).toBeInTheDocument();
      await user.keyboard("{Escape}");
      fireEvent.focus(window);
      expect(await screen.findByText("Meadow", { selector: ".ws-name" })).toBeInTheDocument();
      expect(screen.getByRole("heading", { level: 1, name: new RegExp("^" + first.name) })).toBeInTheDocument();
    } finally {
      spy.mockRestore();
    }
  });

  it("shows where you left off before the save controls", async () => {
    await open("Spider");
    const left = await screen.findByText("Where you left off");
    const capture = screen.getByText("Save what's open now");
    // DOCUMENT_POSITION_FOLLOWING: `capture` comes after `left`.
    expect(left.compareDocumentPosition(capture) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.getByText(/Fixing the retry logic/)).toBeInTheDocument();
  });

  it("shows tabs and folders next to windows", async () => {
    await open("Spider");
    expect(await screen.findByText("1 window · 7 tabs")).toBeInTheDocument();
    expect(screen.getAllByText("2 windows · 2 folders").length).toBeGreaterThan(0);
  });

  it("offers no save setting before anything is saved", async () => {
    await open("Brand new workspace");
    expect(await screen.findByRole("heading", { name: "Nothing saved yet" })).toBeInTheDocument();
    expect(screen.queryByText("When you leave this workspace")).not.toBeInTheDocument();
    expect(screen.getByText("Save what's open now")).toBeInTheDocument();
  });
});

describe("How it looked", () => {
  const asked = () => mockCalls.filter((c) => c.cmd === "get_desk_preview").map((c) => c.args.version);

  it("draws the version the backend would restore, and says which", async () => {
    // The newest version is 4, but the restore would use 2 with these displays.
    const real = await api.getDeskPreview("Spider");
    const spy = vi.spyOn(api, "getDeskPreview").mockResolvedValue({ ...real, version: 2, fitsDisplays: true });
    try {
      await open("Spider");
      const card = within(await screen.findByRole("region", { name: "How it looked" }));
      expect(card.getByText(/^Where the windows were in v2, .* because it was saved with the displays/)).toBeInTheDocument();
      expect(card.getByRole("img", { name: /^2 displays\. 6 windows\. Open: .*Minimized: Spotify\.$/ })).toBeInTheDocument();
      // The card under it is about the same version.
      expect(mockCalls.filter((c) => c.cmd === "get_snapshot").at(-1)?.args.version).toBe(2);
    } finally {
      spy.mockRestore();
    }
  });

  it("leaves the choice to the backend until a version is picked, like Restore", async () => {
    const user = await open("Spider");
    await screen.findByRole("region", { name: "How it looked" });
    expect(asked().every((v) => v === null)).toBe(true);
    await user.click(screen.getByRole("tab", { name: /History/ }));
    await user.click(await screen.findByRole("button", { name: /Version 2/ }));
    await user.click(screen.getByRole("tab", { name: "Overview" }));
    expect(await screen.findByText(/^Where the windows were in v2,/)).toBeInTheDocument();
    expect(asked().at(-1)).toBe(2);
  });

  it("shows real pictures only once they are turned on, after saying why they are off", async () => {
    const user = await open("Spider");
    const card = within(await screen.findByRole("region", { name: "How it looked" }));
    expect(await card.findByText(PICTURES_WHY)).toBeInTheDocument();
    expect(card.getByText(PICTURES_PRIVATE_BROWSING)).toBeInTheDocument();
    expect(mockCalls.some((c) => c.cmd === "set_window_pictures")).toBe(false);
    const spy = vi.spyOn(api, "getDeskPictures").mockResolvedValue({ on: true, taken: false, windows: [] });
    try {
      await user.click(card.getByRole("button", { name: "Show real pictures" }));
      expect(await card.findByText(/^There are no pictures of this version\./)).toBeInTheDocument();
      expect(mockCalls.find((c) => c.cmd === "set_window_pictures")?.args).toEqual({ on: true });
      expect(card.queryByText(PICTURES_WHY)).not.toBeInTheDocument();
    } finally {
      spy.mockRestore();
      await api.setWindowPictures(false);
    }
  });

  it("says in Settings that turning them off deletes them", async () => {
    await api.setWindowPictures(true);
    try {
      const user = await open("Spider");
      await user.click(screen.getByRole("button", { name: "Settings" }));
      await user.click(await screen.findByRole("button", { name: "Capture" }));
      const toggle = await screen.findByRole("switch", { name: /Pictures of the saved windows/ });
      expect(toggle).toBeChecked();
      expect(screen.queryByText(/deletes every picture/)).not.toBeInTheDocument();
      await user.click(toggle);
      expect(screen.getByText(/Saving this change deletes every picture/)).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: /^Save/ }));
      await waitFor(() => {
        const sent = mockCalls.filter((c) => c.cmd === "save_settings").at(-1);
        expect((sent?.args as { settings: Settings }).settings.capture.windowPictures).toBe(false);
      });
    } finally {
      await api.setWindowPictures(false);
    }
  });

  it("shows no picture before anything is saved, and says why when there can't be one", async () => {
    const user = await open("Brand new workspace");
    await screen.findByRole("heading", { name: "Nothing saved yet" });
    expect(screen.queryByRole("region", { name: "How it looked" })).not.toBeInTheDocument();
    const spy = vi.spyOn(api, "getDeskPreview").mockRejectedValue({ code: "internal", message: "v1 is damaged" });
    try {
      await user.click(screen.getByText("Uni", { selector: ".ws-name" }));
      expect(await screen.findByText("There is no picture: v1 is damaged")).toBeInTheDocument();
    } finally {
      spy.mockRestore();
    }
  });
});

describe("First run", () => {
  it("keeps saying what to do next until there is a second workspace", async () => {
    const spider = (await api.listWorkspaces(false)).find((w) => w.name === "Spider")!;
    const spy = vi.spyOn(api, "listWorkspaces").mockResolvedValue([spider]);
    try {
      const user = await open("Spider");
      const next = within(await screen.findByRole("region", { name: "What to do next" }));
      // Nothing to switch to yet, so no tip about switching.
      expect(screen.queryByText(/^Tip: press/)).not.toBeInTheDocument();
      await user.click(next.getByRole("button", { name: "New workspace" }));
      expect(await screen.findByRole("dialog", { name: /New workspace/ })).toBeInTheDocument();
      await user.keyboard("{Escape}");
      await user.click(next.getByRole("button", { name: "Dismiss" }));
      expect(screen.queryByRole("region", { name: "What to do next" })).not.toBeInTheDocument();
    } finally {
      spy.mockRestore();
      localStorage.removeItem("contextflow.tip.second");
    }
  });

  it("says nothing about a next step once there are two", async () => {
    await open("Spider");
    expect(await screen.findByText(/^Tip: press/)).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "What to do next" })).not.toBeInTheDocument();
  });

  it("warns that a new workspace's first save may be the desk of the one you are in", async () => {
    const user = await open("Brand new workspace");
    await user.click(screen.getByRole("button", { name: "Capture…" }));
    expect(await screen.findByText(/You are in “Spider” now/)).toHaveTextContent(
      "Untick what doesn't belong in “Brand new workspace”",
    );
  });

  it("doesn't warn when saving the workspace you are in", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: "Capture…" }));
    await screen.findByText(/Tick what should go into this snapshot/);
    expect(screen.queryByText(/You are in “/)).not.toBeInTheDocument();
  });

  it("counts one saved app as one", async () => {
    const list = await api.listWorkspaces(false);
    const desk = { ...list.find((w) => w.name === "Spider")!, name: "My desk" };
    const snapshot = await api.getSnapshot(desk.id);
    let now: (typeof desk)[] = [];
    const spies = [
      vi.spyOn(api, "listWorkspaces").mockImplementation(async () => now),
      vi.spyOn(api, "createWorkspace").mockImplementation(async () => {
        now = [desk];
        return desk;
      }),
      vi.spyOn(api, "capture").mockResolvedValue({
        snapshot: { ...snapshot, applications: snapshot.applications.slice(0, 1) },
        identicalToPrevious: false,
        warnings: [],
        excludedWindows: 0,
        minimizedWindows: 0,
        leftOutWindows: 0,
        entered: null,
        pinnedVersion: null,
        autoPruned: [],
      }),
    ];
    try {
      const user = userEvent.setup();
      render(<App />);
      await user.click(await screen.findByRole("button", { name: "Save what's open now" }));
      expect(await screen.findByText(/^Saved 1 app as “My desk”/)).toBeInTheDocument();
    } finally {
      spies.forEach((s) => s.mockRestore());
    }
  });

  it("still says why the desk wasn't saved once the new workspace is showing", async () => {
    const sample = (await api.listWorkspaces(false)).find((w) => w.latest === null)!;
    const desk = { ...sample, name: "My desk" };
    let list: (typeof desk)[] = [];
    const spies = [
      vi.spyOn(api, "listWorkspaces").mockImplementation(async () => list),
      vi.spyOn(api, "createWorkspace").mockImplementation(async () => {
        list = [desk];
        return desk;
      }),
      vi.spyOn(api, "capture").mockRejectedValue({ code: "conflict", message: "Nothing is open to save." }),
    ];
    try {
      const user = userEvent.setup();
      render(<App />);
      await user.click(await screen.findByRole("button", { name: "Save what's open now" }));
      expect(await screen.findByRole("heading", { level: 1, name: /^My desk/ })).toBeInTheDocument();
      expect(await screen.findByText(/could not be saved: Nothing is open to save/)).toBeInTheDocument();
    } finally {
      spies.forEach((s) => s.mockRestore());
    }
  });
});

describe("History", () => {
  it("names the version on one line and offers to delete older ones", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("tab", { name: /History/ }));
    expect(await screen.findByRole("heading", { name: /Version 4/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Delete older…" })).toBeInTheDocument();
    // The same summary as the Overview, tabs and folders included.
    expect(screen.getByText("1 window · 7 tabs")).toBeInTheDocument();
  });

  /** Open the question with `plan` as what the storage says would happen. */
  async function askToDelete(plan: OldVersions) {
    vi.spyOn(api, "previewDeleteOldSnapshots").mockResolvedValue(plan);
    const user = await open("Spider");
    await user.click(screen.getByRole("tab", { name: /History/ }));
    await user.click(await screen.findByRole("button", { name: "Delete older…" }));
    return { user, dialog: within(await screen.findByRole("dialog")) };
  }

  it("says which versions go and which stay, and deletes only those", async () => {
    try {
      const { user, dialog } = await askToDelete({
        delete: [4, 3, 1],
        keep: [
          { version: 9, because: "newest" },
          { version: 8, because: "automatic" },
          { version: 7, because: "automatic" },
          { version: 6, because: "savedByHand" },
          { version: 5, because: "screens" },
          { version: 2, because: "pinned" },
        ],
      });
      expect(await dialog.findByText(/permanently deletes 3 versions/)).toHaveTextContent("v1, v3 and v4");
      expect(dialog.getByText("6 versions stay:")).toBeInTheDocument();
      expect(dialog.getAllByRole("listitem").map((l) => l.textContent)).toEqual([
        "v9: the newest",
        "v2: pinned",
        "v6: the newest one that wasn't saved automatically",
        "v7 and v8: saved automatically (ContextFlow keeps the newest 5, or all if fewer)",
        "v5: the newest for another set of screens",
      ]);
      await user.click(dialog.getByRole("button", { name: "Delete 3 versions" }));
      expect(await screen.findByText("Deleted 3 older versions of “Spider”")).toBeInTheDocument();
      expect(mockCalls.filter((c) => c.cmd === "delete_old_snapshots").at(-1)?.args.versions).toEqual([4, 3, 1]);
    } finally {
      vi.restoreAllMocks();
    }
  });

  it("can't delete older versions when there are none", async () => {
    try {
      const { dialog } = await askToDelete({
        delete: [],
        keep: [
          { version: 2, because: "newest" },
          { version: 1, because: "automatic" },
        ],
      });
      expect(await dialog.findByText(/has no older versions to delete/)).toBeInTheDocument();
      expect(dialog.getByText("v1: saved automatically (ContextFlow keeps the newest 5, or all if fewer)")).toBeInTheDocument();
      expect(dialog.getByRole("button", { name: "Delete older versions" })).toBeDisabled();
    } finally {
      vi.restoreAllMocks();
    }
  });

  it("deletes nothing when what would go can't be read, and says when nothing went", async () => {
    try {
      const { user, dialog } = await askToDelete({ delete: [1], keep: [{ version: 2, because: "newest" }] });
      vi.spyOn(api, "deleteOldSnapshots").mockResolvedValue([]);
      await user.click(await dialog.findByRole("button", { name: "Delete 1 version" }));
      expect(await screen.findByText(/Nothing was deleted/)).toBeInTheDocument();

      vi.spyOn(api, "previewDeleteOldSnapshots").mockRejectedValue({ code: "busy", message: "In use." });
      await user.click(screen.getByRole("button", { name: "Delete older…" }));
      const again = within(await screen.findByRole("dialog"));
      expect(await again.findByText(/In use/)).toBeInTheDocument();
      expect(again.getByRole("button", { name: "Delete older versions" })).toBeDisabled();
    } finally {
      vi.restoreAllMocks();
    }
  });

  it("offers no 'Delete older' with a single version", async () => {
    const user = await open("Chess");
    await user.click(screen.getByRole("tab", { name: /History/ }));
    await screen.findByRole("heading", { name: /Version 1/ });
    expect(screen.queryByRole("button", { name: "Delete older…" })).not.toBeInTheDocument();
  });
});

describe("Restore", () => {
  it("previews with 'Running' and 'Will start', never 'Skipped'", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: /Preview/ }));
    expect(await screen.findByText("Restore preview", { exact: false })).toBeInTheDocument();
    expect((await screen.findAllByText("Running")).length).toBeGreaterThan(0);
    expect(screen.getAllByText("Will start").length).toBeGreaterThan(0);
    expect(screen.queryByText("Skipped")).not.toBeInTheDocument();
  });

  it("after a failure says it is finished and offers a retry by program name", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: /Preview/ }));
    await user.click(await screen.findByRole("button", { name: "Start restore" }));
    expect(await screen.findByText(/Restore finished/)).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Retry Spotify" })).toBeInTheDocument();
    expect(screen.getByText("its window did not appear within 30 seconds")).toBeInTheDocument();
  });
});

describe("Command palette", () => {
  it("keeps Tab on its search box instead of the page behind", async () => {
    const user = await open("Spider");
    await user.keyboard("{Control>}k{/Control}");
    const palette = await screen.findByRole("dialog", { name: "Command palette" });
    const search = within(palette).getByRole("combobox");
    expect(search).toHaveFocus();
    await user.tab();
    expect(search).toHaveFocus();
    await user.tab({ shift: true });
    expect(search).toHaveFocus();
  });

  it("offers Put windows back for the active workspace", async () => {
    const user = await open("Spider");
    await user.keyboard("{Control>}k{/Control}");
    const palette = await screen.findByRole("dialog", { name: "Command palette" });
    const option = within(palette).getByRole("option", { name: /Put windows back/i });
    await user.click(option);
    expect(await screen.findByText(/Put 3 windows back for “Spider”/)).toBeInTheDocument();
    expect(mockCalls.some((c) => c.cmd === "put_windows_back")).toBe(true);
  });

  it("keeps Put windows back when screens change off by default in Settings", async () => {
    const user = await open("Spider");
    await user.keyboard("{Control>},{/Control}");
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    await user.click(within(nav).getByRole("button", { name: "Restore" }));
    const toggle = await screen.findByRole("switch", { name: /Put windows back when screens change/i });
    expect(toggle).not.toBeChecked();
    await user.click(toggle);
    expect(toggle).toBeChecked();
  });
});

describe("Saving when you leave", () => {
  it("is one switch: on for a normal workspace, off for one that always restores as captured", async () => {
    const user = await open("Spider");
    const toggle = await screen.findByRole("switch", { name: "Save this workspace when I leave it" });
    expect(toggle).toBeChecked();
    // While saving, the way a save is reported can be chosen.
    expect(screen.getByRole("radiogroup", { name: "How a save is reported" })).toBeInTheDocument();
    await user.click(toggle);
    expect(await screen.findByText(/Leaving it never saves anything or shows a message/)).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "Save this workspace when I leave it" })).not.toBeChecked();
    expect(screen.queryByRole("radiogroup", { name: "How a save is reported" })).not.toBeInTheDocument();
    // And back on.
    await user.click(screen.getByRole("switch", { name: "Save this workspace when I leave it" }));
    expect(await screen.findByRole("radiogroup", { name: "How a save is reported" })).toBeInTheDocument();
  });

  it("starts off for a workspace that is set to always restore as captured", async () => {
    await open("Chess");
    expect(await screen.findByRole("switch", { name: "Save this workspace when I leave it" })).not.toBeChecked();
  });

  /** Switch to `name` from the active workspace and wait for the finished report. */
  async function switchTo(name: string) {
    const user = await open(name);
    await user.click(screen.getByRole("button", { name: /Switch to this/ }));
    await screen.findByText(/Switch finished/);
  }

  it("says nothing about not saving the workspace you left when that is expected", async () => {
    // Chess is set not to save: leaving it must not raise a warning.
    await switchTo("Chess");
    expect(screen.queryByText(/not saved/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/Couldn't save/)).not.toBeInTheDocument();
    expect(screen.queryByText(/before switching/)).not.toBeInTheDocument();
  });

  it("still says so when a save that should have happened failed", async () => {
    await switchTo("Uni");
    expect(await screen.findByText(/Couldn't save/)).toBeInTheDocument();
    expect(screen.getByText(/the disk is full/)).toBeInTheDocument();
  });
});

describe("Removing an app from a workspace", () => {
  it("asks first, then saves a new version without it and keeps the old one", async () => {
    const user = await open("Spider");
    const remove = await screen.findByRole("button", { name: /^Remove .*Spotify.* from this workspace$/i });
    await user.click(remove);

    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/Saves a new version/)).toBeInTheDocument();
    expect(within(dialog).getByText(/Version 4 is kept/)).toBeInTheDocument();
    // Asking is not doing: the row is still there behind the dialog.
    expect(screen.getAllByRole("button", { name: /^Remove .* from this workspace$/ })).toHaveLength(5);

    await user.click(within(dialog).getByRole("button", { name: "Remove and save" }));
    await screen.findByText(/Saved version 5 of “Spider” without/);
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: /Remove .*Spotify/i })).not.toBeInTheDocument(),
    );

    // What was taken out doesn't take the place of your own note.
    expect(screen.getByText(/Fixing the retry logic/)).toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: /History/ }));
    expect(await screen.findByRole("heading", { name: /Version 5/ })).toBeInTheDocument();
  });

  it("lets you untick tabs and a folder, then saves a new version without them", async () => {
    const user = await open("Spider");
    await user.click(await screen.findByRole("button", { name: "Choose what to keep…" }));
    const dialog = await screen.findByRole("dialog");
    // Nothing is unticked yet, so there is nothing to save.
    expect(within(dialog).getByRole("button", { name: "Save new version" })).toBeDisabled();

    await user.click(within(dialog).getByText("7 tabs"));
    await user.click(within(dialog).getByRole("checkbox", { name: "Mail" }));
    await user.click(within(dialog).getByRole("checkbox", { name: "Calendar" }));
    await user.click(within(dialog).getByText("2 folders"));
    await user.click(within(dialog).getByRole("checkbox", { name: "C:\\work\\docs" }));
    await user.click(within(dialog).getByRole("button", { name: "Save without 3" }));

    await screen.findByText(/Saved version 5 of “Spider”/);
    await user.click(await screen.findByRole("button", { name: "Choose what to keep…" }));
    const again = await screen.findByRole("dialog");
    await user.click(within(again).getByText("5 tabs"));
    expect(within(again).queryByRole("checkbox", { name: "Mail" })).not.toBeInTheDocument();
    expect(within(again).getByRole("checkbox", { name: "Docs" })).toBeInTheDocument();
  });

  it("puts a remove button on every app row", async () => {
    await open("Chess");
    expect(await screen.findAllByRole("button", { name: /^Remove .* from this workspace$/ })).toHaveLength(5);
  });
});

describe("Safety and modal polish", () => {
  it("does not auto-focus the destructive button in a delete confirmation", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("tab", { name: /History/ }));
    await user.click(await screen.findByRole("button", { name: /Delete older/ }));
    const dialog = await screen.findByRole("dialog");
    const cancel = within(dialog).getByRole("button", { name: "Cancel" });
    expect(document.activeElement).toBe(cancel);
  });
});

describe("Theme", () => {
  it("applies Light, Dark and System immediately from Settings without showing the savebar", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const group = await screen.findByRole("radiogroup", { name: "Theme" });

    await user.click(within(group).getByRole("radio", { name: "Light" }));
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(screen.queryByRole("region", { name: "Unsaved changes" })).not.toBeInTheDocument();

    await user.click(within(group).getByRole("radio", { name: "Dark" }));
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(screen.queryByRole("region", { name: "Unsaved changes" })).not.toBeInTheDocument();

    await user.click(within(group).getByRole("radio", { name: "System" }));
    expect(document.documentElement.dataset.theme).toBeUndefined();
  });

  it("cycles theme from the sidebar button and syncs with Settings", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: "Theme: System — switch to Light" }));
    expect(document.documentElement.dataset.theme).toBe("light");

    await user.click(screen.getByRole("button", { name: "Settings" }));
    const group = await screen.findByRole("radiogroup", { name: "Theme" });
    expect(within(group).getByRole("radio", { name: "Light" })).toBeChecked();
  });
});

describe("Environment variables", () => {
  it("keeps values masked on load, reveals on demand, and supports add and remove", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("tab", { name: "Focus rules" }));

    expect(await screen.findByText("RUST_LOG")).toBeInTheDocument();
    // Value is not sent or rendered until explicitly revealed.
    expect(screen.queryByText("info")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Show value for RUST_LOG" }));
    expect(await screen.findByText("info")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Hide value for RUST_LOG" }));
    expect(screen.queryByText("info")).not.toBeInTheDocument();

    await user.type(screen.getByLabelText("Environment variable name"), "API_KEY");
    await user.type(screen.getByLabelText("Environment variable value"), "secret-123");
    await user.click(screen.getByRole("button", { name: "Save variable" }));

    expect(await screen.findByText("API_KEY")).toBeInTheDocument();
    expect(screen.queryByText("secret-123")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Remove API_KEY" }));
    await waitFor(() => expect(screen.queryByText("API_KEY")).not.toBeInTheDocument());
  });
});

describe("Focus rules (Cleanup)", () => {
  it("runs manual cleanup with expected rules derived from preview and only running targets", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("tab", { name: "Focus rules" }));

    const closeBtn = await screen.findAllByRole("button", { name: "Close these now…" });
    await waitFor(() => expect(closeBtn[0]).toBeEnabled());
    await user.click(closeBtn[0]!);

    const dialog = await screen.findByRole("dialog", { name: "Close these programs now?" });
    await user.click(within(dialog).getByRole("button", { name: "Close" }));

    await screen.findByText(/Closed when entering “Spider”/);
    const call = [...mockCalls].reverse().find((c) => c.cmd === "run_cleanup_now");
    expect(call).toBeDefined();
    expect(call?.args.expected).toEqual([
      { process: "discord", mode: "graceful" },
      { process: "steam", mode: "force" },
    ]);
    expect(call?.args.only).toEqual(["discord"]);
  });

  it("refuses manual cleanup when saved rules changed after preview", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("tab", { name: "Focus rules" }));

    const closeBtn = await screen.findAllByRole("button", { name: "Close these now…" });
    await waitFor(() => expect(closeBtn[0]).toBeEnabled());
    await user.click(closeBtn[0]!);

    const dialog = await screen.findByRole("dialog", { name: "Close these programs now?" });
    // Simulate another client changing the saved rules before the user confirms.
    await api.setCleanupConfig("5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90", {
      onEnter: [{ process: "discord", mode: "force" }],
      onExit: [],
    });

    await user.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(
      await within(dialog).findByText(/the rules changed since you looked; nothing was closed/),
    ).toBeInTheDocument();
  });
});

describe("Leave and Park cleanup confirmation", () => {
  it("keeps the save failure visible when parking cannot leave the workspace", async () => {
    const user = await open("Spider");
    const leave = vi.spyOn(api, "leaveWorkspace").mockResolvedValueOnce({
      workspace: "Spider", savedVersion: null, saveProblem: true, saveNote: "Disk full",
      parked: false,
      cleanup: null, commands: [],
    });
    try {
      await user.click(screen.getByRole("button", { name: /Park/ }));
      const dialog = await screen.findByRole("dialog");
      await within(dialog).findByText("Nothing will be closed.");
      await user.click(within(dialog).getByRole("button", { name: "Park and leave" }));
      await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
      expect(await screen.findByText(/wasn't left.*Disk full/)).toBeInTheDocument();
      expect(screen.queryByText(/Resume brings you back/)).not.toBeInTheDocument();
    } finally {
      leave.mockRestore();
    }
  });

  it("previews on-exit force-close rules and passes confirmed targets when parking and leaving", async () => {
    await api.setCleanupConfig("5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90", {
      onEnter: [],
      onExit: [{ process: "slack", mode: "force" }],
    });

    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: /Park/ }));

    const dialog = await screen.findByRole("dialog", { name: /Park “Spider”/ });
    expect(await within(dialog).findByText(/Its “when I leave” rules will close:/)).toBeInTheDocument();
    expect(within(dialog).getByText(/force close/)).toBeInTheDocument();

    const confirm = within(dialog).getByRole("button", { name: "Park, leave and close 1 program" });
    expect(confirm).toHaveClass("danger-fill");
    await user.click(confirm);

    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const leaveCall = [...mockCalls].reverse().find((c) => c.cmd === "leave_workspace");
    expect(leaveCall).toBeDefined();
    expect(leaveCall?.args.expected).toBe("5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90");
    expect(leaveCall?.args.confirmed).toEqual([{ process: "slack", mode: "force" }]);
  });

  it("doesn't promise to save one that always comes back as captured", async () => {
    const id = "5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90";
    await api.setSaveMode(id, "fixed");
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: /Park/ }));
    const dialog = await screen.findByRole("dialog", { name: /Park “Spider”/ });
    expect(dialog).toHaveTextContent("It's put aside, and comes back as you captured it. Resume");
    expect(dialog).not.toHaveTextContent("It's saved as it is now");
  });

  it("parks a workspace as part of the switch, not before it", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: /Park/ }));
    const dialog = await screen.findByRole("dialog", { name: /Park “Spider”/ });
    const uni = "a93e17f4-2c5b-4d8e-b061-7c2f9e3d5a18";
    await user.selectOptions(within(dialog).getByRole("combobox"), uni);
    await user.click(within(dialog).getByRole("button", { name: "Park and switch" }));

    expect(await screen.findByText("Parked “Spider”. Resume brings you back.")).toBeInTheDocument();
    const call = mockCalls.find((c) => c.cmd === "switch_workspace");
    expect(call?.args.request).toMatchObject({ workspace: uni, park: "5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90" });
  });

  it("doesn't say it was parked when the switch never left it", async () => {
    const user = await open("Spider");
    const failed = vi
      .spyOn(api, "switchWorkspace")
      .mockRejectedValueOnce({ code: "conflict", message: "Another restore is running." });
    try {
      await user.click(screen.getByRole("button", { name: /Park/ }));
      const dialog = await screen.findByRole("dialog", { name: /Park “Spider”/ });
      await user.selectOptions(within(dialog).getByRole("combobox"), "a93e17f4-2c5b-4d8e-b061-7c2f9e3d5a18");
      await user.click(within(dialog).getByRole("button", { name: "Park and switch" }));
      expect(await screen.findByText(/Another restore is running/)).toBeInTheDocument();
      expect(screen.queryByText(/Resume brings you back/)).not.toBeInTheDocument();
    } finally {
      failed.mockRestore();
    }
  });

  it("previews on-exit rules and passes confirmed targets when leaving directly", async () => {
    await api.setCleanupConfig("5d0c6a2e-8b1f-4a37-9e2d-1f6b3c4a7e90", {
      onEnter: [],
      onExit: [{ process: "discord", mode: "graceful" }],
    });

    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: /Leave/ }));

    const dialog = await screen.findByRole("dialog", { name: /Leave “Spider”/ });
    expect(await within(dialog).findByText(/Its “when I leave” rules will close:/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Leave and close 1 program" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const leaveCall = [...mockCalls].reverse().find((c) => c.cmd === "leave_workspace");
    expect(leaveCall?.args.confirmed).toEqual([{ process: "discord", mode: "graceful" }]);
  });

  it("does not refetch settings twice per workspace click", async () => {
    const user = await open("Spider");
    const afterSpider = mockCalls.filter((c) => c.cmd === "get_settings").length;
    await user.click(screen.getByText("Uni", { selector: ".ws-name" }));
    await screen.findByRole("heading", { level: 1, name: /^Uni/ });
    const afterUni = mockCalls.filter((c) => c.cmd === "get_settings").length;
    expect(afterUni).toBe(afterSpider);
  });
});

describe("Keyboard and screen readers", () => {
  it("counts only the listed workspaces for Ctrl+1 to Ctrl+9", async () => {
    const all = await api.listWorkspaces(false);
    const list = vi
      .spyOn(api, "listWorkspaces")
      .mockResolvedValue([{ ...all[0]!, id: "old", name: "Old one", isArchived: true }, ...all]);
    try {
      const user = await open("Uni");
      await user.keyboard("{Control>}1{/Control}");
      expect(await screen.findByRole("heading", { level: 1, name: new RegExp(`^${all[0]!.name}`) })).toBeInTheDocument();
    } finally {
      list.mockRestore();
    }
  });

  it("says which row of the command palette is picked", async () => {
    const user = await open("Spider");
    await user.keyboard("{Control>}k{/Control}");
    const box = await screen.findByRole("combobox", { name: "Search workspaces and actions" });
    const picked = () => document.getElementById(box.getAttribute("aria-activedescendant")!);
    const options = screen.getAllByRole("option");
    expect(picked()).toBe(options[0]);
    await user.keyboard("{ArrowDown}");
    expect(picked()).toBe(options[1]);
    expect(picked()).toHaveAttribute("aria-selected", "true");
    await user.keyboard("nothing is called this");
    expect(box).not.toHaveAttribute("aria-activedescendant");
  });

  it("names the button that changes the icon", async () => {
    await open("Spider");
    expect(screen.getByRole("button", { name: "Change this workspace's desktop icon" })).toBeInTheDocument();
  });
});

describe("Automatic backups", () => {
  async function openData() {
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await user.click(await screen.findByRole("button", { name: "Your data" }));
    return user;
  }

  it("shows when the last one was made and what is in it, and can be switched off", async () => {
    const user = await openData();
    expect(await screen.findByText(/Last made/)).toHaveTextContent("5 hours ago");
    expect(screen.getByText(/same private information/)).toBeInTheDocument();
    const toggle = screen.getByRole("switch", { name: /Back up automatically/ });
    expect(toggle).toBeChecked();
    await user.click(toggle);
    await user.click(screen.getByRole("button", { name: /^Save/ }));
    await waitFor(() => {
      const saved = mockCalls.filter((c) => c.cmd === "save_settings").at(-1);
      expect((saved?.args as { settings: Settings }).settings.app.automaticBackups).toBe(false);
    });
  });

  it("says that one failed, and never that it worked", async () => {
    const status = vi
      .spyOn(api, "getAutoBackupStatus")
      .mockResolvedValue({ lastMade: null, problem: "the disk is full" });
    try {
      await openData();
      expect(await screen.findByText(/last automatic backup failed: the disk is full/)).toBeInTheDocument();
      expect(screen.getByText(/None made yet/)).toBeInTheDocument();
      expect(screen.queryByText(/Last made/)).not.toBeInTheDocument();
    } finally {
      status.mockRestore();
    }
  });

  it("restores one with the same question as any backup", async () => {
    const user = await openData();
    await user.click(await screen.findByRole("button", { name: "Restore an automatic backup…" }));
    const dialog = await screen.findByRole("dialog", { name: "Restore a backup?" });
    expect(mockCalls.some((c) => c.cmd === "restore_backup")).toBe(false);
    await user.click(within(dialog).getByRole("button", { name: "Choose a backup…" }));
    expect(await screen.findByText(/Your data from before is in/)).toBeInTheDocument();
    expect(mockCalls.find((c) => c.cmd === "restore_backup")?.args).toEqual({ automatic: true });
  });
});

describe("Restoring a backup", () => {
  it("asks first, then says where the data from before is", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await user.click(await screen.findByRole("button", { name: "Your data" }));
    await user.click(await screen.findByRole("button", { name: "Restore a backup…" }));
    const dialog = await screen.findByRole("dialog", { name: "Restore a backup?" });
    expect(mockCalls.some((c) => c.cmd === "restore_backup")).toBe(false);
    await user.click(within(dialog).getByRole("button", { name: "Choose a backup…" }));
    expect(await screen.findByText(/Your data from before is in .*contextflow-before-restore/)).toBeInTheDocument();
  });

  it("changes nothing when no file is chosen", async () => {
    const user = await open("Spider");
    const none = vi.spyOn(api, "restoreBackup").mockResolvedValueOnce(null);
    try {
      await user.click(screen.getByRole("button", { name: "Settings" }));
      await user.click(await screen.findByRole("button", { name: "Your data" }));
      await user.click(await screen.findByRole("button", { name: "Restore a backup…" }));
      await user.click(await screen.findByRole("button", { name: "Choose a backup…" }));
      await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
      expect(screen.queryByText(/Restored/)).not.toBeInTheDocument();
    } finally {
      none.mockRestore();
    }
  });
});

describe("Settings tabs and dirty state", () => {
  it("loads browser status lazily only when the Capture tab is opened and tracks unsaved edits", async () => {
    const user = await open("Spider");
    const beforeSettings = mockCalls.filter((c) => c.cmd === "get_browser_status").length;
    await user.click(screen.getByRole("button", { name: "Settings" }));
    await screen.findByRole("heading", { level: 1, name: "Settings" });

    // Opening Settings on General must not eagerly invoke get_browser_status.
    expect(mockCalls.filter((c) => c.cmd === "get_browser_status")).toHaveLength(beforeSettings);

    // Editing a General toggle shows the savebar; Discard clears it.
    const notif = await screen.findByRole("switch", { name: /Notifications/ });
    await user.click(notif);
    const savebar = await screen.findByRole("region", { name: "Unsaved changes" });
    await user.click(within(savebar).getByRole("button", { name: "Discard" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Unsaved changes" })).not.toBeInTheDocument());

    // Switching to Capture mounts CaptureTab and fetches browser status on demand.
    await user.click(screen.getByRole("button", { name: "Capture" }));
    await screen.findByText("Browser extension");
    expect(mockCalls.filter((c) => c.cmd === "get_browser_status").length).toBe(beforeSettings + 1);
  });
});

describe("A workspace's own shortcut", () => {
  const editing = async (name: string) => {
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByText(name, { selector: ".ws-name" }));
    await screen.findByRole("heading", { level: 1, name: new RegExp(`^${name}`) });
    await user.keyboard("{F2}");
    return { user, dialog: await screen.findByRole("dialog", { name: "Edit workspace" }) };
  };
  const saved = () => mockCalls.filter((c) => c.cmd === "update_workspace").map((c) => c.args.hotkey);

  it("is off until it is set where the workspace is edited", async () => {
    const { user, dialog } = await editing("Spider");
    const box = within(dialog).getByRole("button", { name: "Shortcut: Off" });
    expect(within(dialog).getByRole("button", { name: "Save" })).toBeDisabled();
    await user.click(box);
    fireEvent.keyDown(box, { key: "1", code: "Digit1", ctrlKey: true, altKey: true });
    expect(within(dialog).getByRole("button", { name: "Shortcut: Ctrl+Alt+1" })).toBeInTheDocument();
    expect(saved()).toEqual([]); // nothing until Save
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(saved()).toEqual(["Ctrl+Alt+1"]));
  });

  it("can be turned off again, and shows on the workspace's page", async () => {
    const { user, dialog } = await editing("Uni");
    expect(screen.getByText("Ctrl+Alt+2", { selector: "kbd" })).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Turn off" }));
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(saved()).toEqual([""]));
  });

  it("takes keys ContextFlow already owns instead of letting them switch workspace", async () => {
    const { user, dialog } = await editing("Spider");
    await user.click(within(dialog).getByRole("button", { name: "Shortcut: Off" }));
    await waitFor(() =>
      expect(mockCalls.filter((c) => c.cmd === "record_hotkey").map((c) => c.args.on)).toEqual([true]),
    );
    await act(() => emit("hotkey://recorded", "Ctrl+Alt+2"));
    expect(await within(dialog).findByRole("button", { name: "Shortcut: Ctrl+Alt+2" })).toBeInTheDocument();
    await waitFor(() =>
      expect(mockCalls.filter((c) => c.cmd === "record_hotkey").map((c) => c.args.on)).toEqual([true, false]),
    );
  });

  it("cancels only the recording on Escape, not the dialog with its edits", async () => {
    const { user, dialog } = await editing("Uni");
    await user.click(within(dialog).getByRole("button", { name: "Shortcut: Ctrl+Alt+2" }));
    await user.keyboard("{Escape}");
    expect(within(dialog).getByRole("button", { name: "Shortcut: Ctrl+Alt+2" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Edit workspace" })).not.toBeInTheDocument();
  });

  it("stays open and says who has the shortcut when it is taken", async () => {
    const { user, dialog } = await editing("Uni");
    vi.spyOn(api, "updateWorkspace").mockRejectedValueOnce({
      code: "conflict",
      message: "Ctrl+Alt+2 is already the shortcut of the workspace “Chess”. Choose a different combination.",
    });
    await user.click(within(dialog).getByRole("button", { name: "Turn off" }));
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText(/shortcut of the workspace “Chess”/)).toBeInTheDocument();
  });

  it("says in the dialog why a saved shortcut isn't working", async () => {
    const uni = (await api.listWorkspaces(true)).find((w) => w.name === "Uni")!;
    vi.spyOn(api, "getHotkeyStatus").mockResolvedValue({
      capture: null,
      switcher: null,
      workspaces: [{ workspaceId: uni.id, message: "Ctrl+Alt+2 (“Uni”) is already used by another program." }],
    });
    const { dialog } = await editing("Uni");
    expect(await within(dialog).findByText(/already used by another program/)).toBeInTheDocument();
  });
});

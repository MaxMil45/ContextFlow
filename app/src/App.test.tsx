// The interface against the sample backend. Each test guards something that
// was fixed by looking at the real screens, so it can't quietly come back.

import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { App } from "./App";

/** Open the app and pick a workspace in the sidebar by name. */
async function open(name: string) {
  const user = userEvent.setup();
  render(<App />);
  await user.click(await screen.findByText(name, { selector: ".ws-name" }));
  await screen.findByRole("heading", { level: 1, name: new RegExp(`^${name}`) });
  return user;
}

describe("Overview", () => {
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

describe("History", () => {
  it("names the version on one line and offers to delete older ones", async () => {
    const user = await open("Spider");
    await user.click(screen.getByRole("tab", { name: /History/ }));
    expect(await screen.findByRole("heading", { name: /Version 4/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Delete older…" })).toBeInTheDocument();
    // The same summary as the Overview, tabs and folders included.
    expect(screen.getByText("1 window · 7 tabs")).toBeInTheDocument();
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
    expect(within(dialog).getByText(/Saves version 5/)).toBeInTheDocument();
    expect(within(dialog).getByText(/Version 4 is kept/)).toBeInTheDocument();
    // Asking is not doing: the row is still there behind the dialog.
    expect(screen.getAllByRole("button", { name: /^Remove .* from this workspace$/ })).toHaveLength(5);

    await user.click(within(dialog).getByRole("button", { name: "Remove and save" }));
    await screen.findByText(/Saved version 5 of “Spider” without/);
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: /Remove .*Spotify/i })).not.toBeInTheDocument(),
    );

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

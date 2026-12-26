// Tauri refuses a command that the window's capability doesn't list. The sample backend allows every command, so only
// the real app shows a missing one: a button that does nothing.

import { describe, expect, it } from "vitest";

import main from "../src-tauri/capabilities/main.json";
import switcher from "../src-tauri/capabilities/switcher.json";
import toast from "../src-tauri/capabilities/toast.json";
import clientSource from "./ipc/client.ts?raw";
import switcherSource from "./switcher.ts?raw";
import toastSource from "./toast.ts?raw";

/** The commands a source calls: `call<T>("name"` or `invoke("name"`. */
const called = (source: string) =>
  [...source.matchAll(/\b(?:call|invoke)(?:<[^()]*>)?\(\s*"([a-z_]+)"/g)].map((m) => m[1]!);

describe("What each window may call", () => {
  it.each([
    ["main window", clientSource, main.permissions, "finish_restore"],
    ["switcher", switcherSource, switcher.permissions, "quick_switch"],
    ["corner card", toastSource, toast.permissions, "current_toast"],
  ])("lets the %s call every command it uses", (_, source, permissions, known) => {
    const commands = called(source);
    expect(commands).toContain(known);
    expect(commands.filter((c) => !permissions.includes(`allow-${c.replaceAll("_", "-")}`))).toEqual([]);
  });

  it("finds every command in the client", () => {
    // All but the declaration of call() itself.
    expect(called(clientSource)).toHaveLength(clientSource.match(/\bcall(<|\()/g)!.length - 1);
  });
});

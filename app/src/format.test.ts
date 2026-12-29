import { expect, it } from "vitest";

import { formatDuration, friendlyAppName, versionList } from "./format";

it.each([
  [6200, "6.2 s"],
  [59_940, "59.9 s"],
  [59_960, "1 min 0 s"],
  [72_000, "1 min 12 s"],
  [119_900, "2 min 0 s"],
])("writes %i ms as %s", (ms, text) => {
  expect(formatDuration(ms)).toBe(text);
});

it.each([
  [[], ""],
  [[4], "v4"],
  [[2, 1], "v1 and v2"],
  [[9, 5, 4, 1], "v1, v4, v5 and v9"],
  [[99, ...Array.from({ length: 97 }, (_, i) => 97 - i)], "v1–v97 and v99"],
])("lists the versions %j as %s", (versions, text) => {
  expect(versionList(versions)).toBe(text);
});

it.each([
  ["obs64", "OBS"],
  ["idea64", "IntelliJ IDEA"],
  ["mpc-hc64", "Mpc Hc"],
  ["n64", "N64"],
  ["code", "VS Code"],
  ["mspaint", "Paint"],
  ["charmap", "Character Map"],
])("calls the program %s %s", (id, name) => {
  expect(friendlyAppName(id)).toBe(name);
});

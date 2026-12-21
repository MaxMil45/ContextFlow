import { expect, it } from "vitest";

import { formatDuration } from "./format";

it.each([
  [6200, "6.2 s"],
  [59_940, "59.9 s"],
  [59_960, "1 min 0 s"],
  [72_000, "1 min 12 s"],
  [119_900, "2 min 0 s"],
])("writes %i ms as %s", (ms, text) => {
  expect(formatDuration(ms)).toBe(text);
});

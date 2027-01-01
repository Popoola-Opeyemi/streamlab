// Bun's native test runner has no jsdom environment. Use the same Vitest suite
// for both `bun test` and `bun run test`.
import { test, expect } from "bun:test";

test("StreamLab frontend component suite", async () => {
  const run = Bun.spawn(["bun", "run", "test"], {
    cwd: import.meta.dir + "/..",
    stdout: "inherit",
    stderr: "inherit",
  });
  expect(await run.exited).toBe(0);
}, 60000);

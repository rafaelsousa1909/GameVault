import test from "node:test";
import assert from "node:assert/strict";
import { importSteamRows } from "../src/steamRows.ts";

test("partial Steam import leaves failed and unselected games available", async () => {
  const rows = [1, 2, 3].map(id => ({
    steam_app_id: id, title: String(id), exe_path: "game.exe", selected: id !== 3,
  }));
  const result = await importSteamRows(rows, async game => {
    if (game.steam_app_id === 2) throw new Error("busy");
  });
  assert.deepEqual([...result.saved], [1]);
  assert.deepEqual(result.failures, ["2 — busy"]);
  assert.deepEqual(result.remaining, rows.slice(1));
  const retry = await importSteamRows(result.remaining, async () => {});
  assert.deepEqual([...retry.saved], [2]);
});

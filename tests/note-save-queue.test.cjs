const test = require("node:test");
const assert = require("node:assert/strict");
const { SerializedNoteSaveQueue } = require("../.test-build/noteSaveQueue.js");

test("serializes overlapping saves and marks stale snapshots as outdated", async () => {
  const queue = new SerializedNoteSaveQueue();
  const writes = [];
  let releaseFirst;
  let markFirstStarted;
  const firstGate = new Promise((resolve) => { releaseFirst = resolve; });
  const firstStarted = new Promise((resolve) => { markFirstStarted = resolve; });

  queue.markDirty();
  const first = queue.save("older snapshot", async (snapshot) => {
    markFirstStarted();
    await firstGate;
    writes.push(snapshot);
  });
  await firstStarted;

  queue.markDirty();
  const second = queue.save("latest snapshot", async (snapshot) => {
    writes.push(snapshot);
  });

  releaseFirst();
  assert.equal(await first, false, "an older save must not claim the newer edit is clean");
  assert.equal(await second, true, "the latest save should mark the current revision clean");
  assert.deepEqual(writes, ["older snapshot", "latest snapshot"]);
});

test("a failed save does not block the next queued snapshot", async () => {
  const queue = new SerializedNoteSaveQueue();
  const writes = [];

  queue.markDirty();
  await assert.rejects(
    queue.save("broken snapshot", async () => { throw new Error("disk unavailable"); }),
    /disk unavailable/,
  );

  queue.markDirty();
  const current = await queue.save("recovered snapshot", async (snapshot) => {
    writes.push(snapshot);
  });

  assert.equal(current, true);
  assert.deepEqual(writes, ["recovered snapshot"]);
});

test("an edit made during a save invalidates that save result", async () => {
  const queue = new SerializedNoteSaveQueue();
  let release;
  const gate = new Promise((resolve) => { release = resolve; });

  queue.markDirty();
  const pending = queue.save({ body: "before" }, async () => gate);
  queue.markDirty();
  release();

  assert.equal(await pending, false);
});

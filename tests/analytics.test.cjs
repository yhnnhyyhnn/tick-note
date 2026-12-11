const test = require("node:test");
const assert = require("node:assert/strict");
const {
  getAnalyticsBounds,
  getAnalyticsMetrics,
  getHistoricalAnalyticsDays,
  selectAnalyticsTasks,
} = require("../.test-build/analytics.js");

function inZone(zone, run) {
  const previous = process.env.TZ;
  process.env.TZ = zone;
  try { run(); } finally {
    if (previous === undefined) delete process.env.TZ;
    else process.env.TZ = previous;
  }
}

function localNoon(value) {
  const [year, month, day] = value.split("-").map(Number);
  return new Date(year, month - 1, day, 12);
}

test("local day range is 23 hours across spring-forward DST", () => {
  inZone("America/New_York", () => {
    const bounds = getAnalyticsBounds("day", localNoon("2026-03-08"));
    assert.equal(bounds.end - bounds.start, 23 * 3600);
  });
});

test("local day range is 25 hours across fall-back DST", () => {
  inZone("America/New_York", () => {
    const bounds = getAnalyticsBounds("day", localNoon("2026-11-01"));
    assert.equal(bounds.end - bounds.start, 25 * 3600);
  });
});

test("week and month ranges use calendar boundaries across DST", () => {
  inZone("America/New_York", () => {
    const week = getAnalyticsBounds("week", localNoon("2026-03-04"));
    assert.equal(new Date(week.start * 1000).toString().slice(0, 3), "Mon");
    assert.equal(week.end - week.start, 167 * 3600);
    const month = getAnalyticsBounds("month", localNoon("2026-03-15"));
    assert.equal(month.end - month.start, 743 * 3600);
  });
});

test("historical day buckets preserve 23-hour spring-forward days", () => {
  inZone("America/New_York", () => {
    const days = getHistoricalAnalyticsDays(localNoon("2026-03-09"), 2);
    assert.equal(days.length, 2);
    assert.equal(days[0].end - days[0].start, 23 * 3600);
    assert.equal(new Date(days[0].start * 1000).getDate(), 8);
    assert.equal(days[1].end, Math.floor(localNoon("2026-03-09").getTime() / 1000));
  });
});

test("historical day buckets preserve 25-hour fall-back days", () => {
  inZone("America/New_York", () => {
    const days = getHistoricalAnalyticsDays(localNoon("2026-11-02"), 2);
    assert.equal(days[0].end - days[0].start, 25 * 3600);
    assert.equal(new Date(days[0].start * 1000).getDate(), 1);
  });
});

test("historical day buckets omit a not-yet-started current day at midnight", () => {
  inZone("Asia/Tokyo", () => {
    const midnight = new Date(2026, 4, 1, 0, 0, 0);
    assert.deepEqual(getHistoricalAnalyticsDays(midnight, 1), []);
  });
});

test("custom range includes the complete local end date and rejects reversed dates", () => {
  inZone("Asia/Tokyo", () => {
    const bounds = getAnalyticsBounds("custom", localNoon("2026-04-10"), "2026-04-01", "2026-04-03");
    assert.equal(new Date(bounds.start * 1000).getDate(), 1);
    assert.equal(new Date(bounds.end * 1000).getDate(), 4);
    assert.equal(bounds.end - bounds.start, 3 * 24 * 3600);
    const fallback = getAnalyticsBounds("custom", localNoon("2026-04-10"), "2026-04-04", "2026-04-03");
    assert.equal(fallback.start, getAnalyticsBounds("month", localNoon("2026-04-10")).start);
    const invalid = getAnalyticsBounds("custom", localNoon("2026-04-10"), "2026-02-30", "2026-03-02");
    assert.equal(invalid.start, fallback.start);
  });
});

test("range edges are half-open and stable across timezone offsets", () => {
  for (const zone of ["Asia/Tokyo", "America/Los_Angeles", "UTC"]) {
    inZone(zone, () => {
      const bounds = getAnalyticsBounds("day", localNoon("2026-06-15"));
      const selected = selectAnalyticsTasks([
        { created_at: bounds.start - 1, status: "todo", due_at: null },
        { created_at: bounds.start, status: "todo", due_at: null },
        { created_at: bounds.end - 1, status: "todo", due_at: null },
        { created_at: bounds.end, status: "todo", due_at: null },
      ], bounds);
      assert.equal(selected.length, 2);
      assert.equal(new Date(bounds.start * 1000).getHours(), 0);
      assert.equal(new Date(bounds.end * 1000).getHours(), 0);
    });
  }
});

test("metrics use current status, exclude cancelled tasks, and count only currently overdue open tasks", () => {
  const bounds = { start: 100, end: 200 };
  const metrics = getAnalyticsMetrics([
    { created_at: 100, status: "completed", due_at: 90, completed_at: 300 },
    { created_at: 120, status: "todo", due_at: 99 },
    { created_at: 130, status: "in_progress", due_at: 100 },
    { created_at: 140, status: "cancelled", due_at: 80 },
    { created_at: 199, status: "completed", due_at: null },
    { created_at: 200, status: "completed", due_at: null },
  ], bounds, 100);
  assert.equal(metrics.createdCount, 5);
  assert.equal(metrics.completedCount, 2);
  assert.equal(metrics.eligibleCount, 4);
  assert.equal(metrics.completionRate, 50);
  assert.equal(metrics.overdueCount, 1);
});

test("empty ranges produce zero completion rate and no overdue tasks", () => {
  const metrics = getAnalyticsMetrics([], { start: 1, end: 2 }, 100);
  assert.equal(metrics.completionRate, 0);
  assert.equal(metrics.overdueCount, 0);
});

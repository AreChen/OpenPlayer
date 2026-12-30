import assert from "node:assert/strict";
import test from "node:test";
import { retryUnassigned } from "./retry-hosted.mjs";

const repo = "example/player";
const run = {
  head_repository: { full_name: repo }, path: ".github/workflows/ci.yml",
  event: "push", head_branch: "main", id: 88, run_attempt: 1,
  head_sha: "a".repeat(40), status: "completed", conclusion: "failure",
};
const job = {
  id: 42, run_attempt: 1, status: "completed", conclusion: "cancelled",
  runner_id: 0, runner_name: "", steps: [], labels: ["macos-26"],
};
const capacity = "The job was not acquired by Runner of type hosted even after multiple attempts";

function replay({ event = {}, jobs = [job], message = capacity, current = {}, count = jobs.length } = {}) {
  const writes = [];
  const api = (path, method) => {
    if (method === "POST") return writes.push(path);
    if (path.endsWith("/jobs?per_page=100")) return { jobs, total_count: count };
    if (path.endsWith("/annotations")) return [{ message }];
    return { ...run, ...event, ...current };
  };
  assert.equal(retryUnassigned({ ...run, ...event }, repo, api), writes.length === 1);
  return writes;
}

for (const label of ["windows-latest", "macos-26", "ubuntu-24.04"]) {
  test(`rerun only the unassigned ${label} job`, () => {
    const jobs = [{ ...job, labels: [label] }, { ...job, id: 43, conclusion: "success" }];
    assert.deepEqual(replay({ jobs }), ["repos/example/player/actions/jobs/42/rerun"]);
  });
}

test("tag releases can retry several capacity failures without rebuilding successful jobs", () => {
  const event = { path: ".github/workflows/release.yml", head_branch: "v4.1.0" };
  const jobs = [job, { ...job, id: 43, conclusion: "failure" }, { ...job, id: 44, conclusion: "skipped" }];
  assert.deepEqual(replay({ event, jobs }), ["repos/example/player/actions/runs/88/rerun-failed-jobs"]);
});

test("do not rerun real failures or manual cancellations", () => {
  for (const other of [{ runner_id: 999 }, { steps: [{ number: 1 }] },
    { conclusion: "timed_out" }, { labels: ["self-hosted"] }, { run_attempt: 2 }]) {
    assert.deepEqual(replay({ jobs: [job, { ...job, id: 43, ...other }] }), []);
  }
  assert.deepEqual(replay({ message: "Cancelled by a maintainer" }), []);
  assert.deepEqual(replay({ count: 2 }), []);
});

test("ignore forks, PRs, unrelated workflows and stale or exhausted attempts", () => {
  for (const event of [{ event: "pull_request" }, { head_repository: { full_name: "fork/player" } },
    { head_branch: "feature" }, { path: ".github/workflows/other.yml" }, { conclusion: "cancelled" }]) {
    assert.deepEqual(replay({ event }), []);
  }
  assert.deepEqual(replay({ event: { run_attempt: 4 }, jobs: [{ ...job, run_attempt: 4 }] }), []);
  for (const current of [{ run_attempt: 2 }, { status: "queued" }, { head_sha: "b".repeat(40) }]) {
    assert.deepEqual(replay({ current }), []);
  }
});

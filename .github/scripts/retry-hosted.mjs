import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const hosted = new Set(["ubuntu-24.04", "windows-latest", "macos-26"]);
const paths = new Set([".github/workflows/ci.yml", ".github/workflows/release.yml"]);

// A capacity cancellation leaves a failed run with no assigned runner or steps.
// Any other failure requires review, even if another platform ran out of capacity.
export function retryUnassigned(run, repo, api) {
  if (run.head_repository?.full_name !== repo || !paths.has(run.path) ||
      !["push", "workflow_dispatch"].includes(run.event) ||
      !Number.isSafeInteger(run.id) || !(run.run_attempt >= 1 && run.run_attempt < 4) ||
      run.status !== "completed" || run.conclusion !== "failure") return false;
  if (run.head_branch !== "main" &&
      !(run.path.endsWith("/release.yml") && run.event === "push" &&
        /^v[234]\.\d+\.\d+$/.test(run.head_branch))) return false;

  const root = `repos/${repo}`;
  const url = `${root}/actions/runs/${run.id}`;
  const { jobs, total_count } = api(`${url}/jobs?per_page=100`);
  if (jobs.length !== total_count || jobs.some(job => job.status !== "completed")) return false;
  const failed = jobs.filter(job => !["success", "skipped"].includes(job.conclusion));
  if (!failed.length) return false;
  for (const job of failed) {
    if (!Number.isSafeInteger(job.id) || job.run_attempt !== run.run_attempt ||
        !["cancelled", "failure"].includes(job.conclusion) ||
        job.runner_id || job.runner_name || job.steps?.length ||
        !job.labels.some(label => hosted.has(label))) return false;
    const notes = api(`${root}/check-runs/${job.id}/annotations`);
    if (!notes.some(note => /job was not acquired by (?:a )?runner of type hosted/i.test(note.message))) {
      return false;
    }
  }

  // A maintainer may already have started a rerun while we waited for Ubuntu.
  const live = api(url);
  if (live.status !== "completed" || live.conclusion !== "failure" ||
      live.run_attempt !== run.run_attempt || live.head_sha !== run.head_sha) return false;
  const endpoint = failed.length === 1
    ? `${root}/actions/jobs/${failed[0].id}/rerun`
    : `${url}/rerun-failed-jobs`;
  api(endpoint, "POST");
  return true;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { workflow_run: run } = JSON.parse(readFileSync(process.env.GITHUB_EVENT_PATH, "utf8"));
  const retried = retryUnassigned(run, process.env.GITHUB_REPOSITORY, (path, method = "GET") => {
    const body = execFileSync("gh", ["api", "--method", method, path], { encoding: "utf8" });
    if (method === "GET") return JSON.parse(body);
  });
  console.log(`Run ${run.id}, attempt ${run.run_attempt}: ${retried ? "capacity retry requested" : "no retry"}`);
}

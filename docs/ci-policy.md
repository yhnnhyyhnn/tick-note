# CI validation policy

The full CI workflow validates the frontend, Rust backend, and Windows NSIS/MSI installers. To avoid rebuilding Windows installers for every small PR update, full validation is batched:

- Merging a PR into `main` increments the pending batch.
- Once five PRs have been merged since the last successful main-branch CI snapshot, the batch gate dispatches one full CI run.
- The gate uses the last successful CI run's `head_sha` as its baseline. PRs merged while a batch is running are counted for the next batch if they are not part of that run's checked-out snapshot.
- A successful batch establishes the next baseline. A failed batch does not advance the baseline; the next merged PR re-evaluates the outstanding batch and can trigger another run.
- CI runs are serialized; the gate does not dispatch another run while one is queued or running.
- An urgent full validation can be started manually from **Actions → CI → Run workflow**.

This policy intentionally removes automatic full CI from PR creation and synchronize events. Keep PRs small and review changes carefully; because full CI is delayed until a batch is ready, do not treat an individual PR as CI-verified before the batch succeeds. Windows runtime acceptance on a real device remains a separate release checklist item.

# Blind coding evals

Compares coding models on everyday tasks from this repo's history. Two judge models grade the anonymised diffs.

```sh
bun evals/run.ts validate   # hidden checks fail before each real fix and pass after it
bun evals/run.ts smoke      # one case, 2 runs per model, through every stage
bun evals/run.ts all        # coding runs, grading, RESULTS.md
```

`run`, `grade` and `report` run one stage each. Finished work is saved in `evals/.data/` (ignored by git), so the same command resumes after an interruption. `--case <id>` limits a coding run to one case; grading always covers every stored run.

- **Models, judges and limits:** `config.ts`. A new model also needs its id in `types.ts`.
- **Cases:** `cases/`. A check may only test what the prompt states. Add the real fix to `fixRef`, and an alternative fix as a patch in `cases/hidden/`, so `validate` catches checks that are too strict.
- **Isolation:** each run gets a one-commit copy of the repo and a macOS sandbox that hides your checkouts, other runs, agent rules and MCP servers. Your own CLI settings are never edited.
- **Busy machines:** if a run fails only the project test suite, that suite is re-run three times once the other runs are done. All three must pass, and the report says how many runs this applied to.
- **Blinding:** judges see the prompt, two scrubbed diffs and check names with pass or fail. Grading stops before the first judge call if a diff contains anything that identifies its author.

To start again from scratch, delete `evals/.data/full`.

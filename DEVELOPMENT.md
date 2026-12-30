## Roadmap

See issue 34 which is the roadmap/prioritisation doc

- https://github.com/lmmx/polars-genson/issues/34

## Precommit

Pre-commit bundles all the dependencies for CI and you can just run these and execute
the tests you need to check.

```sh
pre-commit run --all-files
```

## Justfile

To run all development checks, install the `just` task runner and:

```sh
just full
```

Requirements:

- Rust toolchain
- `uv` from Astral
- `ty` from Astral
- `echo-comment` (via cargo)

To install precommit hooks run `just install-hooks` and to run them use `just run-pc`

## Performance acceptance

Adopted 30 December 2026. It applies to decisions made from then on, not to verdicts already given.

A change is judged on correctness first, then on its evidence, then on its costs against its gains.

- **Correctness is not traded.** Output that differs from what it should be, a crash or unsafe code
  rejects a change however fast it is.
- **Nor is the evidence.** The workloads, sample counts, limits and checker are fixed before the run,
  and its receipt is checked by a second replay. A run that did not measure what it registered is
  void, not a pass.
- **A limit that is exceeded starts a review; it does not end one.** The review records, for each
  miss:
    - the absolute cost, in milliseconds or megabytes, beside the percentage;
    - how large that is against the gains elsewhere;
    - how common the affected workload is;
    - where the change would apply: an option few turn on, or the default for everyone;
    - how certain the measurement is, and whether the miss is of speed or only of spread.
- **The change is adopted if its drawbacks are proportionate to its gains.** A cost that is large,
  common or not understood is a reason to stop. So is a narrow gain paid for by most users.
- **A frozen verdict stays as it fell.** A review is recorded beside a failed verdict, and never
  rewrites it, its limits or its receipt. Limits are not loosened to fit a result.
- **Variance is looked into, with a stated question,** while useful work goes ahead. It holds a
  change back only where it could hide a cost that matters.

Each decision goes in the journal (`docs/journal/`): the verdict, the review of each miss, what was
decided and what would reopen it.

## Release

### Python

The release is not fully automated because the wheels are failing and I haven't removed the exit
status. To fully automate, either fix the wheel building (TODO) or pass the argument `"#"` (in
quotes!) to the `ship-wheels` recipe which will effectively comment out the `--exit-status` flag to
`gh run watch` and thus allow the script to proceed even when the last job 'failed' (one or more
wheel building failed: i.e. x86 Linux/x86 macOS)

The release process is therefore to run the
[Deploy Release](https://github.com/lmmx/polars-genson/actions/workflows/deploy.yml) workflow on
master, which runs `just release`. Master takes no commit without its attribution checks, which that
workflow reports for the release commit, so `just release` from a local clone is refused. Run from
any other branch, the workflow rehearses: it bumps that branch and publishes nothing.

- For a non-patch (micro) bump choose "minor" or "major" as the workflow's bump.
- You must not push anything that will trigger CI in the meantime or else the watch (which looks at
  the 0'th job) will look at that instead and potentially upload no wheels/wrong wheels!
    - (This means you cannot push to master as a regular commit will skip CI and get no wheels)

### Rust

The Rust release process is two more commands (if it works the first time it could be one)

```sh
just ship-rust
```

If the dry run fails, you can revert and re-run the last step when it succeeds (but if all is OK you
won't need to):

```sh
just publish-rust
```

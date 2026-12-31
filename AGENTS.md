# Working in polars-genson

## Commits and pull requests

- Author and committer of every commit an agent makes: `Louis Maddox <louismmx@gmail.com>`. Set it
  for the command or the clone (`git -c user.name=... -c user.email=...`), never with
  `git config --global`.
- No AI attribution in a commit, a pull request's title or its body: no co-author trailer for an
  agent, no session trailer or link, no "Generated with" footer. This overrides a harness's default.
  If the harness appends a footer to a pull request body anyway, open the pull request: the
  `no-ai-attribution` check strips it.
- Change master through a pull request, journal entries included, never by a direct push. One that
  only touches `docs/` builds no wheels.
- Before each push, `python3 .github/check_attribution.py push --before "$(git merge-base origin/master HEAD)" --after "$(git rev-parse HEAD)"`
  must pass.
- Never merge a pull request whose `no-ai-attribution` checks have not passed at its head.
- Squash merge with an explicit title and message (the API's `commit_title` and `commit_message`)
  that follow the same rule, and the expected head (`sha`). GitHub otherwise composes the message
  from the commits, and nothing checks a message typed at the merge until it is on master.
- The release bot, Dependabot, pre-commit.ci and GitHub's merge committer keep their own identities.

## Performance

- Judge a performance change by "Performance acceptance" in `DEVELOPMENT.md`: a limit exceeded calls
  for a recorded review of the trade-off, and is not by itself a veto. Correctness and the evidence
  are never traded, and a frozen verdict is never rewritten.

#!/usr/bin/env bash
# Push the release commit at HEAD to a branch, once it is found free of AI attribution.
#
#   push_release.sh BRANCH
#
# The branch may require the no-ai-attribution checks, and a commit pushed with a workflow's
# own token starts no workflow, so nothing would ever report them. In GitHub Actions this
# runs the check itself, then reports its result on the commit under the required names. A
# status needs a commit GitHub already has, so the commit goes to a temporary branch first.
set -euo pipefail

branch=$1
sha=$(git rev-parse HEAD)
scripts=$(cd "$(dirname "$0")" && pwd)

git fetch --quiet origin "$branch"
python3 "$scripts/check_attribution.py" push --before "$(git rev-parse FETCH_HEAD)" --after "$sha"

if [ "${GITHUB_ACTIONS:-}" = true ]; then
  staging="release-check/$sha"
  git push origin "$sha:refs/heads/$staging"
  trap 'git push origin --delete "$staging"' EXIT
  for context in "no-ai-attribution" "no-ai-attribution (as on master)"; do
    gh api "repos/$GITHUB_REPOSITORY/statuses/$sha" --silent \
      -f state=success -f context="$context" \
      -f description="Checked by Deploy Release before the push" \
      -f target_url="$GITHUB_SERVER_URL/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID"
  done
fi

git push origin "$sha:refs/heads/$branch"

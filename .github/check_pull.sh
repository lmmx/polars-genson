#!/usr/bin/env bash
# Strip what an integration generated from a pull request's body, then check the pull
# request for AI attribution: its commits up to HEAD, its title and its body.
#
#   check_pull.sh NUMBER HEAD
#
# Needs GH_TOKEN, GITHUB_REPOSITORY and a clone with every branch. The pull request's
# commits are fetched as data and never checked out. Fails if anything cannot be read.
set -euo pipefail

pull=$1
head=$2
api="repos/$GITHUB_REPOSITORY/pulls/$pull"
scripts=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)

gh api "$api" > "$tmp/before.json"
jq -j '.body // ""' "$tmp/before.json" > "$tmp/body"
python3 "$scripts/strip_ai_footer.py" < "$tmp/body" > "$tmp/stripped"
if cmp -s "$tmp/body" "$tmp/stripped"; then
  echo "nothing generated in the body"
else
  jq -Rs '{body: .}' "$tmp/stripped" > "$tmp/patch.json"
  if gh api -X PATCH "$api" --input "$tmp/patch.json" --silent; then
    echo "stripped what was generated from the body"
  else
    echo "::warning::could not edit the body (a read-only token?); strip it by hand"
  fi
fi

git fetch --quiet origin "refs/pull/$pull/head"
gh api "$api" > "$tmp/pull.json"
python3 "$scripts/check_attribution.py" pr --base "$(jq -r .base.sha "$tmp/pull.json")" \
  --head "$head" --metadata "$tmp/pull.json"

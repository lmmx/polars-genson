#!/usr/bin/env bash
# Submit one workstation bundle as evidence: archive it on the orphan `evidence` branch and,
# where the repository opts in, publish its evidence receipt there too. Run by the maintainer,
# through `just submit <recipe>` (which runs the recipe and then this) or `just submit-bundle
# <tarball>` (a retry).
#   bash bench/submit.sh target/three-team-policy/20261106T100854Z.tar.gz
#
# Idempotent by run and digest: a bundle already on the branch isn't committed again, a receipt
# already published isn't published again, and a different bundle under the same run is
# refused. A failure keeps the bundle and changes nothing published; run it again to retry.
#
# The run's identity is read from the bundle (its directory, outcome.txt, commits.txt,
# inputs.txt), never typed in. Where it goes is what bench/workstation-queue.txt declares
# (origin's default branch's copy first, else the checkout's): the repository on its
# "# repo: owner/name" line, which origin must be. With "# receipts: evidence", and when the
# run belongs to an attempt (WORKSTATION_ATTEMPT, set by `just submit` and the waiter), the
# bundle's identity and digest are published as receipts/<attempt>/evidence.json beside it
# (bench/receipt.sh). A cooperative bundle decides this itself, whichever path submits it (the
# runner or a `just submit-bundle` recovery): its completeness.json names its attempt and batch;
# a partial bundle publishes only receipts/<attempt>/batch-NNNN.json, never evidence.json, and a
# final bundle publishes its last batch-NNNN.json and then, only once bench/cooperative.py
# --verify-bundle accepts its complete registered grid, evidence.json with completeness,
# roles and registration (bench/cooperative/LIFECYCLE.md §5). A "# channel: N" line, kept only by repositories that still use an issue
# for notices, also posts the identity on that issue; mibz2 declares none (its #145 is retired).
# Nothing here names a repository: the file is the same in every repository that uses it.
set -euo pipefail
submit_started=$(date +%s.%N)
die() { echo "submit: $*" >&2; exit 1; }
remote=${EVIDENCE_REMOTE:-origin}      # (overridable only so the tests can use a scratch
gh=${GH:-gh}                           #  repository; a real run overrides nothing)
branch=evidence
queue_meta() {  # a "# <key>: <value>" line of the queue file
  local top def
  top=$(git rev-parse --show-toplevel) || return 0
  def=$(git symbolic-ref --quiet --short "refs/remotes/$remote/HEAD" 2>/dev/null || echo "$remote/master")
  # origin's default branch's copy when it has one, else the checkout's: never a mix, so a
  # checkout left at an old pin can't revive a setting the repository has retired
  { git show "$def:bench/workstation-queue.txt" 2>/dev/null \
      || cat "$top/bench/workstation-queue.txt" 2>/dev/null || true; } \
    | sed -n "s/^#[[:space:]]*$1:[[:space:]]*\([^[:space:]]*\)[[:space:]]*\$/\1/p" | head -1
}
# The lane a recipe's queue rows put it in (a lane=<lane> column; none is the production lane),
# from the same trusted queue copy: an exploratory run's archive lives under exploratory/ on the
# evidence branch and its receipt says so, so nothing reading a recipe's directory there can take
# it for acceptance or adoption evidence (frontier/OPERATIONS.md, "The exploratory lane").
queue_lane() {  # <recipe>
  # the waiter's own decision (WORKSTATION_LANE) can only add the label, as in receipt.sh
  [[ ${WORKSTATION_LANE:-} == exploratory ]] && { echo exploratory; return 0; }
  local top def
  top=$(git rev-parse --show-toplevel) || return 0
  def=$(git symbolic-ref --quiet --short "refs/remotes/$remote/HEAD" 2>/dev/null || echo "$remote/master")
  { git show "$def:bench/workstation-queue.txt" 2>/dev/null \
      || cat "$top/bench/workstation-queue.txt" 2>/dev/null || true; } \
    | awk -v r="$1" '!/^[[:space:]]*#/ && $1 == r {
        for (k = 3; k <= NF && $k ~ /^[a-z]+=/; k++) if ($k ~ /^lane=/) {print substr($k, 6); exit} }' | head -1
}
tarball=$(realpath "${1:?usage: bench/submit.sh BUNDLE.tar.gz}")
[ -f "$tarball" ] || die "no bundle at $tarball"
case "$tarball" in *.tar.gz) ;; *) die "$tarball is not a .tar.gz bundle" ;; esac

# identity: the recipe's directory and the attempt's timestamp, as bundle.sh named them
stamp=$(basename "$tarball" .tar.gz)
recipe=$(basename "$(dirname "$tarball")")
run="$recipe/$stamp"
[[ $run =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]] || die "can't name a run from $tarball"
size=$(stat -c %s "$tarball")
[ "$size" -lt $((95 * 1024 * 1024)) ] || die "$tarball is over 95 MB; GitHub refuses files over 100 MB"
digest=$(sha256sum "$tarball" | cut -d' ' -f1)
member() { tar -xzOf "$tarball" "$stamp/$1" 2>/dev/null || true; }
tar -tzf "$tarball" >/dev/null || die "$tarball isn't a readable gzip tarball"
outcome=$(member outcome.txt); outcome=${outcome:-"(no outcome.txt in the bundle)"}
commits=$(member commits.txt)
inputs=$(member inputs.txt | head -4)

# where it is published
repo=${EVIDENCE_REPO:-$(queue_meta repo)}
channel=${EVIDENCE_CHANNEL:-$(queue_meta channel)}
receipts=${EVIDENCE_RECEIPTS-$(queue_meta receipts)}
[[ $repo =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]] \
  || die "bench/workstation-queue.txt declares no '# repo: owner/name' line (the bundle is kept)"
[[ -z $channel || $channel =~ ^[0-9]+$ ]] \
  || die "bench/workstation-queue.txt declares a malformed '# channel:' line (the bundle is kept)"
[[ -n $channel || $receipts == evidence ]] \
  || die "bench/workstation-queue.txt declares neither '# receipts: evidence' nor '# channel: N' (the bundle is kept)"
url=$(git remote get-url "$remote") || die "no git remote $remote"
case "$url" in *"$repo"|*"$repo.git"|*"$repo/") ;; *) die "remote $remote is $url, not $repo" ;; esac
if [ -n "$channel" ]; then
  "$gh" auth status >/dev/null 2>&1 || die "gh isn't signed in; run: gh auth login (the bundle is kept)"
fi

# 1. the archive: one commit on the orphan branch adding $run.tar.gz and $run.tar.gz.sha256,
#    made with git's plumbing, so neither the checkout nor its index is touched
path="$run.tar.gz"
lane=$(queue_lane "$recipe")
[[ $lane =~ ^[a-z]*$ ]] || die "the queue gives $recipe an unreadable lane"
[[ -z $lane ]] || path="$lane/$path"
[[ -z $lane || -z $(member completeness.json) ]] \
  || die "a cooperative bundle is not part of the $lane lane (nothing was archived)"
blob=$(git hash-object -w "$tarball")
for attempt in 1 2 3; do
  git fetch -q "$remote" "+refs/heads/$branch:refs/remotes/$remote/$branch" 2>/dev/null || true
  parent=$(git rev-parse -q --verify "refs/remotes/$remote/$branch^{commit}" || true)
  if [ -n "$parent" ] && have=$(git rev-parse -q --verify "$parent:$path" 2>/dev/null); then
    [ "$have" = "$blob" ] || die "$path is already published with different contents; a run is published once"
    commit=$(git log -1 --format=%H "$parent" -- "$path")
    echo "submit: $path is already archived at $commit"
    break
  fi
  index=$(mktemp -u)
  export GIT_INDEX_FILE=$index
  [ -n "$parent" ] && git read-tree "$parent"
  git update-index --add --cacheinfo "100644,$blob,$path"
  sum=$(printf '%s  %s\n' "$digest" "$stamp.tar.gz" | git hash-object -w --stdin)
  git update-index --add --cacheinfo "100644,$sum,$path.sha256"
  tree=$(git write-tree)
  unset GIT_INDEX_FILE; rm -f "$index"
  commit=$(git commit-tree "$tree" ${parent:+-p "$parent"} -m "evidence: $run" -m "sha256 $digest")
  if git push -q "$remote" "$commit:refs/heads/$branch"; then
    echo "submit: archived $path at $commit"
    break
  fi
  # (refused: someone else published first, so build again on theirs; never a forced push)
  commit=""
  sleep $((attempt * 2))
done
[ -n "${commit:-}" ] || die "couldn't push to $branch (the bundle is kept; run the same command again)"

head=$(awk '$1 == "head" || $1 == "candidate" {print $2; exit}' <<<"$commits")
here=$(dirname "$(realpath "${BASH_SOURCE[0]}")")
receipt_sh=${WORKSTATION_RECEIPT_SH:-$here/receipt.sh}

# 2a. a cooperative bundle: its own completeness decides partial (batch receipt) or final
completeness=$(member completeness.json)
if [[ -n $completeness ]]; then
  [[ $receipts == evidence ]] || die "a cooperative bundle needs '# receipts: evidence' (archived at $commit)"
  recdir=$(mktemp -d)
  verified=""
  if python3 -I -c '
import json, sys
c = json.loads(sys.argv[1])
if c.get("completeness") != "final":
    sys.exit(1)
' "$completeness"; then
    verified=$(python3 "$here/cooperative.py" --verify-bundle "$tarball") \
      || { rm -rf "$recdir"; die "final bundle archived at $commit failed its complete-grid verification; no evidence receipt"; }
  fi
  python3 -I -c '
import json, sys, time
(out, completeness, batch, verified, attempt_env, run, path, commit, digest, size, outcome, head,
 repo, started) = sys.argv[1:]
c = json.loads(completeness)
kind = c.get("completeness")
index, total = c.get("batch"), c.get("batches")
last = type(index) is int and type(total) is int and index + 1 == total
if kind not in ("partial", "final") or type(index) is not int or not 0 <= index < (total or 0):
    sys.exit("malformed completeness.json")
if (kind == "final") != last and not (last and kind == "partial" and c.get("overran") is True):
    sys.exit("completeness.json contradicts its batch position")
attempt = c.get("attempt") or ""
if attempt_env and attempt_env != attempt:
    sys.exit(f"WORKSTATION_ATTEMPT={attempt_env} but the bundle belongs to {attempt}")
b = json.loads(batch) if batch else {}
if b.get("index") != index or b.get("registration") != c.get("registration") or b.get("attempt") not in (None, attempt):
    sys.exit("batch_receipt.json does not name this batch, registration and attempt")
when = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
common = dict(schema=1, attempt=attempt, run=run, bundle=path, evidence_commit=commit, sha256=digest,
              size=int(size), outcome=outcome, head=head, repo=repo, published_at=when)
occupancy = float(b.get("occupancy_seconds") or 0) + max(0.0, time.time() - float(started))
rec = {**b, **common, "event": f"batch-{index:04d}", "index": index, "completeness": kind,
       "occupancy_seconds": round(occupancy, 3)}
json.dump(rec, open(f"{out}/batch.json", "w"), indent=1, sort_keys=True)
if kind == "final":
    v = json.loads(verified)
    if v.get("registration") != c.get("registration") or v.get("batches") != total:
        sys.exit("verified grid names another registration")
    evd = {**common, "event": "evidence", "completeness": "final", "roles": v["roles"],
           "registration": v["registration"], "batches": total}
    json.dump(evd, open(f"{out}/evidence.json", "w"), indent=1, sort_keys=True)
print(f"{attempt} batch-{index:04d}")
' "$recdir" "$completeness" "$(member batch_receipt.json)" "$verified" "${WORKSTATION_ATTEMPT:-}" \
    "$run" "$path" "$commit" "$digest" "$size" "$(head -1 <<<"$outcome")" "$head" "$repo" \
    "$submit_started" > "$recdir/which" \
    || { rm -rf "$recdir"; die "the cooperative bundle is archived at $commit, but its receipts are malformed"; }
  read -r coop_attempt coop_event < "$recdir/which"
  # (a receipt is written once: a retry after a partial publication skips what is already there,
  # whose timestamps differ from this retry's)
  coop_publish() {  # <event> <file>
    git fetch -q "$remote" "+refs/heads/$branch:refs/remotes/$remote/$branch" 2>/dev/null || true
    if git cat-file -e "refs/remotes/$remote/$branch:receipts/$coop_attempt/$1.json" 2>/dev/null; then
      echo "submit: receipts/$coop_attempt/$1.json already published"
      return 0
    fi
    EVIDENCE_REMOTE=$remote bash "$receipt_sh" publish "$coop_attempt" "$1" "$2"
  }
  coop_publish "$coop_event" "$recdir/batch.json" \
    || { rm -rf "$recdir"; die "the bundle is archived at $commit, but receipts/$coop_attempt/$coop_event.json was not published; run the same command again"; }
  if [ -f "$recdir/evidence.json" ]; then
    coop_publish evidence "$recdir/evidence.json" \
      || { rm -rf "$recdir"; die "the bundle is archived at $commit, but its evidence receipt was not published; run the same command again"; }
  fi
  rm -rf "$recdir"
  [ -n "$channel" ] || exit 0
# 2. the evidence receipt, once, where the repository keeps receipts and the run has an attempt
elif [[ $receipts == evidence && -n ${WORKSTATION_ATTEMPT:-} ]]; then
  rec=$(mktemp)
  bash "$receipt_sh" json schema:int=1 event=evidence attempt="$WORKSTATION_ATTEMPT" run="$run" \
    bundle="$path" evidence_commit="$commit" sha256="$digest" size:int="$size" \
    outcome="$(head -1 <<<"$outcome")" head="$head" repo="$repo" ${lane:+lane="$lane"} > "$rec" \
    && EVIDENCE_REMOTE=$remote bash "$receipt_sh" publish "$WORKSTATION_ATTEMPT" evidence "$rec" \
    || { rm -f "$rec"; die "the bundle is archived at $commit, but its evidence receipt was not published; run the same command again (with WORKSTATION_ATTEMPT=$WORKSTATION_ATTEMPT)"; }
  rm -f "$rec"
fi
[ -n "$channel" ] || exit 0

# 3. the notice on a repository's own notice issue, once (only where it declares one)
marker="<!-- evidence: $run sha256:$digest -->"
posted=$("$gh" api --paginate "repos/$repo/issues/$channel/comments?per_page=100" \
  --jq ".[] | select(.body | contains(\"$marker\")) | .html_url" | head -1)
if [ -n "$posted" ]; then
  echo "submit: already posted: $posted"
  exit 0
fi
body=$(mktemp)
{
  echo "FROM: workstation"
  echo "RE: $run${head:+ @ $head}"
  echo "TYPE: LOG"
  echo
  echo "$marker"
  echo "A workstation run submitted with \`just submit\`."
  echo
  echo "- **Run:** \`$run\`"
  echo "- **Outcome:** $outcome"
  echo "- **Bundle:** [\`$path\`](https://github.com/$repo/blob/$commit/$path) at $commit, $size bytes"
  echo "- **SHA-256:** \`$digest\`"
  echo
  if [ -n "$commits$inputs" ]; then
    echo '```'
    [ -n "$commits" ] && echo "$commits"
    [ -n "$inputs" ] && echo "$inputs"
    echo '```'
    echo
  fi
  echo "Fetch and check: \`git fetch origin $branch && git show $commit:$path > b.tar.gz && sha256sum b.tar.gz\`"
} > "$body"
posted=$("$gh" api "repos/$repo/issues/$channel/comments" -F "body=@$body" --jq .html_url)
rm -f "$body"
echo "submit: posted $posted"

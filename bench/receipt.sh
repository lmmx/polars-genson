#!/usr/bin/env bash
# Workstation receipts: small, immutable JSON records of a workstation run's start, its archived
# evidence and its end, published on the repository's orphan `evidence` branch beside the
# bundles, where any participant can read them. Nothing is posted to an issue or a PR, and
# nothing is addressed to anyone: a receipt is shared state, not a message.
#
#   bash bench/receipt.sh meta <key>                          a "# key: value" of the queue file
#   bash bench/receipt.sh expect <recipe>                      its queue line's expect=, in seconds
#   bash bench/receipt.sh start <recipe> <pin> <branch> <log> [args...]
#                                     publish started.json; print the attempt id and start time
#   bash bench/receipt.sh end <attempt> <recipe> <pin> <exit> <started> <log>
#                                     publish ended.json
#   bash bench/receipt.sh attempt <recipe> <pin>              print a new attempt id
#   bash bench/receipt.sh json key=value key:int=N ... > F     write a JSON object
#   bash bench/receipt.sh publish <attempt> <event> <F.json>   publish receipts/<attempt>/<event>.json
#   bash bench/receipt.sh refuse <recipe> <pin> <stage> <reason> [args...]
#                                     publish refusals/<recipe>/<pin12>-<key>.json: a signalled job the
#                                     runner saw and would not start (nothing ran, nothing consumed)
#   bash bench/receipt.sh interrupted <attempt> <recipe> <pin> <started> <log> <why>
#                                     publish ended.json with outcome=interrupted (no exit status)
#
# The queue file is origin's default branch's copy when it has one, else the checkout's: a
# checkout left at an old pin must not bring back a setting the repository has retired.
# expect= is a queue line's declared upper duration (expect=<N><s|m|min|h>, in its third to
# fifth column); started.json then carries expect_seconds, eta (start + estimate) and
# overdue_at (start + WORKSTATION_OVERRUN_FACTOR x estimate, default 2), from which any reader
# can tell a running attempt from an overdue one without asking the machine.
#
# An attempt id is "<recipe>/<UTC start, YYYYMMDDTHHMMSSZ>-<first 12 hex of the exact pin>",
# so receipts/<recipe>/ lists a recipe's attempts in time order and each names its exact pin
# (the full 40-hex pin is inside every receipt). Events: started, evidence, ended; cooperative
# attempts add batch-NNNN (archived partial progress) and suspended (bench/cooperative/LIFECYCLE.md).
#
# A refusal is not an attempt: it lives beside receipts/, never under it, so it consumes no
# experiment, budget or once-per-pin marker. Its path is keyed by recipe, pin, stage and reason,
# so a runner polling the same refusal publishes it once (the first-seen time) and a changed
# reason or a corrected pin is a new file. Reasons are cut to one short line, with the home
# directory and anything shaped like a token removed.
#
# Publishing is append-only and idempotent: the same bytes already published are a no-op, and
# different bytes under the same path are refused (a receipt is written once). Each publish is
# one commit made with git's plumbing (neither the checkout nor its index is touched), pushed
# as a fast-forward and rebuilt on a refusal: never a forced push. Opt-in per repository: the
# callers publish only where bench/workstation-queue.txt declares "# receipts: evidence".
# Nothing here names a repository: the file is the same in every repository that uses it.
set -euo pipefail
die() { echo "receipt: $*" >&2; exit 1; }
remote=${EVIDENCE_REMOTE:-origin}   # (overridable only so the tests can use a scratch repository)
branch=evidence

queue_text() {
  local def
  def=$(git symbolic-ref --quiet --short "refs/remotes/$remote/HEAD" 2>/dev/null || echo "$remote/master")
  git show "$def:bench/workstation-queue.txt" 2>/dev/null \
    || cat "$(git rev-parse --show-toplevel 2>/dev/null)/bench/workstation-queue.txt" 2>/dev/null || true
}
meta() { queue_text | sed -n "s/^#[[:space:]]*$1:[[:space:]]*\([^[:space:]]*\)[[:space:]]*\$/\1/p" | head -1; }
expect() {  # seconds, nothing when unset, "malformed" when unreadable
  local v
  v=$(queue_text | awk -v r="$1" '!/^[[:space:]]*#/ && $1 == r {
        for (k = 3; k <= 5 && k <= NF; k++) if ($k ~ /^expect=/) {print substr($k, 8); exit}
        print ""; exit }')
  [[ -n $v ]] || return 0
  awk -v v="$v" 'BEGIN {
    if (match(v, /^[0-9]+(\.[0-9]+)?/)) { n = substr(v, 1, RLENGTH); u = substr(v, RLENGTH + 1) }
    else { print "malformed"; exit }
    m = (u == "s") ? 1 : (u == "m" || u == "min") ? 60 : (u == "h") ? 3600 : 0
    if (!m || n <= 0) { print "malformed"; exit }
    printf "%d\n", n * m + 0.5 }'
}
# The lane a recipe's queue rows put it in ("exploratory", or nothing for production), read from
# the same trusted queue copy: a label every record of an exploratory run carries, never a claim
# the run itself can make (frontier/OPERATIONS.md, "The exploratory lane").
lane() {
  # the waiter's own decision (WORKSTATION_LANE, from the queue it read) can only add the label; the queue's row is the other source, so a row removed mid-run does not drop it
  [[ ${WORKSTATION_LANE:-} == exploratory ]] && { echo exploratory; return 0; }
  queue_text | awk -v r="$1" '!/^[[:space:]]*#/ && $1 == r {
        for (k = 3; k <= NF && $k ~ /^[a-z]+=/; k++) if ($k ~ /^lane=/) {print substr($k, 6); exit} }' | head -1
}
lane_kv() {  # "lane=<lane>" for a labelled recipe, nothing for the production lane
  local l; l=$(lane "$1")
  [[ $l =~ ^[a-z]+$ ]] && printf 'lane=%s' "$l"
  return 0
}
publish_path() {  # <path> <file> <commit label>: append-only, idempotent, never forced
  local path=$1 file=$2 label=$3 blob try parent have index tree commit
  blob=$(git hash-object -w "$file")
  for try in 1 2 3 4; do
    git fetch -q "$remote" "+refs/heads/$branch:refs/remotes/$remote/$branch" 2>/dev/null || true
    parent=$(git rev-parse -q --verify "refs/remotes/$remote/$branch^{commit}" || true)
    if [ -n "$parent" ] && have=$(git rev-parse -q --verify "$parent:$path" 2>/dev/null); then
      [ "$have" = "$blob" ] || die "$path is already published with different contents; a receipt is written once"
      echo "receipt: $path already published"
      return 0
    fi
    index=$(mktemp -u)
    if [ -n "$parent" ]; then GIT_INDEX_FILE=$index git read-tree "$parent"; fi
    GIT_INDEX_FILE=$index git update-index --add --cacheinfo "100644,$blob,$path"
    tree=$(GIT_INDEX_FILE=$index git write-tree)
    rm -f "$index"
    commit=$(git commit-tree "$tree" ${parent:+-p "$parent"} -m "receipt: $label")
    if git push -q "$remote" "$commit:refs/heads/$branch" 2>/dev/null; then
      echo "receipt: published $path at $commit"
      return 0
    fi
    sleep $((try * ${RECEIPT_RETRY_SECS:-2}))
  done
  die "could not publish $path (the run is unaffected; the receipt can be published again)"
}
self=$(realpath "${BASH_SOURCE[0]}")

case ${1:-} in
meta)
  meta "${2:?usage: receipt.sh meta <key>}"
  ;;
expect)
  expect "${2:?usage: receipt.sh expect <recipe>}"
  ;;
start)
  recipe=${2:?usage: receipt.sh start <recipe> <pin> <branch> <log> [args...]}
  pin=${3:?} branch_name=${4:?} log=${5-}
  shift 5 || shift $#
  [[ $pin =~ ^[0-9a-f]{40}$ ]] || die "not an exact 40-hex pin: $pin"
  epoch=$(date -u +%s)
  started=$(date -u -d "@$epoch" +%Y-%m-%dT%H:%M:%SZ)
  attempt="$recipe/$(date -u -d "@$epoch" +%Y%m%dT%H%M%SZ)-${pin:0:12}"
  exp=$(expect "$recipe")
  factor=${WORKSTATION_OVERRUN_FACTOR:-2}
  [[ $factor =~ ^[1-9][0-9]*$ ]] || factor=2
  eta="" overdue=""
  if [[ $exp =~ ^[0-9]+$ ]]; then
    eta=$(date -u -d "@$((epoch + exp))" +%Y-%m-%dT%H:%M:%SZ)
    overdue=$(date -u -d "@$((epoch + factor * exp))" +%Y-%m-%dT%H:%M:%SZ)
  fi
  host=$(lscpu 2>/dev/null | sed -n 's/^Model name: *//p' | head -1)
  rec=$(mktemp)
  bash "$self" json schema:int=1 event=started attempt="$attempt" recipe="$recipe" \
    args="$*" branch="$branch_name" pin="$pin" started_at="$started" host="$host" \
    expect_seconds:int="${exp//malformed/}" expect_declared="$([[ $exp == malformed ]] && echo malformed || echo "${exp:+yes}")" \
    eta="$eta" overdue_at="$overdue" overrun_factor:int="$factor" log="$log" \
    repo="$(meta repo)" $(lane_kv "$recipe") > "$rec"
  # A cooperative recipe (its frozen plan bench/cooperative/<recipe>.json at this checkout, the
  # ready pin) records its registration in started.json (bench/cooperative/LIFECYCLE.md §4),
  # so every reader classifies the attempt as cooperative from its own receipts.
  plan="$(git rev-parse --show-toplevel 2>/dev/null)/bench/cooperative/$recipe.json"
  if [ -f "$plan" ]; then
    python3 -I -c '
import hashlib, json, sys
rec_path, plan_path = sys.argv[1:]
plan = json.load(open(plan_path))
rec = json.load(open(rec_path))
rec.update(cooperative=True, registration=hashlib.sha256(json.dumps(plan, sort_keys=True).encode()).hexdigest(),
           purpose=plan.get("purpose"), batches=plan.get("batches"), budget_seconds=plan.get("budget_seconds"),
           roles=plan.get("roles") or {"candidate": rec["pin"]})
for key in ("investigation", "batch_seconds", "investigation_budget_seconds"):
    if key in plan:
        rec[key] = plan[key]
json.dump(rec, open(rec_path, "w"), indent=1, sort_keys=True)
' "$rec" "$plan" || { rm -f "$rec"; die "unreadable cooperative plan $plan"; }
  fi
  bash "$self" publish "$attempt" started "$rec" >&2 || { rm -f "$rec"; exit 1; }
  rm -f "$rec"
  echo "$attempt $started"
  ;;
end)
  attempt=${2:?usage: receipt.sh end <attempt> <recipe> <pin> <exit> <started> <log>}
  recipe=${3:?} pin=${4:?} rc=${5:?} started=${6:?} log=${7-}
  rec=$(mktemp)
  bash "$self" json schema:int=1 event=ended attempt="$attempt" recipe="$recipe" pin="$pin" \
    exit:int="$rc" outcome="${RECEIPT_OUTCOME:-$([[ $rc == 0 ]] && echo passed || echo failed)}" \
    started_at="$started" ended_at="$(date -u +%Y-%m-%dT%H:%M:%SZ)" log="$log" $(lane_kv "$recipe") > "$rec"
  bash "$self" publish "$attempt" ended "$rec" || { rm -f "$rec"; exit 1; }
  rm -f "$rec"
  ;;
attempt)
  recipe=${2:?usage: receipt.sh attempt <recipe> <pin>} pin=${3:?usage: receipt.sh attempt <recipe> <pin>}
  [[ $recipe =~ ^[A-Za-z0-9._-]+$ ]] || die "bad recipe name: $recipe"
  [[ $pin =~ ^[0-9a-f]{40}$ ]] || die "not an exact 40-hex pin: $pin"
  echo "$recipe/$(date -u +%Y%m%dT%H%M%SZ)-${pin:0:12}"
  ;;
json)
  shift
  python3 -I -c '
import json, sys
out = {}
for arg in sys.argv[1:]:
    key, _, value = arg.partition("=")
    if key.endswith(":int"):
        key = key[:-4]
        value = int(value) if value.strip().lstrip("-").isdigit() else None
    out[key] = value
print(json.dumps(out, indent=1, sort_keys=True))
' "$@"
  ;;
publish)
  attempt=${2:?usage: receipt.sh publish <attempt> <event> <file.json>}
  event=${3:?usage: receipt.sh publish <attempt> <event> <file.json>}
  file=${4:?usage: receipt.sh publish <attempt> <event> <file.json>}
  [[ $attempt =~ ^[A-Za-z0-9._-]+/[0-9]{8}T[0-9]{6}Z-[0-9a-f]{12}$ ]] || die "bad attempt id: $attempt"
  [[ $event =~ ^(started|evidence|ended|suspended|batch-[0-9]{4})$ ]] || die "bad event: $event"
  [ -f "$file" ] || die "no receipt file $file"
  python3 -I -c 'import json, sys; json.load(open(sys.argv[1]))' "$file" 2>/dev/null \
    || die "$file is not JSON"
  publish_path "receipts/$attempt/$event.json" "$file" "$attempt $event"
  ;;
refuse)
  recipe=${2:?usage: receipt.sh refuse <recipe> <pin> <stage> <reason> [args...]}
  pin=${3:?} stage=${4:?} reason=${5:?}
  shift 5 || shift $#
  [[ $recipe =~ ^[A-Za-z0-9._-]+$ ]] || die "bad recipe name: $recipe"
  [[ $pin =~ ^[0-9a-f]{40}$ ]] || die "not an exact 40-hex pin: $pin"
  [[ $stage =~ ^[a-z0-9-]+$ ]] || die "bad stage: $stage"
  rec=$(mktemp)
  python3 -I -c '
import datetime, hashlib, json, os, re, sys
recipe, pin, stage, reason, branch_head, branch, *args = sys.argv[1:]
lane = os.environ.get("REFUSAL_LANE", "")
home = os.environ.get("HOME", "")
text = reason
if home and home != "/":
    text = text.replace(home, "~")
text = re.sub(r"(gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|(?i:(?:token|password|secret|authorization)[=: ]+)\S+)", "<removed>", text)
text = " ".join("".join(c if c.isprintable() else " " for c in text).split())[:600]
key = hashlib.sha256("|".join((recipe, pin, stage, text, ",".join(args))).encode()).hexdigest()[:8]
now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
print(f"{recipe}/{pin[:12]}-{key}")
print(json.dumps({"schema": 1, "event": "refused", "recipe": recipe, "pin": pin, "stage": stage,
                  "reason": text, "args": ",".join(args), "branch": branch,
                  "branch_head": branch_head, "refused_at": now,
                  **({"lane": lane} if re.fullmatch(r"[a-z]+", lane) else {})}, indent=1, sort_keys=True))
' "$recipe" "$pin" "$stage" "$reason" "${REFUSAL_BRANCH_HEAD:-}" "${REFUSAL_BRANCH:-}" "$@" > "$rec" || { rm -f "$rec"; die "could not build the refusal"; }
  id=$(head -1 "$rec"); sed -i 1d "$rec"
  publish_path "refusals/$id.json" "$rec" "refusal $id"
  rm -f "$rec"
  ;;
interrupted)
  attempt=${2:?usage: receipt.sh interrupted <attempt> <recipe> <pin> <started> <log> <why>}
  recipe=${3:?} pin=${4:?} started=${5:?} log=${6-} why=${7-interrupted}
  rec=$(mktemp)
  bash "$self" json schema:int=1 event=ended attempt="$attempt" recipe="$recipe" pin="$pin" \
    exit:int= outcome=interrupted why="${why:0:200}" \
    started_at="$started" ended_at="$(date -u +%Y-%m-%dT%H:%M:%SZ)" log="$log" $(lane_kv "$recipe") > "$rec"
  bash "$self" publish "$attempt" ended "$rec" || { rm -f "$rec"; exit 1; }
  rm -f "$rec"
  ;;
*)
  die "usage: receipt.sh attempt|json|publish ..."
  ;;
esac

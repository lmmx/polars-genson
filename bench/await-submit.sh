#!/usr/bin/env bash
# Wait for a frozen recipe's ready signal, run it once with `just submit`, then suspend the
# machine.
#
#   just submit-when-ready <recipe> <branch> [--no-suspend] [--hours N] [--args A,B]
#   (or: bash bench/await-submit.sh <recipe> <branch> ...)
# --args A,B passes A and B to the recipe: `just submit <recipe> A B`.
#
# The signal is a tag on origin, set through .github/workflows/run-signal.yml (a dispatch, or a
# reconciled run request) by the participant whose claim owns the run, only once the recipe is
# frozen, reviewed and green (frontier/OPERATIONS.md):
#   ready/<recipe>  points at the exact commit to run. The script requires that commit to
#                   be on <branch>, checks it out (detached), then runs
#                   `just submit <recipe>` once. So the branch may move on meanwhile.
#   hold/<recipe>   stop without running anything.
# It polls every minute, for at most --hours (default 8; 0 looks once and doesn't wait). Whatever the outcome (run passed,
# run failed, hold, timeout or a refusal), it suspends afterwards, unless --no-suspend.
# Nothing is written to the home directory itself. The waiter's state goes where the XDG
# Base Directory spec puts state, under ${XDG_STATE_HOME:-~/.local/state}/<repo>/workstation/,
# where <repo> is the name of the checkout's origin repository:
#   logs/await-submit-<recipe>-<stamp>.log   everything this waiter prints;
#   ran/<recipe>-<sha>                       the once-per-commit markers.
# (Until 15 November 2026 these were ~/await-submit-*.log and ~/.cache/await-submit/; they have
# been moved, and markers in the old place are no longer read.)
# One run at a time on the machine: just before the run, the waiter takes the flock on
# ${XDG_STATE_HOME:-~/.local/state}/workstation/queue.lock (or keeps the one bench/run-queue.sh
# holds and passes down), and refuses if anything else holds it.
#
# Guarantees:
# - a run happens at most once per recipe and commit on this machine: a marker directory
#   under ran/ is made atomically just before the run, so a restarted or second watcher
#   refuses;
# - HOLD is checked once more just before the run;
# - an annotated ready tag is resolved to its commit;
# - a failed check of origin is logged, and retried at the next poll;
# - the exit status is 0 only when the run ran and passed: 1 when it failed, 3 on HOLD,
#   4 on timeout, 5 on a refusal.
# Receipts: where bench/workstation-queue.txt declares "# receipts: evidence", the run's start,
# its archived evidence and its end are published as small immutable JSON receipts on origin's
# `evidence` branch, under receipts/<recipe>/<start>-<pin12>/ (bench/receipt.sh, read from
# origin's default branch, never the checked-out pin's copy): started.json before the run (the
# exact pin, branch, args, start, host, this waiter's log and, when the queue line declares
# expect=, the ETA and the overdue time), evidence.json once `just submit` archives the bundle,
# and ended.json with the exit status when it returns. Any participant reads them with
# `frontier.py workstation` or `git ls-tree -r origin/evidence receipts/`; nothing is posted or
# addressed to anyone. A receipt is best effort: one that can't be published is logged and the
# run goes on (its bundle is still archived by `just submit`). An older pin's own submit.sh
# may still try to post its notice on a retired issue: the waiter gives it a stand-in for gh
# that captures that post instead, and turns it into the attempt's evidence.json, checked
# against the bundle's digest on the evidence branch.
# Housing (bench/podman/README.md): where the owner's ${XDG_CONFIG_HOME:-~/.config}/workstation/
# housing selects `backend = podman`, the exact pin's code runs only inside a rootless Podman
# container (bench/podman/housing.py, read from origin's default branch with the rest of the
# trusted runner, never from the pin): atomic recipes as `just <recipe>` in the container, then
# the trusted submit.sh archives the one bundle; cooperative recipes through the trusted driver,
# whose preparation and measurement alone run in the container. The housing is prepared and
# verified before the ran/ marker and before any receipt, so a refusal consumes nothing; it never
# falls back to native execution. Unset (or WORKSTATION_HOUSING=native), runs are native as before.
# A repository that still declares "# channel: N" (an issue for notices) also gets a short
# start and failure notice there, as before; mibz2 declares none. AWAIT_SUBMIT_NOTICES=0 turns
# notices and receipts off.
# The exploratory lane (owner sign-off, 21 December 2026; frontier/OPERATIONS.md, "The exploratory
# lane"): a recipe whose queue rows carry lane=exploratory is admitted, in place of the benchmark
# validation check above, by bench/exploratory.py (read from origin's default branch, never the
# pin's): the pin's diff against the default branch touches nothing in src/, Cargo.toml or
# Cargo.lock, and the Exploratory check workflow has set exploratory-ok/<recipe>/<pin>. Before and
# after the run the checkout is reset to a clean copy of the pin, its untracked files discarded
# (a dirty checkout is not a refusal here, and a file the recipe leaves behind is not a failure).
# Housed, the host checkout is reset to the commit it already has, never to the pin. The run's
# receipts and archive carry the label (bench/receipt.sh, bench/submit.sh); it is never
# acceptance or adoption evidence.
# Nothing here names a repository: the file is the same in every repository that uses it.
set -uo pipefail

# Run from a copy, so that checking out another branch can't change this script mid-run.
if [[ "${AWAIT_SUBMIT_COPY:-}" != 1 ]]; then
  tmp=$(mktemp /tmp/await-submit.XXXXXX.sh)
  cp "$0" "$tmp"
  AWAIT_SUBMIT_COPY=1 exec bash "$tmp" "$@"
fi

usage="usage: await-submit.sh <recipe> <branch> [--no-suspend] [--hours N] [--args A,B]"
# the lane is this waiter's own decision, below, from the default branch's queue: nothing inherited
unset WORKSTATION_LANE
recipe=${1:?$usage}
branch=${2:?$usage}
shift 2
suspend=1
hours=8
poll=${AWAIT_SUBMIT_POLL:-60}
[[ $poll =~ ^[1-9][0-9]*$ ]] || { echo "AWAIT_SUBMIT_POLL must be positive seconds"; exit 2; }
args=()
while (($#)); do
  case $1 in
    --no-suspend) suspend=0 ;;
    --hours) hours=$2; shift ;;
    --args) IFS=, read -r -a args <<<"$2"; shift ;;
    *) echo "unknown option $1"; exit 2 ;;
  esac
  shift
done

# State, per the XDG Base Directory spec (a relative XDG_STATE_HOME is ignored, as it says)
state_home=${XDG_STATE_HOME:-}
[[ $state_home == /* ]] || state_home=$HOME/.local/state
cd "$(git rev-parse --show-toplevel)" || { echo "not in a git checkout"; exit 2; }
name=$(git remote get-url origin 2>/dev/null) || { echo "the checkout has no origin remote"; exit 2; }
name=${name%/}; name=${name%.git}; name=${name##*/}
state=$state_home/$name/workstation
mkdir -p "$state/logs" "$state/ran" || { echo "could not make $state"; exit 2; }
log=$state/logs/await-submit-${recipe}-$(date -u +%Y%m%dT%H%M%SZ).log
exec > >(tee -a "$log") 2>&1
say() { echo "[$(date -u +%H:%M:%S)] $*"; }

# A setting bench/workstation-queue.txt declares on a "# <key>: <value>" line: origin's default
# branch's copy when it has one, else the checkout's, never a mix (a checkout left at an old
# pin must not revive a retired setting).
queue_meta() {
  local def
  def=$(git symbolic-ref --quiet --short refs/remotes/origin/HEAD 2>/dev/null || echo origin/master)
  { git show "$def:bench/workstation-queue.txt" 2>/dev/null || cat bench/workstation-queue.txt 2>/dev/null; } \
    | sed -n "s/^#[[:space:]]*$1:[[:space:]]*\([^[:space:]]*\)[[:space:]]*\$/\1/p" | head -1
}
# This recipe's declared upper duration as seconds (an expect= column on its queue line, read
# from origin's default branch (the matching recipe and branch), else the checkout's copy); nothing when unset, and
# "malformed" when it cannot be read as a number with an explicit unit.
queue_expect() {
  local def v
  def=$(git symbolic-ref --quiet --short refs/remotes/origin/HEAD 2>/dev/null || echo origin/master)
  v=$({ git show "$def:bench/workstation-queue.txt" 2>/dev/null || cat bench/workstation-queue.txt 2>/dev/null; } \
    | awk -v r="$recipe" -v b="$branch" '!/^[[:space:]]*#/ && $1 == r && $2 == b {
        for (k = 3; k <= 5 && k <= NF; k++) if ($k ~ /^expect=/) {print substr($k, 8); exit}
        print ""; exit }')
  [[ -n $v ]] || return 0
  awk -v v="$v" 'BEGIN {
    if (match(v, /^[0-9]+(\.[0-9]+)?/)) { n = substr(v, 1, RLENGTH); u = substr(v, RLENGTH + 1) }
    else { print "malformed"; exit }
    m = (u == "s") ? 1 : (u == "m" || u == "min") ? 60 : (u == "h") ? 3600 : 0
    if (!m || n * m < 0.5 || n * m > 2147483647) { print "malformed"; exit }
    printf "%d\n", n * m + 0.5 }'
}
# Read now, before the ready commit is checked out (an older commit may not declare them)
def_branch=$(git symbolic-ref --quiet --short refs/remotes/origin/HEAD 2>/dev/null || echo origin/master)
timeout 60 git fetch -q origin "${def_branch#origin/}" 2>/dev/null || true
repo=${EVIDENCE_REPO:-$(queue_meta repo)}
channel=${EVIDENCE_CHANNEL:-$(queue_meta channel)}
receipts=$(queue_meta receipts)
expect_secs=$(queue_expect)
[[ ${AWAIT_SUBMIT_NOTICES:-1} == 1 ]] || receipts=""
watcher=""; watcher_script=""
stop_watcher() {
  [[ -n $watcher ]] || return 0
  # Only the isolated observer and its helpers; never the benchmark process group.
  kill -TERM -- "-$watcher" 2>/dev/null || kill -TERM "$watcher" 2>/dev/null || true
  wait "$watcher" 2>/dev/null || true
  watcher=""
}
cleanup_tmp() { stop_watcher; rm -f "${watcher_script:-}"; rm -f "${receipt_sh:-}" "${housing_py:-}" "${ab_validation_py:-}" "${exploratory_py:-}"; [[ -z ${legacy_dir:-} ]] || rm -rf "$legacy_dir"
  [[ -z ${runner_dir:-} ]] || rm -rf "$runner_dir"; }
trap cleanup_tmp EXIT
# bench/receipt.sh from origin's default branch (else this checkout's), copied now, before the
# ready commit is checked out
receipt_sh=""
if [[ $receipts == evidence ]]; then
  receipt_sh=$(mktemp /tmp/receipt.XXXXXX.sh)
  git show "$def_branch:bench/receipt.sh" > "$receipt_sh" 2>/dev/null \
    || cp bench/receipt.sh "$receipt_sh" 2>/dev/null \
    || { say "no bench/receipt.sh on $def_branch or here: receipts are off for this run"; receipts=""; }
fi

# The exploratory lane's rule and reset, from origin's default branch (never the pin's), copied now.
exploratory_py=""
if git cat-file -e "$def_branch:bench/exploratory.py" 2>/dev/null; then
  exploratory_py=$(mktemp /tmp/exploratory.XXXXXX.py)
  git show "$def_branch:bench/exploratory.py" > "$exploratory_py" || exploratory_py=""
fi

# The housing backend, decided now by origin's default branch's housing.py (never the pin's).
# The trusted runner snapshot (that branch's bench/ and lifecycle module) is taken now too, so
# nothing the pin's checkout brings is run on the host under the housing.
housing=native; housing_py=""; runner_dir=""; runner_commit=""
housing_conf=${XDG_CONFIG_HOME:-}; [[ $housing_conf == /* ]] || housing_conf=$HOME/.config
housing_conf=$housing_conf/workstation/housing
if git cat-file -e "$def_branch:bench/podman/housing.py" 2>/dev/null; then
  housing_py=$(mktemp /tmp/housing.XXXXXX.py)
  git show "$def_branch:bench/podman/housing.py" > "$housing_py" \
    && housing=$(python3 -I "$housing_py" mode) \
    || { echo "REFUSED: the workstation housing configuration is unreadable or malformed; nothing was run"; exit 5; }
else
  # (a default branch without housing support: refuse rather than run natively when the owner
  # asked for a container)
  b=${WORKSTATION_HOUSING:-$(sed -n 's/^[[:space:]]*backend[[:space:]]*=[[:space:]]*\([A-Za-z]*\).*/\1/p' "$housing_conf" 2>/dev/null | tail -1)}
  [[ ${b:-native} == native ]] \
    || { echo "REFUSED: the housing selects '$b', which $def_branch's await-submit.sh cannot provide; nothing was run natively"; exit 5; }
fi
if [[ $housing == podman ]]; then
  runner_dir=$(mktemp -d /tmp/housing-runner.XXXXXX)
  runner_commit=$(git rev-parse "$def_branch")
  git archive "$def_branch" bench frontier/tools/experiment_lifecycle.py | tar -x -C "$runner_dir" \
    || { echo "REFUSED: could not snapshot the trusted runner at $def_branch; nothing was run"; exit 5; }
  say "housing: podman; trusted runner $def_branch at ${runner_commit:0:12}"
fi

# Post a notice on a repository's declared notice issue (only where it still declares one; best
# effort, at most 60 s: a notice never stops or fails the run)
notice() {
  [[ ${AWAIT_SUBMIT_NOTICES:-1} == 1 ]] || return 0
  [[ -n $repo && -n $channel ]] || return 0
  local gh=${GH:-gh} body url
  body=$(printf 'FROM: workstation\nRE: %s\nTYPE: LOG\n\n%s\n' \
    "$recipe at ${ready:-?}" "$1")
  if url=$(timeout 60 "$gh" api "repos/$repo/issues/$channel/comments" -f "body=$body" --jq .html_url 2>/dev/null); then
    say "notice posted: $url"
  else
    say "notice not posted (gh failed or timed out); the run goes on"
  fi
  return 0
}

# A signalled job this runner saw and would not start, before anything ran or was marked: say why
# on the evidence branch (bench/receipt.sh refuse), once per recipe, pin, stage and reason, so an
# agent with repository access alone can repair it. Best effort; it consumes nothing.
stage=startup refusal_detail=""
refuse_receipt() {  # <REFUSED: message>
  [[ $receipts == evidence && -n ${receipt_sh:-} && -z ${attempt:-} && ${ready:-} =~ ^[0-9a-f]{40}$ ]] || return 0
  local head why=${1#REFUSED: }
  head=$(git rev-parse -q --verify "$def_branch^{commit}" 2>/dev/null || true)
  [[ -z $refusal_detail ]] || why="$why: $refusal_detail"
  REFUSAL_LANE=${lane:-} REFUSAL_BRANCH=$branch REFUSAL_BRANCH_HEAD=$head timeout 120 bash "$receipt_sh" refuse \
    "$recipe" "$ready" "$stage" "$why" "${args[@]}" 2>&1 | sed 's/^/  /'
  [[ ${PIPESTATUS[0]} == 0 ]] || say "receipt: the refusal receipt was not published (the refusal stands; see this log)"
}
finish() {
  stop_watcher
  say "outcome: $1"
  # an exploratory run leaves a clean checkout behind, whatever its outcome
  if [[ -n ${reset_target:-} ]]; then
    python3 -I "$exploratory_py" reset --pin "$reset_target" --cwd "$(git rev-parse --show-toplevel)" \
      || say "WARNING: the exploratory reset after the run failed; the checkout may be dirty"
  fi
  [[ $1 != REFUSED:* ]] || refuse_receipt "$1"
  if ((suspend)); then
    say "suspending in 30 s (Ctrl-C to cancel)"
    sleep 30
    systemctl suspend || say "systemctl suspend failed"
  fi
  exit "${2:-0}"
}

# Print origin's ready/hold refs, with annotated tags resolved to their commits.
# Fails, and says so, when origin can't be read.
query() {
  local out
  if ! out=$(git ls-remote --tags origin "refs/tags/ready/$recipe" "refs/tags/ready/$recipe^{}" \
               "refs/tags/hold/$recipe" 2>&1); then
    say "could not read origin's tags (retrying at the next poll): $out"
    return 1
  fi
  printf '%s\n' "$out"
}
ready_commit() {  # the peeled commit if the tag is annotated, else the tag's own target
  local peeled plain
  peeled=$(awk -v r="refs/tags/ready/$recipe^{}" '$2==r {print $1}' <<<"$1")
  plain=$(awk -v r="refs/tags/ready/$recipe" '$2==r {print $1}' <<<"$1")
  echo "${peeled:-$plain}"
}

say "waiting for ready/$recipe or hold/$recipe on origin (every ${poll} s, up to ${hours} h); log $log"

deadline=$(( $(date +%s) + hours * 3600 ))
ready=""
while :; do
  if refs=$(query); then
    if grep -q "refs/tags/hold/$recipe\$" <<<"$refs"; then
      finish "HOLD: hold/$recipe is set; nothing was run" 3
    fi
    ready=$(ready_commit "$refs")
  fi
  [[ -n "$ready" ]] && break
  (( $(date +%s) + poll <= deadline )) || break
  sleep "$poll"
done
[[ -z "$ready" ]] && finish "TIMEOUT: no ready/$recipe after ${hours} h; nothing was run" 4
stage=signal-pin
[[ -z ${WORKSTATION_EXPECTED_PIN:-} || $ready == "$WORKSTATION_EXPECTED_PIN" ]] \
  || finish "REFUSED: selected ready pin moved" 5
say "ready/$recipe -> $ready"

# The lane comes from the default branch's queue rows for this recipe, never from the pin or the
# environment; an unreadable or mixed lane, or a lane this runner cannot judge, is a refusal.
stage=lane
lane=""; reset_target=""
queue_text=$(git show "$def_branch:bench/workstation-queue.txt" 2>/dev/null || true)
if [[ -n $exploratory_py ]]; then
  lane=$(python3 -I "$exploratory_py" lane --recipe "$recipe" --queue - <<<"$queue_text" 2>&1) \
    || finish "REFUSED: the queue's lane for $recipe is unreadable ($lane); nothing was run" 5
  [[ $lane != production ]] || lane=""
elif grep -Eq '(^|[[:space:]])lane=' <<<"$queue_text"; then
  finish "REFUSED: the queue has lane= rows and $def_branch has no bench/exploratory.py to judge them; nothing was run" 5
fi
# (receipt.sh and submit.sh label every record from it, as well as from the queue's row)
[[ -z $lane ]] || { export WORKSTATION_LANE=$lane
  say "lane: $lane (its own admission, a reset checkout before and after, never acceptance evidence)"; }

stage=checkout-clean
if [[ -n $lane ]]; then
  : # reset below, once admitted: a dirty checkout is cleaned, not refused
elif [[ -n "$(git status --porcelain)" ]]; then
  git status --short
  finish "REFUSED: the checkout has uncommitted changes; nothing was run" 5
fi
stage=fetch
git fetch origin "$branch" || finish "REFUSED: could not fetch $branch" 5
stage=pin-not-on-branch
git merge-base --is-ancestor "$ready" "origin/$branch" 2>/dev/null \
  || { refusal_detail="signal a commit on $branch that carries the queue row (its head is $(git rev-parse -q --verify "origin/$branch" | cut -c1-12))"
       finish "REFUSED: the ready commit $ready is not on $branch; nothing was run" 5; }
# Check CI using the trusted default branch's reader. The ready commit is only
# inspected as Git data, and a refusal leaves the attempt marker unconsumed.
if [[ -n $lane ]]; then
  stage=admission
  admit_out=$(timeout 60 python3 -I "$exploratory_py" admit --pin "$ready" --recipe "$recipe" --base "$def_branch" 2>&1) \
    || { printf '%s\n' "$admit_out"; refusal_detail=$admit_out
         finish "REFUSED: exploratory admission failed; nothing was run" 5; }
  tags=$(timeout 60 git ls-remote --tags origin "refs/tags/exploratory-ok/$recipe/$ready" 2>&1) \
    || finish "REFUSED: could not read the exploratory check's tag; nothing was run" 5
  [[ $(awk -v r="refs/tags/exploratory-ok/$recipe/$ready" '$2 == r {print $1}' <<<"$tags") == "$ready" ]] \
    || { refusal_detail="dispatch the Exploratory check workflow for this recipe and pin"
         finish "REFUSED: no exploratory-ok/$recipe/$ready on origin: the fast check has not passed; nothing was run" 5; }
elif git cat-file -e "$def_branch:bench/ab_recipe_ci.py" 2>/dev/null; then
  ab_validation_py=$(mktemp /tmp/ab-validation.XXXXXX.py) \
    || finish "REFUSED: could not stage the benchmark validation reader" 5
  stage=admission
  git show "$def_branch:bench/ab_recipe_ci.py" > "$ab_validation_py" \
    && admit_out=$(timeout 45 python3 -I "$ab_validation_py" admit "$ready" "$recipe" "$repo" "${args[@]}" 2>&1) \
    || { printf '%s\n' "${admit_out:-}"; refusal_detail=${admit_out:-}
         finish "REFUSED: benchmark validation check failed; nothing was run" 5; }
fi
# Housed, the pin is never checked out here: the host checkout stays as it is (no host tool can
# then read the pin's configuration), and the housing makes its own exact-pin clone.
if [[ -n $lane ]]; then
  stage=reset
  reset_target=$ready
  [[ $housing == native ]] || reset_target=$(git rev-parse HEAD)
  python3 -I "$exploratory_py" reset --pin "$reset_target" --cwd "$(git rev-parse --show-toplevel)" \
    || { reset_target=""; finish "REFUSED: could not reset the checkout for an exploratory run; nothing was run" 5; }
fi
if [[ $housing == native ]]; then
  git checkout --quiet --detach "$ready" || finish "REFUSED: could not check out $ready" 5
  head=$(git rev-parse HEAD)
  [[ "$head" == "$ready" ]] || finish "REFUSED: HEAD is $head, not the ready commit $ready; nothing was run" 5
fi

# HOLD once more, just before the run.
stage=dispatch-recheck
refs=$(query) || finish "REFUSED: unknown origin state before dispatch" 5
[[ $(ready_commit "$refs") == "$ready" ]] || finish "REFUSED: ready pin moved before dispatch" 5
if grep -q "refs/tags/hold/$recipe\$" <<<"$refs"; then
  finish "HOLD: hold/$recipe was set before the run started; nothing was run" 3
fi
if [[ -n ${WORKSTATION_EXPECTED_PIN:-} ]]; then
  stage=queue-row
  timeout 60 git fetch -q origin "${def_branch#origin/}" || finish "REFUSED: queue refresh failed" 5
  git show "$def_branch:bench/workstation-queue.txt" | awk -v r="$recipe" -v b="$branch" -v expected="${WORKSTATION_QUEUE_ARGS:--}" \
    '$1==r && $2==b {a="-"; for(k=3;k<=4 && k<=NF;k++) if($k ~ /^args=./) a=substr($k,6); if(a==expected) found=1} END {exit !found}'  \
    || finish "REFUSED: selected queue row removed" 5
fi
stage=machine-lock
# One run at a time on the machine: keep the lock a queue runner passed down (flock on the same
# open file succeeds), else take it, held on fd 9 until this waiter exits.
if ! { [[ ${WORKSTATION_LOCK_FD:-} =~ ^[0-9]+$ ]] && flock -n "$WORKSTATION_LOCK_FD" 2>/dev/null; }; then
  lock=$state_home/workstation/queue.lock
  if ! { mkdir -p "${lock%/*}" && exec 9>>"$lock"; }; then
    finish "REFUSED: could not open the machine lock $lock; nothing was run" 5
  fi
  flock -n 9 || finish "REFUSED: another workstation run holds the machine lock $lock ($(cat "$lock" 2>/dev/null)); nothing was run" 5
  echo "pid $$, await-submit.sh $recipe, since $(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$lock"
  export WORKSTATION_LOCK_FD=9
fi
# A housing container still present while the machine lock is held is an orphan of a killed
# waiter: remove it before anything else uses the machine, natively or housed (best effort).
if [[ -n $housing_py ]] && command -v "${WORKSTATION_PODMAN:-podman}" > /dev/null 2>&1; then
  python3 -I "$housing_py" orphans || true
fi
# An abrupt end (power loss, SIGKILL) leaves a started receipt and a marker on this machine but no
# end. We hold the machine lock, so nothing here is running: give each such attempt, once, a
# terminal ended receipt with outcome=interrupted (never a guess at its result; a bundle that was
# archived is still read from its evidence receipt). Best effort; the marker stays, so the pin
# is not rerun by this runner.
reconcile_interrupted() {
  [[ $receipts == evidence && -n ${receipt_sh:-} ]] || return 0
  timeout 60 git fetch -q origin "+refs/heads/evidence:refs/remotes/origin/evidence" 2>/dev/null || return 0
  local m a st name pin r ev=refs/remotes/origin/evidence
  for m in "$state"/ran/*/; do
    m=${m%/}; name=${m##*/}
    [[ -f $m/receipt && ! -f $m/resumable && ! -f $m/reconciled ]] || continue
    read -r a st < "$m/receipt" || continue
    git cat-file -e "$ev:receipts/$a/started.json" 2>/dev/null || continue
    if git cat-file -e "$ev:receipts/$a/ended.json" 2>/dev/null \
       || git cat-file -e "$ev:receipts/$a/evidence.json" 2>/dev/null; then
      touch "$m/reconciled"; continue
    fi
    pin=${name: -40}; r=${a%%/*}
    [[ $pin =~ ^[0-9a-f]{40}$ ]] || continue
    if timeout 120 bash "$receipt_sh" interrupted "$a" "$r" "$pin" "$st" "" \
         "no end receipt; the runner found it unended at a later dispatch (killed or power loss)" 2>&1 | sed 's/^/  /' \
       && [[ ${PIPESTATUS[0]} == 0 ]]; then
      touch "$m/reconciled"; say "receipt: $a recorded as interrupted"
    fi
  done
}
reconcile_interrupted

# At most once per recipe and commit on this machine (mkdir is atomic).
mark=$state/ran/$recipe-$ready
cooperative=0
plan=bench/cooperative/$recipe.json
if [[ $housing == native ]]; then
  [[ -f $plan && -f bench/cooperative.py ]] && cooperative=1
else
  git cat-file -e "$ready:$plan" 2>/dev/null && git cat-file -e "$ready:bench/cooperative.py" 2>/dev/null \
    && cooperative=1
fi
# Housed children run in the background and are waited for, so a SIGTERM, SIGINT or SIGHUP to
# this waiter reaches them now (and removes their container), not once they have finished.
housed() {
  "$@" &
  local pid=$! rc
  trap 'kill -TERM "$pid" 2>/dev/null' TERM INT HUP
  wait "$pid"; rc=$?
  while kill -0 "$pid" 2>/dev/null; do wait "$pid"; rc=$?; done
  trap - TERM INT HUP
  return "$rc"
}
# Housed: establish and verify the container before anything is marked or published, so a
# refusal here consumes nothing (and is retried at a later dispatch, like an unready entry).
staging=""
if [[ $housing == podman ]]; then
  stage=housing
  [[ -e $mark && ! -f $mark/resumable ]] \
    && finish "REFUSED: $recipe at $ready already ran on this machine ($mark); nothing was run" 5
  staging=$state/housing/$recipe-$ready
  python3 -I "$runner_dir/bench/podman/housing.py" prepare --repo "$PWD" --recipe "$recipe" \
      --pin "$ready" --runner "$runner_dir" --runner-commit "$runner_commit" --staging "$staging" \
    || finish "REFUSED: the podman housing could not be established (above); nothing was run" 5
fi
stage=already-ran
resuming=0
if ! mkdir "$mark" 2>/dev/null; then
  if ((cooperative)) && [[ -f $mark/resumable ]]; then
    resuming=1
  else
    finish "REFUSED: $recipe at $ready already ran on this machine ($mark); nothing was run" 5
  fi
fi

# ---- receipts ----
attempt=""
started_at=""
legacy_dir=""
if ((resuming)); then
  [[ -f $mark/receipt ]] || finish "REFUSED: missing original attempt receipt; recover publication" 5
  read -r attempt started_at < "$mark/receipt"
  export WORKSTATION_ATTEMPT=$attempt WORKSTATION_RECEIPT_SH=$receipt_sh
elif [[ $receipts == evidence ]]; then
  if out=$(timeout 120 bash "$receipt_sh" start "$recipe" "$ready" "$branch" "$log" "${args[@]}" 2>&1); then
    read -r attempt started_at <<<"$(tail -1 <<<"$out")"
    printf '%s %s\n' "$attempt" "$started_at" > "$mark/receipt"
    say "receipt: published receipts/$attempt/started.json"
    export WORKSTATION_ATTEMPT=$attempt WORKSTATION_RECEIPT_SH=$receipt_sh
  else
    say "receipt: the started receipt was not published (the run goes on, without receipts): $out"
    export WORKSTATION_NO_RECEIPTS=1
  fi
  if [[ -n $attempt && -z $channel ]]; then
    # An older pin's submit.sh still posts its notice on the issue its own queue copy named:
    # capture that post instead, with a stand-in for gh that passes everything else through.
    legacy_dir=$(mktemp -d)
    real_gh=$(command -v "${GH:-gh}" 2>/dev/null || echo gh)
    {
      echo '#!/usr/bin/env bash'
      echo '# captures issue-comment reads and posts by an older submit.sh; passes the rest to gh'
      printf 'dir=%q\nreal=%q\n' "$legacy_dir" "$real_gh"
      cat <<'SHIM'
if [[ $1 == api && " $* " =~ \ repos/[^/\ ]+/[^/\ ]+/issues/[0-9]+/comments ]]; then
  for a in "$@"; do
    case $a in
      body=@*) n=$(find "$dir" -name 'notice-*' | wc -l); cp "${a#body=@}" "$dir/notice-$n.md"
               echo "captured, not posted: $dir/notice-$n.md"; exit 0 ;;
      body=*)  n=$(find "$dir" -name 'notice-*' | wc -l); printf '%s\n' "${a#body=}" > "$dir/notice-$n.md"
               echo "captured, not posted: $dir/notice-$n.md"; exit 0 ;;
    esac
  done
  exit 0  # a read of the retired issue: nothing was posted there, so nothing is found
fi
exec "$real" "$@"
SHIM
    } > "$legacy_dir/gh"
    chmod +x "$legacy_dir/gh"
    export GH=$legacy_dir/gh
  fi
fi
# After the run: the attempt's evidence.json, where `just submit` (an older pin's) published
# none, from the notice the stand-in captured, checked against the bundle's digest on origin
link_legacy_evidence() {
  [[ -n $attempt && -n $legacy_dir ]] || return 0
  timeout 60 git fetch -q origin "+refs/heads/evidence:refs/remotes/origin/evidence" 2>/dev/null || true
  git cat-file -e "refs/remotes/origin/evidence:receipts/$attempt/evidence.json" 2>/dev/null && return 0
  local f run digest commit sidecar rec
  for f in "$legacy_dir"/notice-*.md; do
    [[ -f $f ]] || continue
    run=$(sed -n 's/.*<!-- evidence: \([^ ]*\) sha256:\([0-9a-f]\{64\}\) -->.*/\1/p' "$f" | head -1)
    digest=$(sed -n 's/.*<!-- evidence: \([^ ]*\) sha256:\([0-9a-f]\{64\}\) -->.*/\2/p' "$f" | head -1)
    [[ -n $run && -n $digest ]] || continue
    sidecar=$(git show "refs/remotes/origin/evidence:$run.tar.gz.sha256" 2>/dev/null | cut -d' ' -f1)
    if [[ $sidecar != "$digest" ]]; then
      say "receipt: the captured notice names $run sha256 $digest, which origin/evidence does not hold; no evidence receipt"
      continue
    fi
    commit=$(git log -1 --format=%H refs/remotes/origin/evidence -- "$run.tar.gz")
    # only a bundle archived during this attempt (not an older one the pin's code re-announced)
    if (( $(git log -1 --format=%ct "$commit" 2>/dev/null || echo 0) + 5 < $(date -u -d "$started_at" +%s) )); then
      say "receipt: the captured notice names $run, archived before this attempt started; not linked"
      continue
    fi
    rec=$(mktemp)
    bash "$receipt_sh" json schema:int=1 event=evidence attempt="$attempt" run="$run" \
      bundle="$run.tar.gz" evidence_commit="$commit" sha256="$digest" \
      size:int="$(git cat-file -s "refs/remotes/origin/evidence:$run.tar.gz" 2>/dev/null)" \
      outcome="$(sed -n 's/^- \*\*Outcome:\*\* //p' "$f" | head -1)" head="$ready" repo="$repo" ${lane:+lane=$lane} \
      linked_from=captured-notice > "$rec"
    timeout 120 bash "$receipt_sh" publish "$attempt" evidence "$rec" 2>&1 | sed 's/^/  /'
    rm -f "$rec"
    return 0
  done
}
end_receipt() {  # <exit status>
  # An exact local boundary, not a guessed outcome file from another recipe.
  printf '%s %s\n' "${started:-}" "$1" > "$mark/observer-stage"
  [[ -n $attempt ]] || return 0
  link_legacy_evidence
  # a child ended by a signal (128+n) that this waiter forwarded or observed is interrupted, not failed
  local outcome=""
  (( $1 > 128 && $1 <= 159 )) && outcome=interrupted
  RECEIPT_OUTCOME=$outcome timeout 120 bash "$receipt_sh" end "$attempt" "$recipe" "$ready" "$1" "$started_at" "$log" 2>&1 \
    | sed 's/^/  /'
  [[ ${PIPESTATUS[0]} == 0 ]] || say "receipt: the ended receipt was not published"
}

overrun_text() {  # <limit seconds> <stage>
  local elapsed=$1
  printf -- '---\nkind: workstation-overrun\nby: workstation\noperation: just submit %s\n---\n' "$recipe"
  printf '**Observed:** `%s` at `%s` (%s, branch `%s`) started %s and had not ended %s seconds later; the threshold is %s x its declared upper estimate of %s seconds. Run identity: %s at %s, active invocation started %s. Stage at the threshold: %s.\n' \
    "$recipe" "$ready" "${repo:-this repository}" "$branch" "$started" "$elapsed" "$factor" "$expect_secs" "$recipe" "$ready" "$started" "$2"
  printf '**Expected:** the run ends and `just submit` archives its bundle on the evidence branch within the estimate.\n'
  printf '**Impact:** the workstation machine lock stays held, so every later queue entry of every repository served waits; downstream readback of this exact pin waits too. Nothing was killed, restarted, released, retagged or marked failed: this is an observation, not a scientific verdict.\n'
  printf '**Next safe diagnostic:** owner-only, on the workstation: read the waiter log for this run and the process tree under the runner; identify whether execution, finalisation or publication is pending; preserve the run and confirm the bundle on the evidence branch. Repository side: wait for or read back the exact-pin evidence; do not dispatch, retag or rerun.\n'
  printf '**Uncertain:** whether the run is stalled or only slow; the estimate is a declaration, not a measurement. Clears on exact-pin evidence for %s at %s or a recorded disposition.\n' "$recipe" "$ready"
}
overrun_report() {  # <limit seconds>
  local stage incident hex crossing tools rc retry elapsed observed_start observed_status
  stage="execution or finalisation unresolved; no exact stage receipt observed"
  if [[ -f $mark/observer-stage ]] && read -r observed_start observed_status < "$mark/observer-stage" \
     && [[ $observed_start == "$started" && $observed_status =~ ^-?[0-9]+$ ]]; then
    stage="benchmark wrapper returned exit $observed_status; receipt publication or finalisation pending (not a scientific verdict)"
  fi
  say "OVERDUE: $recipe at $ready has run $(( $1 / 60 )) min, $factor x its upper estimate; $stage. Observation only: nothing is stopped."
  crossing=$(date -u -d "@$(( start_epoch + $1 ))" +%Y-%m-%dT%H%M%SZ)
  hex=$(printf 'workstation-overrun|%s|%s|%s|%s|%s' "${repo:-$name}" "$recipe" "$ready" "$started" "$factor:$expect_secs" \
    | sha256sum | cut -c1-12)
  incident=$crossing-$hex.md
  elapsed=$(( $(date +%s) - start_epoch ))
  mkdir -p "$state/incidents" && overrun_text "$elapsed" "$stage" > "$state/incidents/$incident" \
    || { say "OVERDUE report could not be written locally"; return 0; }
  # the guarded incident record, from origin's default branch (never the checked-out pin's copy)
  say "OVERDUE incident pending; remote visibility unknown until publication succeeds"
  tools=$(mktemp -d)
  trap '[[ -z ${tools:-} ]] || rm -rf "$tools"' EXIT
  local def; def=$(git symbolic-ref --quiet --short refs/remotes/origin/HEAD 2>/dev/null || echo origin/master)
  if mkdir -p "$tools/frontier/tools" \
     && git show "$def:frontier/tools/swarm.py" > "$tools/frontier/tools/swarm.py" 2>/dev/null; then
    for retry in 1 2 3; do
      GIT_DIR=$(git rev-parse --absolute-git-dir) timeout 120 python3 -I \
        "$tools/frontier/tools/swarm.py" incidents record "$state/incidents/$incident" 2>&1 | sed 's/^/  /'
      rc=${PIPESTATUS[0]}
      ((rc == 0)) && { say "OVERDUE incident inscribed: swarm/incidents $incident"; rm -rf "$tools"; return 0; }
      (( retry < 3 )) && sleep $(( retry * ${AWAIT_SUBMIT_RETRY_SECS:-20} ))
    done
    say "OVERDUE incident NOT inscribed (kept at $state/incidents/$incident); remote visibility unknown"
    say "Retry the preserved report through swarm.py incidents record when publication is available"
  else
    say "OVERDUE: no frontier/tools/swarm.py on $def, so no incident record; remote visibility unknown"
    say "Retry the preserved report through swarm.py incidents record when publication is available"
  fi
  rm -rf "$tools"

}
overrun_watch() {  # <limit seconds>: sleep to the threshold, report once if the run is still on
  local until=$(( start_epoch + $1 )) poll=${AWAIT_SUBMIT_WATCH_POLL:-30} now
  [[ $poll =~ ^[1-9][0-9]*$ ]] || poll=30
  while :; do
    kill -0 "$waiter_pid" 2>/dev/null || return 0
    now=$(date +%s)
    (( now >= until )) && break
    sleep $(( until - now < poll ? until - now : poll ))
  done
  overrun_report "$1"
}

# The observer covers only this active invocation; cooperative yields stop it. A cooperative
# invocation uses its registered batch_seconds (not wall time spent waiting between batches).
start_overrun_watch() {
  local limit
  if ((cooperative)); then
    expect_secs=$(git show "$ready:$plan" | python3 -I -c '
import json, sys
try:
    n = json.load(sys.stdin).get("batch_seconds")
    print(n if type(n) is int and 0 < n <= 2147483647 else "malformed")
except (ValueError, TypeError):
    print("malformed")')
  fi
  [[ $expect_secs =~ ^[1-9][0-9]*$ ]] || {
    say "duration estimate ${expect_secs:-missing}: no overrun observer; duration unknown"
    return 0
  }
  command -v setsid >/dev/null || { say "overrun observer unavailable: setsid missing"; return 0; }
  factor=${WORKSTATION_OVERRUN_FACTOR:-2}
  [[ $factor =~ ^[1-9][0-9]*$ && ${#factor} -le 6 ]] || factor=2
  started=$(date -u +%Y-%m-%dT%H:%M:%SZ)
  start_epoch=$(date -u -d "$started" +%s)
  waiter_pid=$$
  limit=$((factor * expect_secs))
  watcher_script=$(mktemp /tmp/workstation-overrun.XXXXXX.sh) || return 0
  {
    echo 'set -uo pipefail'
    declare -p recipe ready branch repo name state mark log started start_epoch expect_secs factor waiter_pid
    declare -f say overrun_text overrun_report overrun_watch
    printf 'overrun_watch %q\n' "$limit"
  } > "$watcher_script"
  # setsid isolates only the observer's helper tree. Neither the machine lock nor the
  # waiter's console pipe survives in it. EXIT cleanup joins it before releasing the lock.
  ( [[ ${WORKSTATION_LOCK_FD:-} =~ ^[0-9]+$ ]] && eval "exec ${WORKSTATION_LOCK_FD}>&-"
    exec 9>&-
    exec setsid bash "$watcher_script" ) </dev/null >>"$log" 2>&1 &
  watcher=$!
  say "expected active invocation at most $expect_secs s; observational overrun at $limit s"
}
start_overrun_watch

check_status_unchanged() {
  local before=$1 after
  after=$(git status --porcelain)
  if [[ "$after" != "$before" ]]; then
    if [[ -n ${lane:-} ]]; then
      # the exploratory lane resets the checkout after the run: a file left behind is discarded
      say "note: recipe $recipe changed git status; the exploratory reset discards it"
      diff -u <(printf '%s\n' "$before") <(printf '%s\n' "$after") | sed 's/^/  /' || true
      return 0
    fi
    say "DIRTY: recipe $recipe changed git status (checkout left dirty)"
    diff -u <(printf '%s\n' "$before") <(printf '%s\n' "$after") | sed 's/^/  /' || true
    git status --short | sed 's/^/  /'
    return 1
  fi
  return 0
}

if ((cooperative)); then
  [[ -n $attempt && $receipts == evidence ]] || finish "REFUSED: cooperative execution needs durable start receipt" 5
  ((${#args[@]} == 0)) || finish "REFUSED: cooperative arguments belong in the immutable plan" 5
  status_before=""
  [[ $housing == native ]] && status_before=$(git status --porcelain)
  if [[ $housing == podman ]]; then
    # the trusted driver, in the exact-pin clone's read-only working tree (data only)
    housed env -C "$staging/src" WORKSTATION_HOUSING_STAGING="$staging" \
      python3 "$runner_dir/bench/cooperative.py" "$plan" "$mark/batches" "$ready"
  else
    python3 bench/cooperative.py "$plan" "$mark/batches" "$ready"
  fi
  rc=$?
  dirty=0
  if [[ $housing == native ]] && ! check_status_unchanged "$status_before"; then
    dirty=1
    ((rc == 0 || rc == 75)) && rc=1
  fi
  if ((dirty == 0 && rc == 75)) && [[ -f $mark/resumable ]]; then
    finish "YIELDED: complete archived balanced batch; same exact attempt resumes" 75
  fi
  end_receipt "$rc"
  [[ -z $staging ]] || python3 -I "$runner_dir/bench/podman/housing.py" cleanup --staging "$staging"
  if ((dirty)); then
    finish "RUN FAILED: recipe $recipe changed git status (checkout left dirty)" 1
  fi
  finish "cooperative demonstration ended with $rc" "$rc"
fi

if [[ $housing == podman ]]; then
  # The recipe in the container; its one bundle collected from the target mount, given
  # housing.json, and archived by the trusted submit.sh (as `just submit` would at the pin).
  say "running housed: just $recipe${args[*]:+ ${args[*]}}"
  before=$(mktemp); ls "$staging"/target/*/*.tar.gz > "$before" 2>/dev/null
  housed python3 -I "$runner_dir/bench/podman/housing.py" run --staging "$staging" \
    --env SUBMIT_BUNDLES=/out/submit-bundles -- just "$recipe" "${args[@]}"
  status=$?
  submitted=0
  if bundle=$(python3 -I "$runner_dir/bench/podman/housing.py" collect --staging "$staging" --before "$before"); then
    if WORKSTATION_RECEIPT_SH=${receipt_sh:-} bash "$runner_dir/bench/submit.sh" "$bundle"; then
      submitted=1
    else
      say "not fully submitted (the bundle is kept; it may already be archived). Retry with: ${attempt:+WORKSTATION_ATTEMPT=$attempt }just submit-bundle $bundle"
      ((status)) || status=1
    fi
  else
    say "the housed recipe's bundle could not be collected (above); nothing was submitted; $staging is kept"
    ((status)) || status=1
  fi
  rm -f "$before"
  end_receipt "$status"
  ((submitted == 0)) || python3 -I "$runner_dir/bench/podman/housing.py" cleanup --staging "$staging"
  ((status == 0)) && finish "RUN DONE: housed just $recipe exited 0" 0
  finish "RUN FAILED: housed just $recipe exited $status" 1
fi

say "running: just submit $recipe${args[*]:+ ${args[*]}}"
started=${started:-$(date -u +%Y-%m-%dT%H:%M:%SZ)}
notice "**Started:** \`just submit $recipe\` at \`$ready\` ($branch), $started, on $(lscpu 2>/dev/null | sed -n 's/^Model name: *//p' | head -1)."
status_before=$(git status --porcelain)
if housed just submit "$recipe" "${args[@]}"; then
  rc=0
else
  rc=$?
fi
dirty=0
if ! check_status_unchanged "$status_before"; then
  dirty=1
  ((rc == 0)) && rc=1
fi
if ((rc == 0)); then
  end_receipt 0
  finish "RUN DONE: just submit $recipe exited 0" 0
else
  end_receipt "$rc"
  notice "**Failed:** \`just submit $recipe\` at \`$ready\` exited $rc, started $started, ended $(date -u +%Y-%m-%dT%H:%M:%SZ). The waiter's log on the workstation: \`$log\`."
  if ((dirty)); then
    finish "RUN FAILED: recipe $recipe changed git status (checkout left dirty)" 1
  fi
  finish "RUN FAILED: just submit $recipe exited $rc" 1
fi

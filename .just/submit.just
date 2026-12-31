# The shared workstation's submission recipes, from lmmx/mibz2's .just/submit.just (the scripts in
# bench/ are its copies, byte for byte). `just submit <recipe>` runs the recipe under the machine
# lock and archives the one bundle it makes on this repository's `evidence` branch. The queue
# runner itself is mibz2's; this repository only supplies a queue file, a waiter and recipes.

# run a workstation recipe, then submit the bundle it made as evidence
submit recipe *args:
    #!/usr/bin/env bash
    set -uo pipefail
    if ! { [[ ${WORKSTATION_LOCK_FD:-} =~ ^[0-9]+$ ]] && flock -n "$WORKSTATION_LOCK_FD" 2>/dev/null; }; then
      lock=${XDG_STATE_HOME:-}; [[ $lock == /* ]] || lock=$HOME/.local/state
      lock=$lock/workstation/queue.lock
      mkdir -p "${lock%/*}" && exec 9>>"$lock" || { echo "submit: could not open the machine lock $lock (nothing was run)"; exit 1; }
      flock -n 9 || { echo "submit: another workstation run holds the machine lock $lock ($(cat "$lock" 2>/dev/null)); nothing was run"; exit 1; }
      echo "pid $$, just submit {{ recipe }}, since $(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$lock"
    fi
    export SUBMIT_BUNDLES
    SUBMIT_BUNDLES=$(mktemp) || { echo "submit: could not make a temporary file (nothing was run)"; exit 1; }
    {{ just_executable() }} {{ recipe }} {{ args }}
    status=$?
    made=$(sort -u "$SUBMIT_BUNDLES" | grep . || true)
    rm -f "$SUBMIT_BUNDLES"
    [ "$(echo "$made" | grep -c .)" = 1 ] || { echo "submit: {{ recipe }} made $(echo "$made" | grep -c .) bundles, not one; submit one with: just submit-bundle <tarball>"; exit 1; }
    bash bench/submit.sh "$made" || { echo "submit: not fully submitted (the bundle is kept). Retry with: ${WORKSTATION_ATTEMPT:+WORKSTATION_ATTEMPT=$WORKSTATION_ATTEMPT }just submit-bundle $made"; exit 1; }
    exit $status

# submit a bundle already made (a retry: nothing is run again)
submit-bundle tarball:
    bash bench/submit.sh {{ tarball }}

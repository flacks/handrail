#!/usr/bin/env bash
# Drive the recorder prompts without touching a camera.
set -euo pipefail
umask 077
recorder=$(dirname "$0")/handrail-record-hands.sh
runtime=$(mktemp -d)
trap 'rm -rf -- "$runtime"' EXIT
export XDG_RUNTIME_DIR="$runtime"
export PATH="$runtime:$PATH"
cat >"$runtime/handrail-skeleton" <<'MOCK'
#!/usr/bin/env bash
set -eu
[[ "$1" == --record && ! -e "$2" ]]
echo capture >> "$XDG_RUNTIME_DIR/calls"
wc -l < "$XDG_RUNTIME_DIR/calls" > "$2"
exit "${FAIL:-0}"
MOCK
chmod +x "$runtime/handrail-skeleton"
run_trial() {
    bash "$recorder" "$@" >"$runtime/output"
}

# Retry the first take, accept both, and keep the unaffected side on a retake.
printf '%s\n' '' r '' '' '' '' | run_trial
dir="$runtime/handrail-hands"
[[ $(<"$dir/left.ir") == 2 && $(<"$dir/right.ir") == 3 ]]
[[ $(stat -c %a "$dir/left.ir") == 600 ]]
printf '\n\n' | run_trial right
[[ $(<"$dir/left.ir") == 2 && $(<"$dir/right.ir") == 4 ]]

# A failed capture, quit at review, or closed terminal cannot replace a good file.
if printf '\n' | FAIL=1 run_trial left; then exit 1; fi
printf '\nq\n' | run_trial left
if printf '\n' | run_trial left; then exit 1; fi
[[ $(<"$dir/left.ir") == 2 && $(<"$dir/right.ir") == 4 ]]
[[ -z $(find "$dir" -name '.take-*' -print -quit) ]]
printf 's\ns\n' | run_trial
[[ $(<"$dir/left.ir") == 2 && $(<"$dir/right.ir") == 4 ]]
if run_trial sideways </dev/null 2>"$runtime/error"; then exit 1; fi
exec 8<"$dir"
flock -n 8
if printf '\n\n' | run_trial left 2>"$runtime/error"; then exit 1; fi
grep -q 'Another hand trial' "$runtime/error"
printf 'Recording and replacement checks passed.\n'

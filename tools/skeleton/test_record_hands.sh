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
echo "${3:-pinch}" >> "$XDG_RUNTIME_DIR/calls"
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
[[ $(grep -cx pinch "$runtime/calls") == 4 ]]

# Keep curl trials separate from pinch trials and any older unlabeled take.
echo original >"$dir/curl.ir"
printf '\n\n\n\n' | run_trial curl
[[ $(<"$dir/curl-left.ir") == 5 && $(<"$dir/curl-right.ir") == 6 ]]
[[ $(stat -c %a "$dir/curl-left.ir") == 600 && $(stat -c %a "$dir/curl-right.ir") == 600 ]]
grep -q 'thumb and index apart' "$runtime/output"
grep -q '5 cm to your left' "$runtime/output"
grep -q '5 cm to your right' "$runtime/output"
if grep -qi pinch "$runtime/output"; then exit 1; fi
printf '\nq\n' | run_trial curl right
[[ $(<"$dir/curl-right.ir") == 6 ]]
printf '\nr\n\n\n' | run_trial curl left
[[ $(<"$dir/curl-left.ir") == 9 && $(<"$dir/curl-right.ir") == 6 ]]
printf '\n\n' | run_trial curl right
[[ $(<"$dir/curl-left.ir") == 9 && $(<"$dir/curl-right.ir") == 10 ]]
printf 's\n\n\n' | run_trial curl
[[ $(<"$dir/curl-left.ir") == 9 && $(<"$dir/curl-right.ir") == 11 ]]
[[ $(<"$dir/curl.ir") == original && $(grep -cx -- --curl "$runtime/calls") == 7 ]]
[[ $(<"$dir/left.ir") == 2 && $(<"$dir/right.ir") == 4 ]]

# The same hand is used throughout the sleeve comparison, with one file per cuff.
printf '\n\n\n\n' | run_trial sleeves
[[ $(<"$dir/sleeves-bare.ir") == 12 && ! -e "$dir/sleeves-normal.ir" && $(<"$dir/sleeves-loose.ir") == 13 ]]
grep -q 'same hand' "$runtime/output"
grep -q 'BARE' "$runtime/output"
grep -q 'LOOSE' "$runtime/output"
grep -q 'palm' "$runtime/output"
printf '\n\n' | run_trial sleeves normal
grep -q 'FITTED' "$runtime/output"
printf '\nr\n\n\n' | run_trial sleeves loose
printf 's\n\nq\n' | run_trial sleeves
[[ $(<"$dir/sleeves-bare.ir") == 12 && $(<"$dir/sleeves-normal.ir") == 14 && $(<"$dir/sleeves-loose.ir") == 16 ]]
[[ $(stat -c %a "$dir/sleeves-loose.ir") == 600 ]]
[[ $(grep -cx -- --sleeves "$runtime/calls") == 6 ]]
if run_trial sleeves left </dev/null 2>"$runtime/error"; then exit 1; fi
if run_trial sleeves bare normal </dev/null 2>"$runtime/error"; then exit 1; fi

# A failed capture, quit at review, or closed terminal cannot replace a good file.
if printf '\n' | FAIL=1 run_trial left; then exit 1; fi
printf '\nq\n' | run_trial left
if printf '\n' | run_trial left; then exit 1; fi
[[ $(<"$dir/left.ir") == 2 && $(<"$dir/right.ir") == 4 ]]
[[ -z $(find "$dir" -name '.take-*' -print -quit) ]]
printf 's\ns\n' | run_trial
[[ $(<"$dir/left.ir") == 2 && $(<"$dir/right.ir") == 4 ]]
[[ $(<"$dir/curl-left.ir") == 9 && $(<"$dir/curl-right.ir") == 11 ]]
if run_trial sideways </dev/null 2>"$runtime/error"; then exit 1; fi
if run_trial curl sideways </dev/null 2>"$runtime/error"; then exit 1; fi
if run_trial curl left right </dev/null 2>"$runtime/error"; then exit 1; fi
exec 8<"$dir"
flock -n 8
if printf '\n\n' | run_trial left 2>"$runtime/error"; then exit 1; fi
grep -q 'Another hand trial' "$runtime/error"
printf 'Recording and replacement checks passed.\n'

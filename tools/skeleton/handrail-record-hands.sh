#!/usr/bin/env bash
# Collect labeled stereo trials. Publish only a completed, accepted take.
set -euo pipefail
umask 077

usage() {
    echo "Usage: handrail-record-hands [curl] [left|right|both]" >&2
    echo "       handrail-record-hands sleeves [bare|normal|loose]" >&2
    exit 2
}

prefix=
options=()
if [[ ${1:-} == sleeves ]]; then
    prefix=sleeves-
    options=(--sleeves)
    shift
    case "${1:-}" in
        bare | normal | loose) labels=("$1") ;;
        '') labels=(bare loose) ;;
        *) usage ;;
    esac
else
    if [[ ${1:-} == curl ]]; then
        prefix=curl-
        options=(--curl)
        shift
    fi
    case "${1:-both}" in
        left | right) labels=("$1") ;;
        both) labels=(left right) ;;
        *) usage ;;
    esac
fi
if (($# > 1)); then usage; fi

dir="${XDG_RUNTIME_DIR:?Run from your desktop session}/handrail-hands"
mkdir -p "$dir"
exec 9<"$dir"
flock -n 9 || {
    echo "Another hand trial is running." >&2; exit 1
}
stage=$(mktemp -d "$dir/.take-XXXXXXXX")
cleanup() {
    rm -f -- "$stage/next.ir"
    rmdir "$stage"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

echo "Handrail · Leap only · Close the sandbox before recording."
echo "Use one hand at a time, palm down, 20–30 cm above the centre of the Leap."
if [[ $prefix == curl- ]]; then
    echo "Each take saves 44 seconds of both infrared views and surroundings locally (~350 MiB)."
    echo "Keep thumb and index apart. Relax the other three fingers as you move sideways."
    echo "Curl them there, keep them curled on the way back to centre, then spread."
else
    echo "Each take saves 32 seconds of both infrared views and surroundings locally (~255 MiB)."
    echo "Follow the prompts. Pinch thumb and index, keeping the other fingers extended."
    if [[ $prefix == sleeves- ]]; then
        echo "Use the same hand, height and position for each take. Keep the other hand away."
        echo "At SWEEP, move your open palm slowly 5 cm left, then 5 cm right of centre."
    else
        echo "Use the same position and height for both hands."
    fi
fi
echo "Ctrl+C cancels the current take."
for label in "${labels[@]}"; do
    trial="$prefix$label"
    file="$dir/$trial.ir"
    while true; do
        case "$label" in
            bare) printf '\n=== BARE WRIST · Roll the sleeve well above your wrist ===\n' ;;
            normal) printf '\n=== FITTED CUFF · Wear a cuff that stays close to your wrist ===\n' ;;
            loose) printf '\n=== LOOSE SLEEVE · Wear it as usual, even if the cuff reaches your palm ===\n' ;;
            left | right) printf '\n=== %s HAND ONLY ===\n' "${label^^}" ;;
        esac
        if [[ $prefix == curl- ]]; then
            echo "At RELAX, move your palm 5 cm to your $label, away from centre."
        fi
        action=save
        if [[ -f "$file" ]]; then
            echo "An accepted $trial take exists. It stays until you accept a replacement."
            action=replace
        fi
        read -r -p "Hands away. Enter to record, S to skip, Q to quit. " answer
        case "${answer,,}" in
            s) break ;;
            q) exit 0 ;;
            '') ;;
            *) continue ;;
        esac
        handrail-skeleton --record "$stage/next.ir" "${options[@]}"
        [[ -s "$stage/next.ir" ]] || {
            echo "Empty recording." >&2; exit 1
        }
        while true; do
            read -r -p "Enter to $action $trial.ir, R to retry, Q to discard and quit. " answer
            case "${answer,,}" in
                '')
                    mv -T -- "$stage/next.ir" "$file"
                    echo "Saved $file"; break 2
                    ;;
                r)
                    rm -- "$stage/next.ir"; break
                    ;;
                q) exit 0 ;;
            esac
        done
    done
done
echo "Finished. Recordings are in $dir."

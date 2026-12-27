"""Run one offline stereo trial through the Linux skeleton preview."""

import argparse
import json
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

# Matches session.rs. Each row interleaves left and right eye bytes.
HEADER = b"handrail-1 f182:0003 640x240 IR8x2 ms+sequence le64\n"
META = struct.Struct("<QQ")
ROW = 640 * 2
SIZE = 240 * ROW
ASSETS = (
    "mercury.py",
    "grayscale_detection_160x160.onnx",
    "grayscale_keypoint_jan18.onnx",
)


def reflect_lens(cal):
    def reflect(eye):
        x, y = eye["offset"]
        p, q = eye["tangential"]
        i, j, k = eye["rotation"]
        return {
            **eye,
            "offset": [-x, y],
            "tangential": [p, -q],
            "rotation": [i, -j, -k],
        }

    return {**cal, "left": reflect(cal["right"]), "right": reflect(cal["left"])}


def stream(source, sink, mirror=False, blank_ms=None):
    if blank_ms is not None and blank_ms < 0:
        raise ValueError("--blank-ms must be nonnegative")
    if source.read(len(HEADER)) != HEADER:
        raise ValueError("expected a Handrail stereo recording")
    sink.write(HEADER)
    previous = blanked = None
    while meta := source.read(META.size):
        frame = source.read(SIZE)
        if len(meta) != META.size or len(frame) != SIZE:
            raise ValueError("incomplete stereo frame")
        ms, _ = META.unpack(meta)
        if previous is not None and ms < previous:
            raise ValueError("recording timestamps moved backwards")
        previous = ms
        if blank_ms is not None and blanked is None and ms >= blank_ms:
            frame = bytes(SIZE)
            blanked = ms
        elif mirror:
            # Reversing each byte row mirrors X and swaps the two eyes.
            frame = b"".join(frame[i : i + ROW][::-1] for i in range(0, SIZE, ROW))
        sink.write(meta)
        sink.write(frame)
    if previous is None:
        raise ValueError("empty recording")
    if blank_ms is not None and blanked is None:
        raise ValueError(f"--blank-ms exceeds final timestamp {previous} ms")
    return blanked


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("recording", type=Path, help="existing .ir recording")
    parser.add_argument(
        "--lab", type=Path, required=True, help="calibrated lab directory"
    )
    parser.add_argument(
        "--preview", type=Path, help="preview executable (default LAB/preview)"
    )
    parser.add_argument(
        "--mirror", action="store_true", help="reflect stereo and calibration"
    )
    parser.add_argument(
        "--blank-ms", type=int, help="zero one frame at or after this timestamp"
    )
    args = parser.parse_args(argv)
    if not args.recording.is_file():
        parser.error("recording must be a regular file")
    preview = args.preview or args.lab / "preview"
    try:
        with tempfile.TemporaryDirectory(prefix="handrail-replay-") as tmp:
            lab = Path(tmp)
            for name in ASSETS:
                (lab / name).symlink_to((args.lab / name).resolve(strict=True))
            lens = args.lab / "lens.json"
            if args.mirror:
                reflected = reflect_lens(json.loads(lens.read_text()))
                (lab / "lens.json").write_text(json.dumps(reflected))
            else:
                (lab / "lens.json").symlink_to(lens.resolve(strict=True))
            cmd = [preview.resolve(), "--lab", lab, "--replay", "/dev/stdin"]
            with (
                args.recording.open("rb") as source,
                subprocess.Popen(cmd, stdin=subprocess.PIPE) as child,
            ):
                blanked = stream(source, child.stdin, args.mirror, args.blank_ms)
            if child.returncode:
                raise SystemExit(child.returncode)
            if blanked is not None:
                print(f"Blanked one stereo frame at {blanked} ms", file=sys.stderr)
    except (OSError, ValueError, KeyError, TypeError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()

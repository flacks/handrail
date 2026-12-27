import io
import json
import struct
import sys
import tempfile
import unittest
from pathlib import Path

import check_replay as replay


def frame(ms, seq, data):
    return struct.pack("<QQ", ms, seq) + data


def lens(x):
    return {
        "offset": [x, 2],
        "tangential": [3, 4],
        "rotation": [5, 6, 7],
        "focal_length": 143,
    }


class ReplayTest(unittest.TestCase):
    def test_horizontal_mirror_swaps_eyes_without_reversing_rows(self):
        row = b"AB" + b"cd" * 638 + b"EF"
        rest = b"xy" * (239 * 640)
        source = replay.HEADER + frame(31, 99, row + rest)
        result = io.BytesIO()
        replay.stream(io.BytesIO(source), result, mirror=True)
        expected = b"FE" + b"dc" * 638 + b"BA" + b"yx" * (239 * 640)
        self.assertEqual(result.getvalue(), replay.HEADER + frame(31, 99, expected))

    def test_blank_only_first_timestamp_at_or_after_request(self):
        a, b = b"x" * 307200, b"y" * 307200
        source = replay.HEADER + frame(7, 1, a) + frame(42, 9, b) + frame(42, 11, b)
        for requested in [8, 42]:
            result = io.BytesIO()
            actual = replay.stream(io.BytesIO(source), result, blank_ms=requested)
            self.assertEqual(actual, 42)
            self.assertEqual(
                result.getvalue(),
                replay.HEADER
                + frame(7, 1, a)
                + frame(42, 9, bytes(307200))
                + frame(42, 11, b),
            )

    def test_reject_malformed_stream_or_unreached_blanking_time(self):
        clip = replay.HEADER + frame(0, 1, bytes(307200))
        for data in [b"bad", replay.HEADER, clip[:-1], clip + b"x"]:
            with self.assertRaises(ValueError):
                replay.stream(io.BytesIO(data), io.BytesIO())
        backwards = clip + frame(1, 2, bytes(307200)) + frame(0, 3, bytes(307200))
        with self.assertRaises(ValueError):
            replay.stream(io.BytesIO(backwards), io.BytesIO())
        for requested in [-1, 1]:
            with self.assertRaises(ValueError):
                replay.stream(io.BytesIO(clip), io.BytesIO(), blank_ms=requested)

    def test_reflected_lenses_swap_sides_and_restore_on_second_pass(self):
        cal = {"baseline_mm": 40, "left": lens(1), "right": lens(9)}
        mirrored = replay.reflect_lens(cal)
        self.assertEqual(mirrored["left"]["offset"], [-9, 2])
        self.assertEqual(mirrored["right"]["offset"], [-1, 2])
        self.assertEqual(mirrored["left"]["rotation"], [5, -6, -7])
        self.assertEqual(mirrored["right"]["tangential"], [3, -4])
        self.assertEqual(replay.reflect_lens(mirrored), cal)

    def test_cli_passes_only_offline_args_and_keeps_inputs_unchanged(self):
        with tempfile.TemporaryDirectory() as tmp:
            lab = Path(tmp)
            for name in replay.ASSETS:
                (lab / name).touch()
            cal = json.dumps({"baseline_mm": 40, "left": lens(1), "right": lens(9)})
            (lab / "lens.json").write_text(cal)
            prefix = replay.HEADER + struct.pack("<QQ", 7, 10)
            clip = prefix + b"x" * 307200
            recording = lab / "sample take.ir"
            recording.write_bytes(clip)
            preview = lab / "preview"
            preview.write_text(f"""#!{sys.executable}
import json, pathlib, sys
assert sys.argv[1::2] == ["--lab", "--replay"] and sys.argv[-1] == "/dev/stdin"
lab = pathlib.Path(sys.argv[2])
assert (lab / 'mercury.py').is_file()
mirror = pathlib.Path(sys.argv[0]).name == "preview"
expected = [-9, 2] if mirror else [1, 2]
assert json.loads((lab / "lens.json").read_text())["left"]["offset"] == expected
payload = bytes(307200) if mirror else b"x" * 307200
assert pathlib.Path(sys.argv[-1]).read_bytes() == {prefix!r} + payload
""")
            preview.chmod(0o700)
            args = [str(recording), "--lab", tmp]
            replay.main(args + ["--mirror", "--blank-ms", "0"])
            preview = preview.rename(lab / "custom preview")
            replay.main(args + ["--preview", str(preview)])
            self.assertEqual(recording.read_bytes(), clip)
            self.assertEqual((lab / "lens.json").read_text(), cal)


if __name__ == "__main__":
    unittest.main()

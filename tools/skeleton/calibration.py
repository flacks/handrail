"""Original Leap Motion stereo calibration. Running this file runs offline tests.

Wire layout and V4L2 selectors are documented by Leap Motion at
https://github.com/leapmotion/leapuvc/blob/master/Python/leapuvc.py
"""

import fcntl
import math
import os
import stat
import struct
import time
import unittest
from pathlib import Path

DEFAULT_DEVICE = "/dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index0"
# Linux videodev2.h, _IOWR('V', 27/28, struct v4l2_control).
_GET, _SET = 0xC008561B, 0xC008561C
_SATURATION, _SHARPNESS = 0x00980902, 0x0098091B
_CONTROL = struct.Struct("=Ii")
_RECORD = struct.Struct("<8x36f4x")  # Header, 2 global + 2 × 17 eye fields, trailer.


def decode_calibration(payload):
    """Return native lens parameters at the 640×480 reference size, before rectification."""
    if len(payload) != _RECORD.size or len(set(payload)) == 1:
        raise ValueError("Missing or constant Leap calibration response")
    values = _RECORD.unpack(payload)
    if not all(map(math.isfinite, values)) or not 35 <= values[0] <= 45:
        raise ValueError("Invalid Leap calibration or implausible stereo baseline")

    def eye(v):
        if not (50 <= v[0] <= 500 and abs(v[1]) < 320 and abs(v[2]) < 240):
            raise ValueError("Implausible Leap camera intrinsics")
        return {
            "focal_length": v[0],
            "offset": v[1:3],
            "tangential": v[3:5],
            "radial": v[5:11],
            "center": v[12:14],
            "rotation": v[14:17],  # Cayley vector
        }

    return {
        "baseline_mm": values[0],
        "left": eye(values[2:19]),
        "right": eye(values[19:]),
    }


def _check_camera(fd):
    # Verify the opened device, even when its by-id symlink has changed.
    node = os.fstat(fd)
    if not stat.S_ISCHR(node.st_mode):
        raise ValueError("Expected a video device")
    number = f"{os.major(node.st_rdev)}:{os.minor(node.st_rdev)}"
    video = (Path("/sys/dev/char") / number).resolve(strict=True)
    if (
        video.parent.name != "video4linux"
        or (video / "index").read_text().strip() != "0"
    ):
        raise ValueError("Expected the Leap capture node at video index 0")
    for parent in video.parents:
        if (parent / "idVendor").exists():
            ids = tuple(
                (parent / name).read_text().strip().lower()
                for name in ("idVendor", "idProduct")
            )
            if ids == ("f182", "0003"):
                return
            break
    raise ValueError("Expected the original Leap Motion Controller f182:0003")


def _sample(control):
    def read(selector):
        control(_SHARPNESS, selector)
        time.sleep(0.004)
        return control(_SATURATION)

    original = control(_SHARPNESS)
    try:
        selectors = range(100, 256)
        data = bytes(map(read, selectors))
        result = decode_calibration(data)
        # Reverse the read order to detect lagged or unstable control responses.
        if any(read(i) != data[i - 100] for i in reversed(selectors)):
            raise ValueError("Inconsistent Leap calibration response")
        return result
    finally:
        control(_SHARPNESS, original)


def read_calibration(device=DEFAULT_DEVICE):
    """Read calibration and restore the initial sharpness selector on exit."""
    with open(device, "r+b", buffering=0) as camera:
        fd = camera.fileno()
        _check_camera(fd)

        def control(key, value=None):
            request = _GET if value is None else _SET
            packed = _CONTROL.pack(key, value or 0)
            return _CONTROL.unpack(fcntl.ioctl(fd, request, packed))[1]

        return _sample(control)


class CalibrationTests(unittest.TestCase):
    @staticmethod
    def synthetic(baseline=40.0, focal=210.0):
        # Distinct eye fields and nonzero deprecated focal slot catch offset errors.
        header = struct.pack("<8xff", baseline, 0.0)
        left = struct.pack("<17f", focal, 1, -1, 0, 0, *range(6), 91, 4, 5, 0, 0, 0)
        right = struct.pack("<17f", 212, -1, 1, 0, 0, *range(6), 92, 6, 7, 0, 0, 0.25)
        return header + left + right + bytes(4)

    def test_stereo_layout(self):
        result = decode_calibration(self.synthetic())
        self.assertEqual(result["baseline_mm"], 40)
        self.assertEqual(result["left"]["focal_length"], 210)
        self.assertEqual(result["left"]["offset"], (1, -1))
        self.assertEqual(result["left"]["radial"], tuple(range(6)))
        self.assertEqual(result["right"]["center"], (6, 7))
        self.assertEqual(result["right"]["rotation"], (0, 0, 0.25))

    def test_invalid_calibration(self):
        for payload in (
            b"",
            bytes([42]) * 156,
            self.synthetic(1),
            self.synthetic(focal=0),
            self.synthetic(focal=float("nan")),
        ):
            with self.assertRaises(ValueError):
                decode_calibration(payload)

    def test_restore_selector_on_failure(self):
        writes = []

        def control(key, value=None):
            if value is not None:
                writes.append((key, value))
            elif key == _SHARPNESS:
                return 7
            else:
                raise OSError("read failed")

        with self.assertRaises(OSError):
            _sample(control)
        self.assertEqual(writes, [(_SHARPNESS, 100), (_SHARPNESS, 7)])


if __name__ == "__main__":
    unittest.main()

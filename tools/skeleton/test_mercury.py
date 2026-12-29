import unittest

import numpy as np

import mercury as m


class ProjectionTest(unittest.TestCase):
    def test_no_frames_or_wrong_stride(self):
        for packet in (b"", bytes(640 * 240 * 2 - 1)):
            with self.assertRaises(ValueError):
                m.stereo(packet)
        left, right = m.stereo(b"\x18\x7f" * (640 * 240))
        self.assertEqual(left.shape, (240, 640))
        self.assertTrue(np.all(left == 24))
        self.assertTrue(np.all(right == 127))

    def test_subpixel_peak_and_flat_map(self):
        heat = np.zeros((21, 22, 22), dtype=np.float32)
        heat[1:, 14, 6:8] = 1
        xy, scores = m.peaks(heat)
        np.testing.assert_allclose(xy[1:], np.tile([7.0, 14.5], (20, 1)))
        self.assertEqual(scores[0], 0)

    def test_camera_grid_survives_rotation(self):
        xy = np.array([[120.0, 54.0], [507.0, 268.0]])
        for rot in range(4):
            np.testing.assert_allclose(m.turn(m.turn(xy, rot), -rot), xy, atol=0.0001)

    def test_converging_rays_and_invalid_geometry(self):
        # Ideal rectified pair with 40 mm baseline, f=300, object at 300 mm.
        eye = {
            "focal_length": 300,
            "offset": [0, 0],
            "rotation": [0, 0, 0],
            "radial": [0] * 6,
            "tangential": [0, 0],
        }
        cal = {"left": eye, "right": eye, "baseline_mm": 40.0}
        l = np.tile([340.0, 240.0], (21, 1))
        r = np.tile([300.0, 240.0], (21, 1))
        pts = m.triangulate(l, r, cal)
        np.testing.assert_allclose(pts, np.tile([0, 0, 300], (21, 1)), atol=0.0001)
        self.assertIsNone(m.triangulate(l, l, cal))
        self.assertIsNone(m.triangulate(r, l, cal))
        self.assertIsNone(m.triangulate(l, r + [0, 50], cal))

    def test_dark_frames_have_no_detections(self):
        self.assertIsNone(m.normalize(np.full((160, 160), 20, dtype=np.float32)))

    def test_weak_matches_cannot_become_3d_pinches(self):
        eye = {
            "focal_length": 300,
            "offset": [0, 0],
            "rotation": [0, 0, 0],
            "radial": [0] * 6,
            "tangential": [0, 0],
        }
        cal = {"left": eye, "right": eye, "baseline_mm": 40.0}
        quality = np.full(21, 0.5)
        left = np.column_stack([np.linspace(290, 390, 21), np.full(21, 240.0)])
        result = ((2, 0), 0.9, 0.5, quality, left, left - [40, 0])
        self.assertEqual(m.candidate_joints(result, cal).shape, (21, 3))
        from collections import Counter

        counts = Counter()
        self.assertIsNone(m.candidate_joints(result, None, counts))
        self.assertIsNone(m.candidate_joints((*result[:4], left, left), cal, counts))
        self.assertIsNone(
            m.candidate_joints((*result[:4], left - 500, left), cal, counts)
        )
        self.assertIsNone(
            m.candidate_joints((*result[:4], left, left - [18, 0]), cal, counts)
        )
        quality[4] = np.nan
        self.assertIsNone(m.candidate_joints(result, cal, counts))
        self.assertEqual(
            counts,
            {"uncalibrated": 1, "stereo": 1, "outside": 1, "span": 1, "landmarks": 1},
        )
        quality[4] = 0.001
        self.assertIsNone(m.candidate_joints(result, cal))


class PinchTest(unittest.TestCase):
    def test_secondary_weak_slot_does_not_hide_a_clear_stereo_match(self):
        self.assertEqual(m.single_slot(np.array([0.46, 0.98])), 1)
        self.assertEqual(m.single_slot(np.array([0.92, 0.55])), 0)
        self.assertIsNone(m.single_slot(np.array([0.81, 0.94])))
        self.assertIsNone(m.single_slot(np.array([0.47, 0.53])))
        self.assertIsNone(m.single_slot(np.array([0.13, 0.3])))

    def test_projected_pose_checks_both_eyes_relative_to_palm_length(self):
        left = np.zeros((21, 2))
        left[[4, 5, 8, 9]] = [[10, 90], [30, 90], [50, 90], [0, 100]]
        left[[12, 16, 20], 1] = [152, 160, 170]
        right = left.copy()
        right[8] = [65, 90]
        right[16, 1] = 132
        a = m.aperture(left, right)
        np.testing.assert_allclose(a, [0.4, 0.55, 0.2, 1.52])
        np.testing.assert_allclose(m.aperture(2 * left + 25, right * 1.5), a)
        right[9] = right[0]
        self.assertIsNone(m.aperture(left, right))

    def test_an_inconsistent_mirror_cannot_outvote_valid_depth(self):
        result = ((0, 0), 0.97, 0.54, None, None, None)
        invalid = ((0, 0), 0.97, 0.61, None, None, None)
        hypotheses = [result, invalid]
        calls = []

        def verify(proposal):
            calls.append(proposal)
            return None if proposal is invalid else "valid"

        chosen, value = m.best_pair(hypotheses, verify)
        self.assertIs(chosen, result)
        self.assertEqual(value, "valid")
        self.assertEqual(calls, [invalid, result])
        self.assertEqual(m.best_pair(hypotheses, lambda _: None), (invalid, None))
        self.assertEqual(m.best_pair([], verify), (None, None))

    def test_consistent_knuckle_order_breaks_a_mirror_ambiguity(self):
        palm = np.zeros((21, 2))
        palm[5], palm[17] = [20.0, -40.0], [-20.0, -40.0]
        reversed_view = palm * [-1, 1]
        edge = palm * [0.02, 1]
        same = ((0, 0), 0.98, 0.60, None, palm, palm)
        flipped = ((0, 0), 0.98, 0.65, None, reversed_view, reversed_view)

        def pick(left, right):
            return m.best_pair([same, flipped], lambda _: True, (left, right))[0]

        self.assertIs(pick(palm, palm), same)
        self.assertIs(pick(edge, edge), flipped)
        self.assertIs(pick(palm, edge), flipped)
        self.assertIs(pick(reversed_view, reversed_view), flipped)
        self.assertIs(pick(None, None), flipped)
        # A lone implausible mirror should trigger refitting, not a new hand.
        _, value = m.best_pair([flipped], lambda _: True, (palm, palm))
        self.assertIsNone(value)


class DeskBackgroundTest(unittest.TestCase):
    def setUp(self):
        self.scene = m.DeskBackground()
        self.empty = [np.full((160, 160), 45, dtype=np.float32) for _ in range(2)]
        self.boxes = np.array([[[0.94, -0.5, 0, 0.2], [0.85, 0.5, 0, 0.2]]] * 2)

    def prepare(self, images, tracking=False):
        return self.scene.prepare(images, lambda: iter([self.boxes]), tracking)

    def prime(self):
        for _ in range(3):
            self.assertIs(self.prepare(self.empty), self.empty)

    def test_only_repeated_conflicts_on_an_empty_desk_enable_filtering(self):
        self.prime()
        hand = [eye.copy() for eye in self.empty]
        for eye in hand:
            eye[64:96, 24:56] = 180
        for _ in range(5):
            filtered = self.prepare(hand, tracking=True)
            for eye in filtered:
                self.assertEqual(eye[80, 40], 180)
                self.assertEqual(eye[80, 120], 0)
        self.assertEqual(hand[0][80, 120], 45)
        self.assertEqual(self.empty[0][80, 40], 45)

    def test_startup_cannot_learn_a_hand_or_arm_later_on_a_miss(self):
        for case in ("bright", "moving", "tracked", "weak", "single"):
            with self.subTest(case=case):
                self.setUp()
                self.prepare(self.empty)
                frame = [eye.copy() for eye in self.empty]
                if case == "bright":
                    frame[1][80, 40] = 155
                elif case == "moving":
                    frame[0][50:90, 20:60] = 75
                elif case == "weak":
                    self.boxes[:, :, 0] = 0.6
                elif case == "single":
                    self.boxes[1, 1, 0] = 0.1
                self.prepare(frame, tracking=case == "tracked")
                self.boxes[:, :, 0] = 0.95
                for _ in range(6):
                    self.assertIs(self.prepare(self.empty), self.empty)

    def test_competing_foreground_in_raw_stereo_still_vetoes_motion(self):
        self.prime()
        pair = [eye.copy() for eye in self.empty]
        for eye in pair:
            eye[64:96, 24:56] = 190
            eye[64:96, 104:136] = 160
        self.assertIsNone(self.prepare(pair, tracking=True))
        # An out-of-frame competitor cannot be verified as background.
        self.boxes[:, 1, 1] = 1.0
        self.assertIsNone(self.prepare(pair))

    def test_reflected_pass_can_block_a_missed_competitor(self):
        self.prime()
        pair = [np.full_like(eye, 145) for eye in self.empty]
        weak = self.boxes.copy()
        weak[:, 1, 0] = 0.1
        self.assertIsNone(
            self.scene.prepare(pair, lambda: iter([weak, self.boxes]), False)
        )


class StereoDetectorTest(unittest.TestCase):
    @staticmethod
    def reflect(pair):
        result = pair[::-1].copy()
        result[:, 1] *= -1
        return result

    def setUp(self):
        # Unequal horizontal centres carry disparity. The second pass sees
        # the same palm through a different detector output channel.
        self.native = np.array(
            [
                [[0.98, 0.14, 0.20, 0.21], [0.71, -0.40, 0.10, 0.17]],
                [[0.96, -0.02, 0.22, 0.20], [0.73, -0.45, 0.11, 0.18]],
            ]
        )
        self.reflected = np.array(
            [
                [[0.18, 0.38, 0.06, 0.13], [0.95, -0.10, 0.18, 0.22]],
                [[0.21, 0.40, 0.08, 0.14], [0.97, 0.04, 0.19, 0.24]],
            ]
        )

    def test_filtered_reacquisition_uses_the_same_channel_for_either_hand(self):
        # Only the second pass sees the palm confidently in channel 1.
        self.native[:, 0, 0] = 0.67
        self.native[:, 1, 0] = 0.1
        slot, boxes, blocked = m.filtered_boxes(self.native, self.reflected, None)
        self.assertEqual(slot, 0)
        self.assertFalse(blocked)
        np.testing.assert_allclose(boxes, m.unmirror_boxes(self.reflected)[:, 0])
        slot, mirrored, blocked = m.filtered_boxes(
            self.reflected[::-1], self.native[::-1], None
        )
        self.assertFalse(blocked)
        self.assertEqual(slot, 1)
        np.testing.assert_allclose(boxes[:, 1:], self.reflect(mirrored)[:, 1:])

    def test_filtered_track_accepts_a_complete_stereo_fallback_in_either_direction(
        self,
    ):
        class Detector(m.Tracker):
            def __init__(self, native, reflected):
                self.passes = [native, reflected]

            def stereo_boxes(self, small, rot, flip):
                return self.passes[int(flip)]

        prior = ((0, 0), 0.99, 0.55, None, None, None)
        for native, reflected in (
            (None, self.reflected),
            (m.unmirror_boxes(self.reflected), None),
        ):
            slot, boxes, conflict = Detector(native, reflected).detect_pair(
                [], 0, prior, filtered=True
            )
            self.assertEqual(slot, 0)
            self.assertFalse(conflict)
            np.testing.assert_allclose(boxes, m.unmirror_boxes(self.reflected)[:, 0])
        self.assertEqual(
            Detector(None, None).detect_pair([], 0, prior, filtered=True),
            (None, None, False),
        )

    def test_filtered_track_cannot_ignore_a_competing_hand_in_either_pass(self):
        previous = ((0, 0), 0.99, 0.55, None, None, None)
        self.native[:, 1, 0] = 0.91
        self.assertTrue(m.filtered_boxes(self.native, self.reflected, previous)[2])
        self.native[:, 1, 0] = 0.12
        self.reflected[:, 0, 0] = 0.97
        self.assertTrue(m.filtered_boxes(self.native, self.reflected, previous)[2])

    def test_filtered_track_rejects_strong_disagreement_between_passes(self):
        self.native[:, 1, 0] = 0.1
        self.reflected[:, 1, 0] = 0.2
        self.reflected[:, 0, 0] = 0.90
        for slot in (0, 1):
            previous = ((0, slot), 0.99, 0.55, None, None, None)
            self.assertTrue(m.filtered_boxes(self.native, self.reflected, previous)[2])

    def test_filtered_rotated_acquisition_requires_independent_confirmation(self):
        class Detector(m.Tracker):
            def __init__(self, reflected):
                self.reflected = reflected

            def stereo_boxes(self, small, rot, flip):
                return self.reflected if flip else native

        native = self.native.copy()
        native[:, 1, 0] = 0.1
        self.assertIsNone(Detector(None).detect_pair([], 1, None, filtered=True)[0])
        self.assertEqual(
            Detector(self.reflected).detect_pair([], 1, None, filtered=True)[0], 0
        )

    def test_corresponding_native_crops_follow_reflection_and_eye_exchange(self):
        self.assertIsNone(m.choose_slot(self.native, 0, None)[0])
        slot, boxes, ambiguous = m.native_boxes(self.native, self.reflected, None)
        self.assertEqual(slot, 0)
        self.assertFalse(ambiguous)
        mirrored, other, ambiguous = m.native_boxes(
            self.reflected[::-1], self.native[::-1], None
        )
        self.assertFalse(ambiguous)
        self.assertEqual(mirrored, 1)
        np.testing.assert_allclose(boxes[:, 1:], self.reflect(other)[:, 1:])
        self.assertGreater(boxes[0, 1], boxes[1, 1])

    def tracked_pair(self):
        class Detector(m.Tracker):
            def __init__(self, boxes):
                self.boxes = iter(boxes)

            def locate(self, small, rotation):
                return next(self.boxes)

        detector = Detector([*self.native, *self.reflected])
        prior = [
            np.tile((box[1:3] + 1) * 320 - [0, 80], (21, 1))
            for box in self.native[:, 0]
        ]
        previous = ((0, 0), 0.99, 0.55, None, *prior)
        return detector.detect_pair(
            [np.array([[1, 2]]), np.array([[3, 4]])], 0, previous
        )

    def test_fresh_track_still_checks_native_competitors_and_can_fall_back(self):
        self.native[:, 1, 0] = 0.92
        self.assertTrue(self.tracked_pair()[2])
        self.native[:, 1, 0] = 0.15
        self.reflected[:, :, 0] = 0.18
        slot, boxes, ambiguous = self.tracked_pair()
        self.assertFalse(ambiguous)
        self.assertEqual(slot, 0)
        np.testing.assert_allclose(boxes, self.native[:, 0])

    def test_unmatched_strong_proposal_from_reflected_pass_blocks_motion(self):
        self.native[:, 1, 0] = 0.1
        self.reflected[:, 1, 0] = 0.2
        self.reflected[:, 0, 0] = 0.89
        self.assertTrue(self.tracked_pair()[2])

    def test_vertical_mismatch_needs_independent_confirmation_of_same_palm(self):
        self.native[:, 1, 0] = 0.78
        self.native[1, 1, 2] += 0.20
        self.assertTrue(m.native_boxes(self.native, self.reflected, None)[2])
        slot, _, ambiguous = self.tracked_pair()
        self.assertEqual(slot, 0)
        self.assertFalse(ambiguous)
        self.reflected[:, 0, 0] = 0.86
        self.assertTrue(self.tracked_pair()[2])

    def test_mirror_cannot_hide_two_hands_or_merge_unrelated_boxes(self):
        self.native[:, 1, 0] = 0.88
        self.assertTrue(m.native_boxes(self.native, self.reflected, None)[2])
        self.native[:, 1, 0] = 0.12
        self.reflected[:, 0, 0] = 0.96
        self.assertTrue(m.native_boxes(self.native, self.reflected, None)[2])
        self.reflected[:, 0, 0] = 0.12
        self.reflected[0, 1, 1] = 0.73
        self.assertTrue(m.native_boxes(self.native, self.reflected, None)[2])

    def test_no_pooling_a_miss_in_one_eye_with_the_other_detector_pass(self):
        self.native[0, :, 0] = 0.15
        self.reflected[1, :, 0] = 0.15
        self.assertIsNone(m.native_boxes(self.native, self.reflected, None)[0])


class MotionTest(unittest.TestCase):
    def test_binned_stereo_crop_interpolates_and_preserves_mirror_and_rotation(self):
        # The centre lies halfway between four pixel centres in this ramp.
        row, col = np.indices((240, 640))
        frame = (row + col).astype(np.uint8)
        # Stay inside a single monotonic portion of the ramp.
        centre = np.array([320.0, 320.0])
        reference = m.sample_crop(frame, centre, 64.0, 0, False)
        self.assertAlmostEqual(
            reference[64, 64], 320 + 0.25 - 0.5 + 120 + 0.125 - 0.5 - 256
        )
        for rot in range(4):
            for flip in (False, True):
                actual = m.sample_crop(frame, centre, 64.0, rot, flip)
                expected = np.rot90(reference, rot)
                np.testing.assert_allclose(
                    actual, expected[:, ::-1] if flip else expected
                )
        self.assertFalse(m.sample_crop(frame, [-80.0, -80.0], 32.0, 0, False).any())

    def test_previous_landmarks_follow_the_current_crop_transform(self):
        landmarks = np.tile([332.0, 210.0], (21, 1))
        for rot in range(4):
            for flip in (False, True):
                centre = m.turn(np.array([[300.0, 285.0]]), rot)[0]
                points = m.prior_input(landmarks, centre, 128.0, rot, flip)
                self.assertEqual(points.shape, (1, 42))
                self.assertEqual(points.dtype, np.float32)
                relative = points.reshape(21, 2) * 64
                if flip:
                    relative[:, 0] *= -1
                unrotated = m.turn(relative + centre, -rot) - [0, 80]
                np.testing.assert_allclose(unrotated, landmarks)
        self.assertIsNone(m.prior_input(landmarks, [570, 320], 64.0, 0, False))

    def test_stereo_crop_matches_vertical_axis_preserving_disparity(self):
        boxes = np.array([[0.95, 0.1, 0.12, 0.22], [0.9, -0.1, 0.16, 0.18]])
        for rot in range(4):
            adjusted = m.align_boxes(boxes, rot)
            depth_axis = 2 if rot % 2 else 1
            np.testing.assert_allclose(adjusted[:, depth_axis], boxes[:, depth_axis])
            np.testing.assert_allclose(
                adjusted[:, 3 - depth_axis], boxes[:, 3 - depth_axis].mean()
            )
            np.testing.assert_allclose(adjusted[:, 3], 0.20)

    def test_recovery_uses_finger_geometry_and_never_the_desired_pose(self):
        coords = np.zeros((21, 3))
        coords[17, 0] = 60
        coords[7, 2] = 75
        coords[8, 2] = 88
        self.assertTrue(m.unstable_depth(coords))
        coords[7:9, 2] -= 57
        self.assertFalse(m.unstable_depth(coords))
        # Translating the thumb away as a whole doesn't change segment lengths.
        coords[1:5, 0] += 120
        self.assertFalse(m.unstable_depth(coords))

    def test_distorted_thumb_can_trigger_refit_even_when_tips_seem_close(self):
        xyz = np.zeros((21, 3))
        xyz[17, 0] = 60
        xyz[2, 2] = 56
        self.assertTrue(m.unstable_depth(xyz))
        self.assertTrue(m.unstable_depth(2 * xyz))
        self.assertIsNone(m.refit_scale(xyz, hinted=True))
        self.assertGreater(m.refit_scale(xyz, hinted=False), 1.0)
        self.assertEqual(m.refit_scale(None, hinted=False), 0.9)
        xyz[2, 2] = 25
        self.assertIsNone(m.refit_scale(xyz, hinted=False))

    def test_a_grossly_stretched_fingertip_cannot_start_a_pinch(self):
        eye = {
            "focal_length": 300,
            "offset": [0, 0],
            "rotation": [0, 0, 0],
            "radial": [0] * 6,
            "tangential": [0, 0],
        }
        cal = {"left": eye, "right": eye, "baseline_mm": 40.0}
        left = np.column_stack([np.linspace(290, 390, 21), np.full(21, 240.0)])
        right = left - [40, 0]
        # A bad disparity on the index joint stretches its tip segment
        # to 100 mm on a 60 mm palm despite a plausible thumb-index gap.
        right[7, 0] += 10
        result = ((0, 0), 0.97, 0.80, np.full(21, 0.8), left, right)
        from collections import Counter

        reasons = Counter()
        self.assertIsNone(m.candidate_joints(result, cal, reasons))
        self.assertEqual(reasons["anatomy"], 1)

    def test_slot_continuity_cannot_jump_to_another_hand(self):
        points = np.tile([320.0, 240.0], (21, 1))
        previous = ((0, 1), 0.97, 0.6, None, points, points)
        proposals = np.array([[0.71, -0.4, 0.4, 0.16], [0.98, 0.01, 0.01, 0.15]])
        self.assertIsNone(m.choose_slot([proposals] * 2, 0, None)[0])
        self.assertEqual(m.choose_slot([proposals] * 2, 0, previous)[0], 1)
        self.assertIsNone(m.choose_slot([proposals] * 2, 1, previous)[0])
        proposals[0, 0] = 0.92
        self.assertIsNone(m.choose_slot([proposals] * 2, 0, previous)[0])
        proposals[0, 0] = 0.71
        proposals[1, 1] = 0.5
        self.assertIsNone(m.choose_slot([proposals] * 2, 0, previous)[0])

    def test_capture_gap_keeps_only_a_recent_monotonic_prior(self):
        key = object()
        self.assertIsNone(m.fresh_prior(key, None, 100))
        self.assertIsNone(m.fresh_prior(key, 80, 80))
        self.assertIsNone(m.fresh_prior(key, 81, 80))
        self.assertIs(m.fresh_prior(key, 80, 180), key)
        self.assertIsNone(m.fresh_prior(key, 80, 181))


class PalmTest(unittest.TestCase):
    def setUp(self):
        # Rectified cameras and a palm at 300 mm give one pixel per mm.
        eye = {
            "focal_length": 300,
            "offset": [0, 0],
            "rotation": [0, 0, 0],
            "radial": [0] * 6,
            "tangential": [0, 0],
        }
        self.cal = {"left": eye, "right": eye, "baseline_mm": 40.0}
        left = np.tile([340.0, 240.0], (21, 1))
        left[0, 1] += 60
        left[[5, 9, 13, 17], 0] += [-30, -10, 10, 30]
        left[[4, 8, 12, 16, 20]] += [
            [-62, 0],
            [-30, -60],
            [-10, -70],
            [10, -60],
            [30, -50],
        ]
        left[3], left[7] = [300, 240], [310, 200]
        full = ((0, 1), 0.98, 0.5, np.full(21, 0.5), left, left - [40, 0])
        self.full = full
        self.coords = m.candidate_joints(full, self.cal)
        self.track = m.Track()
        self.identity = self.track.accept(100, full, self.coords)
        # A single finger joint has no stereo depth in the next frame.
        self.result = (*full[:4], left + [5, 0], left - [35, 0])
        self.result[5][14] = self.result[4][14]
        self.assertIsNone(m.candidate_joints(self.result, self.cal))

    def weak_wrist(self):
        key, score, mean, quality, left, right = self.full
        q = quality.copy()
        q[0] = 0.06
        a, b = left + [7, -2], right + [7, -2]
        a[0], b[0] = [500, 70], [530, 250]
        return key, score, mean, q, a, b

    def test_occluded_wrist_keeps_only_measured_knuckles_for_open_aim(self):
        hidden = self.weak_wrist()
        self.assertIsNone(m.candidate_joints(hidden, self.cal))
        for t in (135, 170, 200):
            pts = self.track.knuckles(t, hidden, self.cal)
            self.assertIsNotNone(pts)
            np.testing.assert_allclose(pts, self.coords[[5, 9, 13, 17]] + [7, -2, 0])
            self.assertIsNone(self.track.prior(t + 1))
        self.assertIsNone(self.track.knuckles(201, hidden, self.cal))
        self.assertEqual(self.identity, self.track.identity)
        self.assertNotEqual(
            self.track.accept(301, self.full, self.coords), self.identity
        )

    def test_stereo_wrist_failure_still_allows_small_measured_rotation(self):
        key, score, mean, q, a, b = self.weak_wrist()
        q[0] = 0.5
        for eye in (a, b):
            origin = eye[9].copy()
            eye[:] = (eye - origin) @ np.array([[1.0, 0.08], [-0.08, 1.0]]) + origin
        b[0] = a[0]
        result = (key, score, mean, q, a, b)
        self.assertIsNone(m.candidate_joints(result, self.cal))
        actual = self.track.knuckles(133, result, self.cal)
        self.assertIsNotNone(actual)
        expected = m.triangulate(a[m.KNUCKLES], b[m.KNUCKLES], self.cal)
        np.testing.assert_allclose(actual, expected)

    def test_knuckle_fit_rejects_unverified_returns_and_incomplete_spread(self):
        for failure in (
            "no_anchor",
            "ambiguous",
            "same_time",
            "slot",
            "uncalibrated",
            "low_score",
            "weak_knuckle",
            "weak_tip",
            "bad_thumb_depth",
            "relaxed",
            "weak_anchor",
            "stretch",
            "reflection",
            "rotation",
            "far",
            "depth",
            "thumb",
            "fold",
            "edge",
            "one_eye",
        ):
            with self.subTest(failure=failure):
                track = m.Track()
                if failure != "no_anchor":
                    track.accept(100, self.full, self.coords)
                key, score, mean, q, a, b = self.weak_wrist()
                if failure == "ambiguous":
                    track.miss(ambiguous=True)
                if failure == "slot":
                    key = (0, 0)
                if failure == "low_score":
                    score = 0.7
                if failure == "weak_knuckle":
                    q[9] = 0.1
                if failure == "weak_tip":
                    q[8] = np.nan
                if failure == "weak_anchor":
                    poor = self.full[3].copy()
                    poor[0] = 0.14
                    track = m.Track()
                    track.accept(
                        100, (*self.full[:3], poor, *self.full[4:]), self.coords
                    )
                if failure == "bad_thumb_depth":
                    b[4, 0] += 20
                if failure == "relaxed":
                    a[[12, 16, 20], 1] = b[[12, 16, 20], 1] = 218
                if failure == "depth":
                    b[13, 0] = a[13, 0]
                if failure == "one_eye":
                    b[8] = b[4]
                for eye in (a, b):
                    if failure == "stretch":
                        eye[9, 1] += 18
                    if failure == "reflection":
                        eye[:, 1] = 2 * eye[9, 1] - eye[:, 1]
                    if failure == "rotation":
                        eye[[5, 9, 13, 17]] = eye[[17, 13, 9, 5]]
                    if failure == "far":
                        eye[:, 0] += 45
                    if failure == "thumb":
                        eye[8] = eye[4]
                    if failure == "fold":
                        eye[[12, 16, 20], 1] = 270
                    if failure == "edge":
                        eye[12] = eye[9]
                sample = (key, score, mean, q, a, b)
                cal = None if failure == "uncalibrated" else self.cal
                t = 100 if failure == "same_time" else 135
                self.assertIsNone(track.knuckles(t, sample, cal))

    def test_measure_only_five_palm_points_when_a_finger_disappears(self):
        points, aiming = self.track.partial(135, self.result, self.cal)
        np.testing.assert_allclose(points, self.coords[[0, 5, 9, 13, 17]] + [5, 0, 0])
        self.assertTrue(aiming)
        self.assertIsNone(self.track.prior(160))
        self.assertEqual(self.track.identity, self.identity)

    def test_only_a_recent_uncontested_track_can_supply_a_palm(self):
        def partial(ms, result=self.result):
            return self.track.partial(ms, result, self.cal)

        self.assertIsNone(partial(100))
        self.assertIsNone(partial(110, ((0, 0), *self.result[1:])))
        self.assertIsNone(partial(120, ((1, 1), *self.result[1:])))
        self.assertIsNone(self.track.partial(125, self.result, None))
        self.assertIsNotNone(partial(135))
        self.assertIsNotNone(partial(250))
        self.assertIsNone(partial(251))
        self.assertNotEqual(
            self.identity, self.track.accept(301, self.full, self.coords)
        )
        self.track.miss(ambiguous=True)
        self.assertIsNone(partial(330))

    def test_weak_conflicting_or_distant_palms_are_rejected(self):
        key, score, mean, quality, left, right = self.result

        def check(a=left, b=right, confidence=score, peaks=quality):
            result = (key, confidence, mean, peaks, a, b)
            self.assertIsNone(self.track.partial(140, result, self.cal))

        check(confidence=0.5)
        weak = quality.copy()
        weak[13] = 0.1
        check(peaks=weak)
        check(left + [42, 0], right + [42, 0])
        check(left, right + [9, 0])
        check(left, right + [0, 25])
        check(left, left)
        a, b = left.copy(), right.copy()
        for eye in (a, b):
            eye[[5, 17]] = eye[[17, 5]]
        check(a, b)
        a, b = left.copy(), right.copy()
        for eye in (a, b):
            eye[13] = eye[9]
        check(a, b)
        b = right.copy()
        b[9, 0] += 7
        check(left, b)
        # Two close palms can have different orientations despite similar centres.
        old = self.full[4]
        old[[5, 17]] = old[[17, 5]]
        check()

    def test_partial_cannot_signal_aim_without_reliable_open_fingers(self):
        key, score, mean, quality, left, right = self.result

        def stationary(eye=right, peaks=quality, other=left):
            result = (key, score, mean, peaks, other, eye)
            _, aiming = self.track.partial(140, result, self.cal)
            self.assertFalse(aiming)

        weak = quality.copy()
        weak[8] = 0.1
        stationary(peaks=weak)
        weak[8] = np.nan
        stationary(peaks=weak)
        for joint, point in ((8, right[4]), (12, [660, 0]), (4, left[4])):
            eye = right.copy()
            eye[joint] = point
            stationary(eye)
        # Stereo depth is still plausible but only one view looks open.
        for joints, height in (([8], 192), ([12, 16, 20], 218)):
            a, b = left.copy(), right.copy()
            a[joints, 1] = height
            b[joints, 1] = height + 12
            stationary(b, other=a)


class ContinuityTest(unittest.TestCase):
    def palm(self, shift=0, slot=0):
        xy = np.tile([300.0, 240.0], (21, 1))
        xy[[5, 9, 13, 17], 0] += [-21, -7, 7, 21]
        xy[0, 1] += 50
        xyz = np.column_stack([xy - [300, 240], np.full(21, 260.0)])
        xyz[:, 0] += shift
        return ((0, slot), 0.94, 0.5, None, xy + shift, xy + shift - [20, 0]), xyz

    def test_no_stale_hint_or_identity_renewal_from_missing_frames(self):
        track = m.Track()
        ident = track.accept(0, *self.palm())
        self.assertIsNotNone(track.prior(35))
        track.miss()
        self.assertIsNone(track.prior(70))
        track.miss()
        self.assertEqual(track.accept(111, *self.palm(8)), ident)
        track.miss()
        self.assertNotEqual(track.accept(312, *self.palm(8)), ident)

    def test_capture_skip_requires_a_match_and_no_competing_hand(self):
        for variant in [
            "near",
            "other",
            "far",
            "depth",
            "scale",
            "right_eye",
            "ambiguous",
            "backwards",
        ]:
            with self.subTest(variant=variant):
                track = m.Track()
                ident = track.accept(50, *self.palm())
                result, xyz = self.palm(5, int(variant == "other"))
                if variant == "far":
                    xyz[:, 0] += 65
                if variant == "depth":
                    xyz[:, 2] -= 65
                if variant == "scale":
                    xyz[5, 0] -= 40
                if variant == "right_eye":
                    result[5][:, 0] += 60
                if variant == "ambiguous":
                    track.miss(ambiguous=True)
                new = track.accept(40 if variant == "backwards" else 170, result, xyz)
                self.assertEqual(ident == new, variant == "near")

    def test_reversed_knuckle_order_breaks_either_return_after_a_miss(self):
        for first in [True, False]:
            track = m.Track()
            ident = track.accept(100, *self.palm())
            track.miss()
            if not first:
                self.assertEqual(track.accept(170, *self.palm()), ident)
            result, xyz = self.palm()
            for eye in result[4:6]:
                eye[:, 0] = 2 * eye[0, 0] - eye[:, 0]
            xyz[:, 0] *= -1
            self.assertNotEqual(track.accept(205, result, xyz), ident)

    def test_both_returns_must_match_the_original_palm(self):
        for interrupt in (True, False):
            track = m.Track()
            ident = track.accept(130, *self.palm())
            track.miss()
            self.assertEqual(track.accept(204, *self.palm(8)), ident)
            if interrupt:
                track.miss()
            self.assertNotEqual(track.accept(241, *self.palm(34)), ident)
        track = m.Track()
        ident = track.accept(130, *self.palm())
        track.miss()
        self.assertEqual(track.accept(204, *self.palm(8)), ident)
        self.assertNotEqual(track.accept(241, *self.palm(55)), ident)

    def test_two_hands_block_rotated_reacquisition(self):
        class Detector(m.Tracker):
            def __init__(self):
                self.background = m.DeskBackground()

            def locate(self, small, rotation):
                if rotation == 2:
                    return np.array([[0.91, 0, 0, 0.2], [0.89, 0.3, 0, 0.2]])
                return None

        detector = Detector()
        image = np.arange(240 * 640, dtype=np.uint8).reshape(240, 640)
        self.assertEqual(
            detector.estimate([image, image], range(4), None), (None, None)
        )
        self.assertTrue(detector.ambiguous)

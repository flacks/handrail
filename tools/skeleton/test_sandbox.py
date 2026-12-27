import unittest

import cairo

import sandbox as s


class SandboxTest(unittest.TestCase):
    def frame(self, mode="Leap", phase="Ready", pos="325 300", grab=0, band=""):
        return s.Frame.parse(f"{mode} {phase} {pos} 325 300 675 300 {grab} 1 -2 {band}")

    def test_guidance_distinguishes_ownership_hover_and_recovery(self):
        self.assertIn("Double-tap", self.frame("Disarmed").hint())
        self.assertIn("Pinch", self.frame().hint())
        self.assertIn("Move", self.frame(pos="470 350").hint())
        self.assertIn("frozen", self.frame(phase="Frozen", grab=1).hint().lower())
        self.assertIn("scroll", self.frame("Scroll").hint().lower())

    def test_motion_alone_does_not_claim_sync_or_direct_the_user_to_pinch(self):
        f = self.frame("Disarmed", band="Waiting none")
        self.assertEqual(f.scroll, -2)
        self.assertEqual(f.status(), "Motion data only")
        self.assertEqual(f.pose_label(), "No pose yet")
        self.assertIn("middle finger", f.hint())
        self.assertIn("thumb", f.hint())
        self.assertNotIn("Pinch", f.hint())
        first, second, fallback = f.setup_steps()
        self.assertIn("twice", first[1])
        self.assertIn("relax", first[1])
        self.assertIn("Myo engaged", second[0])
        self.assertIn("Leap", second[1])
        self.assertIn("wrist", fallback[1])
        self.assertIn("vibrates", fallback[1])

    def test_offline_setup_explains_why_the_band_is_not_ready(self):
        for band, action in [
            ("Connecting", "wake"),
            ("NoMotion", "motion"),
            ("Locked", "locked"),
            ("Unsynced", "wrist"),
            ("SyncFailed", "gently"),
        ]:
            with self.subTest(band=band):
                f = self.frame("Offline", band=band + " none")
                self.assertIn(action, " ".join(f.setup_steps()[0]).lower())
                self.assertNotIn("Double-tap", f.hint())

    def test_synced_but_quiet_offers_a_pose_check_instead_of_resync(self):
        f = self.frame("Disarmed", band="Synced none")
        tip = " ".join(f.setup_steps()[2]).lower()
        self.assertIn("fist", tip)
        self.assertIn("last pose", tip)
        self.assertNotIn("wrist", tip)

    def test_live_pose_feedback_leaves_optical_hints_intact(self):
        for mode in ("Disarmed", "Armed", "Scroll"):
            f = self.frame(mode, band="Poses fingers_spread")
            self.assertIn("Fingers spread", f.pose_label())
        self.assertEqual(
            self.frame("Disarmed", band="Synced none").status(), "Arm synced"
        )
        self.assertEqual(
            self.frame("Disarmed", band="Poses rest").status(), "Receiving poses"
        )
        self.assertIn("Pinch", self.frame("Armed", band="Synced rest").hint())
        self.assertIn("scroll", self.frame("Scroll", band="Synced wave_in").hint())

    def test_render_every_status_with_and_without_a_clutch(self):
        for w, h in [(610, 460), (720, 530), (1440, 900)]:
            surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, w, h)
            for mode, phase, band in [
                ("Armed", "Lost", "Synced rest"),
                ("Leap", "Ready", ""),
                ("Replay", "Pinch", ""),
                ("Offline", "Spread", ""),
                ("Offline", "Lost", "SyncFailed none"),
                ("Disarmed", "Ready", "Waiting none"),
                ("Disarmed", "Ready", "Poses fingers_spread"),
                ("Scroll", "Ready", "Poses wave_in"),
                ("Armed", "Frozen", "Synced double_tap"),
            ]:
                s.draw(cairo.Context(surface), w, h, self.frame(mode, phase, band=band))
            self.assertTrue(any(surface.get_data()))

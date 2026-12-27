import unittest

import cairo
import sandbox as s


class SandboxTest(unittest.TestCase):
    def frame(self, mode="Leap", phase="Ready", pos="325 300", grab=0):
        return s.Frame.parse(f"{mode} {phase} {pos} 325 300 675 300 {grab} 1 -2")

    def test_guidance_distinguishes_ownership_hover_and_recovery(self):
        self.assertIn("Double-tap", self.frame("Disarmed").hint())
        self.assertIn("Pinch", self.frame().hint())
        self.assertIn("Move", self.frame(pos="470 350").hint())
        self.assertIn("frozen", self.frame(phase="Frozen", grab=1).hint().lower())
        self.assertIn("scroll", self.frame("Scroll").hint().lower())

    def test_render_every_status_with_and_without_a_clutch(self):
        for w, h in [(720, 530), (1440, 900)]:
            surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, w, h)
            for mode, phase in [
                ("Armed", "Lost"),
                ("Leap", "Ready"),
                ("Replay", "Pinch"),
                ("Offline", "Spread"),
                ("Disarmed", "Ready"),
                ("Scroll", "Ready"),
                ("Armed", "Frozen"),
            ]:
                s.draw(cairo.Context(surface), w, h, self.frame(mode, phase))
            self.assertTrue(any(surface.get_data()))

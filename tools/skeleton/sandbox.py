"""Handrail's local practice window. The controller owns all gestures and motion."""

import os
from dataclasses import dataclass
from math import atan2, hypot, pi, tau

import cairo

INK = (0.044, 0.067, 0.092)
PANEL = (0.061, 0.099, 0.130)
WHITE = (0.935, 0.967, 0.99)
QUIET = (0.63, 0.715, 0.775)
MINT = (0.32, 0.927, 0.79)
GOLD = (1, 0.75, 0.35)

BAND_STATUS = {
    "Connecting": "Connecting",
    "NoMotion": "Waiting for motion data",
    "Locked": "Band locked",
    "Unsynced": "Sync needed",
    "SyncFailed": "Sync failed",
    "Waiting": "Motion data only",
    "Synced": "Arm synced",
    "Poses": "Receiving poses",
}


@dataclass(frozen=True)
class Frame:
    mode: str
    phase: str
    x: int
    y: int
    px: int
    py: int
    gx: int
    gy: int
    grab: int
    score: int
    scroll: int
    band: str = ""
    pose: str = "none"

    @staticmethod
    def parse(line):
        mode, phase, *coords = line.split()
        # Myo frames append band status and pose after the nine board values.
        return Frame(mode, phase, *map(int, coords[:9]), *coords[9:])

    def over(self):
        return hypot(self.x - self.px, self.y - self.py) <= 58

    def in_target(self):
        return hypot(self.gx - self.px, self.gy - self.py) <= 58

    def pose_label(self):
        if self.pose == "none":
            return "No pose yet"
        return "Last pose   ·   " + self.pose.replace("_", " ").capitalize()

    def setup_steps(self):
        engage = (
            "Use the hand on your Myo arm",
            "Quickly tap your thumb against your middle fingertip twice, then relax.",
        )
        confirm = (
            "Wait for a short pulse and “Myo engaged”",
            "Spread your fingers over the Leap to aim. Pinch thumb and index to grab.",
        )
        sync = "Gently flex your wrist outward and hold until the Myo vibrates."
        if self.mode == "Disarmed":
            if self.band == "Synced" and self.pose == "none":
                return (
                    engage,
                    confirm,
                    (
                        "Arm synced but no pose yet?",
                        "Make a fist, then relax. Watch Last pose above for a response.",
                    ),
                )
            if self.band in ("Synced", "Poses"):
                return (
                    engage,
                    confirm,
                    (
                        "Missed the tap?",
                        "Relax your hand between attempts. Watch the last pose above.",
                    ),
                )
            return (
                engage,
                confirm,
                ("No pose after tapping? Try syncing the band.", sync),
            )
        connect = (
            "Wake the Myo on your forearm",
            "Unplug USB and close other Myo apps. The first pulse confirms connection.",
        )
        first = {
            "Locked": (
                "The Myo is locked",
                "Wait a moment. If it stays locked, close and reopen the sandbox.",
            ),
            "NoMotion": (
                "Waiting for motion data",
                "Keep the band awake and nearby. If this persists, reconnect the Myo.",
            ),
            "Unsynced": ("Sync the Myo on your forearm", sync),
            "SyncFailed": ("Relax your hand, then try syncing again", sync),
        }.get(self.band, connect)
        return first, engage, confirm

    def status(self):
        if self.mode in ("Offline", "Disarmed"):
            default = "Connecting" if self.mode == "Offline" else "Paused"
            return BAND_STATUS.get(self.band, default)
        if self.mode == "Scroll":
            return f"Scroll  {self.scroll:+d}"
        return {
            "Lost": "Searching",
            "Spread": "Hand found",
            "Recenter": "Pointer parked",
            "Ready": "Ready",
            "Aim": "Aiming",
            "Pinch": "Dragging" if self.grab else "Pinched",
            "Frozen": "Recovering",
        }[self.phase]

    def device(self):
        if self.mode == "Replay":
            return "REPLAY"
        if self.mode in ("Offline", "Disarmed"):
            return "MYO"
        return "LEAP"

    def guide(self):
        if self.mode == "Replay":
            return "Recorded hand motion   ·   Live controls are off"
        if self.mode in ("Offline", "Disarmed"):
            return "The Myo enables control. Once engaged, use the Leap to aim, grab and drop."
        if self.mode == "Armed":
            return "Myo   ·   Double-tap thumb and middle finger to pause   ·   Hold a wave to scroll"
        if self.mode == "Scroll":
            return "Myo   ·   Keep the wave held to scroll. Relax and spread to point again."
        return "No armband needed   ·   Spread to aim, pinch to grab, open to drop"

    def hint(self):
        if self.mode == "Replay":
            return "Playing back Leap tracking"
        if self.mode == "Offline":
            return "Set up the Myo before aiming"
        if self.mode == "Disarmed":
            return "Double-tap thumb and middle finger to engage"
        if self.phase == "Frozen":
            return "Position frozen. Keep holding the pinch"
        if self.phase == "Lost":
            return "Hold one open hand over the Leap"
        if self.phase == "Aim":
            return "Spread your fingers before the next pinch"
        if self.phase == "Recenter":
            return "Move your hand to center, then spread"
        if self.phase == "Spread":
            return (
                "Spread your fingers to aim"
                if self.mode != "Scroll"
                else "Spread your fingers to start scrolling"
            )
        if self.mode == "Scroll":
            return "Move your hand up or down to scroll"
        if self.grab:
            if self.in_target():
                return "Open thumb and index to drop the puck"
            return "Hold the pinch and drag to the gold ring"
        if self.phase == "Pinch":
            return "Open your fingers and aim for the puck"
        if self.over():
            return "Pinch thumb and index to pick up the puck"
        return "Move your palm to aim at the mint puck"


def color(c, rgb, opacity=1):
    c.set_source_rgba(*rgb, opacity)


def label(c, x, y, text, size=16, ink=QUIET, bold=False, align=0):
    c.select_font_face(
        "Inter,DejaVu Sans",
        cairo.FONT_SLANT_NORMAL,
        cairo.FONT_WEIGHT_BOLD if bold else cairo.FONT_WEIGHT_NORMAL,
    )
    c.set_font_size(size)
    advance = c.text_extents(text).x_advance
    c.move_to(x - align * advance, y)
    color(c, ink)
    c.show_text(text)


def circle(c, x, y, r, ink, width=0, alpha=1):
    c.new_sub_path()
    c.arc(x, y, r, 0, tau)
    color(c, ink, alpha)
    if width:
        c.set_line_width(width)
        c.stroke()
    else:
        c.fill()


def line(c, points, ink, width=1, alpha=1):
    c.move_to(*points[0])
    for xy in points[1:]:
        c.line_to(*xy)
    color(c, ink, alpha)
    c.set_line_width(width)
    c.stroke()


def rounded(c, x, y, w, h, r):
    c.new_sub_path()
    for i, (cx, cy) in enumerate(
        [(x + w - r, y + r), (x + w - r, y + h - r), (x + r, y + h - r), (x + r, y + r)]
    ):
        c.arc(cx, cy, r, (i - 1) * pi / 2, i * pi / 2)
    c.close_path()


def glow(c, x, y, r, tint, strength):
    g = cairo.RadialGradient(x, y, 0, x, y, r)
    g.add_color_stop_rgba(0, *tint, strength)
    g.add_color_stop_rgba(1, *tint, 0)
    c.set_source(g)
    c.arc(x, y, r, 0, tau)
    c.fill()


def setup(c, f):
    for i, (heading, detail) in enumerate(f.setup_steps()):
        y = 100 + i * 200
        tip = i == 2 and f.mode == "Disarmed"
        accent = GOLD if tip else MINT if i == 0 else QUIET
        if i:
            line(c, [(29, y - 100), (971, y - 100)], QUIET, 1, 0.23)
        circle(c, 71, y, 28, accent, 2)
        label(c, 71, y + 8, "?" if tip else str(i + 1), 22, accent, True, 0.5)
        label(c, 130, y - 9, heading, 25, accent if tip else WHITE, True)
        label(c, 130, y + 31, detail, 21, QUIET)


def field(c, f):
    c.save()
    rounded(c, -20, -20, 1040, 640, 18)
    color(c, PANEL)
    c.fill_preserve()
    color(c, QUIET, 0.25)
    c.set_line_width(1.2)
    c.stroke_preserve()
    c.clip()
    if f.mode in ("Offline", "Disarmed"):
        setup(c, f)
        c.restore()
        return
    # Fixed, low-contrast points make small movements easier to judge.
    for x in range(0, 1001, 25):
        for y in range(0, 601, 25):
            c.rectangle(x - 0.8, y - 0.8, 1.6, 1.6)
    color(c, QUIET, 0.23)
    c.fill()
    for x, y, sx, sy in [
        (3, 3, 1, 1),
        (997, 3, -1, 1),
        (997, 597, -1, -1),
        (3, 597, 1, -1),
    ]:
        line(c, [(x, y + sy * 15), (x, y), (x + sx * 15, y)], QUIET, 2, 0.48)

    x, y = f.px, f.py
    a, b = f.gx, f.gy
    distance = hypot(a - x, b - y)
    if distance > 178:
        c.save()
        c.translate(x, y)
        c.rotate(atan2(b - y, a - x))
        c.set_dash([2, 8])
        line(c, [(81, 0), (distance - 80, 0)], QUIET, 2, 0.65)
        c.set_dash([])
        tip = distance / 2 + 4
        line(c, [(tip - 8, -7), (tip, 0), (tip - 8, 7)], WHITE, 2.4, 0.9)
        c.restore()

    glow(c, a, b, 105, GOLD, 0.14)
    circle(c, a, b, 68, GOLD, 1, 0.25)
    c.set_dash([10, 7])
    circle(c, a, b, 58, GOLD, 2.7)
    c.set_dash([])
    line(c, [(a - 8, b), (a + 8, b)], GOLD, 2)
    line(c, [(a, b - 8), (a, b + 8)], GOLD, 2)
    if distance > 155:
        label(c, a, b + 96, "DROP HERE", 14, GOLD, True, 0.5)

    glow(c, x, y, 120, MINT, 0.23)
    circle(c, x, y, 64, MINT, 1.3, 0.43)
    circle(c, x, y, 58, MINT, 2.5 if f.over() else 1.3)
    gradient = cairo.LinearGradient(x - 33, y - 46, x + 33, y + 46)
    gradient.add_color_stop_rgb(0, 0.65, 1, 0.9)
    gradient.add_color_stop_rgb(0.53, *MINT)
    gradient.add_color_stop_rgb(1, 0.08, 0.62, 0.59)
    c.set_source(gradient)
    c.arc(x, y, 50, 0, tau)
    c.fill()
    for col in [-1, 0, 1]:
        for row in [-1, 0, 1]:
            circle(c, x + col * 8, y + row * 8, 1.8, INK, alpha=0.6)
    if not f.grab and distance > 155 and y < 513:
        label(c, x, y + 96, "PICK UP", 14, MINT, True, 0.5)
    if f.phase in ("Ready", "Aim", "Pinch", "Frozen", "Recenter"):
        r = 11 if f.phase == "Pinch" else 17
        ink = GOLD if f.phase in ("Frozen", "Recenter") else WHITE
        circle(c, f.x, f.y, r, INK, 5, 0.75)
        circle(c, f.x, f.y, r, ink, 2.6)
        circle(c, f.x, f.y, 4, INK)
        circle(c, f.x, f.y, 2.5, ink)
    c.restore()


def draw(c, width, height, f):
    color(c, INK)
    c.paint()
    scale = min(width / 1120, height / 850)
    c.translate((width - 1120 * scale) / 2, (height - 850 * scale) / 2)
    c.scale(scale, scale)
    c.set_line_cap(cairo.LINE_CAP_ROUND)
    c.set_line_join(cairo.LINE_JOIN_ROUND)
    for x in (44, 60):
        line(c, [(x, 56), (x + 8, 30)], MINT, 4)
    line(c, [(48, 43), (64, 43)], MINT, 4)
    label(c, 82, 52, "Handrail", 25, WHITE, True)
    label(c, 214, 52, "/    Sandbox", 21)
    name = {
        "Leap": "Leap only",
        "Replay": "Offline replay",
        "Armed": "Myo engaged",
        "Scroll": "Myo scroll",
        "Disarmed": "Myo paused",
        "Offline": "Myo setup",
    }[f.mode]
    if f.band:
        label(c, 743, 50, f.pose_label(), 18, QUIET, False, 1)
    detected = f.phase not in ("Lost", "Frozen")
    accent = MINT if detected and f.mode not in ("Offline", "Disarmed") else GOLD
    circle(c, 784, 44, 5, accent)
    label(c, 802, 50, name, 18, WHITE)
    label(
        c,
        1080,
        50,
        f"{f.score} drop" + ("" if f.score == 1 else "s"),
        18,
        QUIET,
        False,
        1,
    )
    line(c, [(40, 81), (1080, 81)], QUIET, 1, 0.23)
    device = f.device()
    tint = {"MYO": GOLD, "LEAP": MINT, "REPLAY": QUIET}[device]
    rounded(c, 40, 93, 86, 28, 7)
    color(c, tint, 0.14)
    c.fill()
    label(c, 83, 112, device, 15, tint, True, 0.5)
    label(c, 142, 115, f.hint(), 24, WHITE, True)
    label(c, 41, 141, f.guide(), 17)
    label(c, 1080, 114, f.status(), 18, accent, True, 1)
    c.save()
    c.translate(60, 174)
    field(c, f)
    c.restore()
    label(c, 40, 831, "Preview only   ·   No desktop input", 16)
    if f.phase == "Ready" and f.mode in ("Leap", "Armed"):
        label(
            c,
            560,
            831,
            "Curl middle, ring and little fingers to recenter",
            16,
            MINT,
            False,
            0.5,
        )
    label(c, 1080, 831, "R   Reset          Esc   Close", 16, WHITE, False, 1)


def main():
    import gi

    gi.require_version("Gtk", "4.0")
    gi.require_version("Gdk", "4.0")
    gi.require_foreign("cairo")
    from gi.repository import Gdk, GLib, Gtk

    if Gdk.Display.get_default() is None:
        raise SystemExit("Open the sandbox from a graphical desktop.")
    loop = GLib.MainLoop()
    win = Gtk.Window(title="Handrail · Sandbox")
    win.set_default_size(1008, 765)
    area = Gtk.DrawingArea()
    area.set_size_request(610, 460)
    win.set_child(area)
    frame = Frame.parse("Leap Lost 325 300 325 300 675 300 0 0 0")
    area.set_draw_func(lambda _, c, w, h: draw(c, w, h, frame))

    def key(_, keyval, *args):
        if keyval == Gdk.KEY_Escape:
            win.close()
        elif keyval in (Gdk.KEY_r, Gdk.KEY_R):
            print("reset", flush=True)
        else:
            return False
        return True

    keys = Gtk.EventControllerKey()
    keys.connect("key-pressed", key)
    win.add_controller(keys)
    win.connect("close-request", lambda *_: loop.quit())
    os.set_blocking(0, False)
    partial = b""

    def poll():
        nonlocal partial, frame
        try:
            chunk = os.read(0, 65536)
        except BlockingIOError:
            return True
        if not chunk:
            loop.quit()
            return False
        *lines, partial = (partial + chunk).split(b"\n")
        if lines:
            updated = Frame.parse(lines[-1].decode("ascii"))
            if updated != frame:
                frame = updated
                area.queue_draw()
        return True

    GLib.timeout_add(12, poll)
    win.present()
    loop.run()


if __name__ == "__main__":
    main()

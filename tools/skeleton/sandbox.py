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

    @staticmethod
    def parse(line):
        mode, phase, *coords = line.split()
        return Frame(mode, phase, *map(int, coords))

    def over(self):
        return hypot(self.x - self.px, self.y - self.py) <= 58

    def in_target(self):
        return hypot(self.gx - self.px, self.gy - self.py) <= 58

    def hint(self):
        if self.mode == "Offline":
            return "Wake your Myo and wait for a connection"
        if self.mode == "Disarmed":
            return "Double-tap your fingers to engage the Myo"
        if self.phase == "Frozen":
            return "Position frozen. Keep holding the pinch"
        if self.phase == "Lost":
            return "Hold one open hand over the Leap"
        if self.phase == "Spread":
            return "Spread your fingers to start moving"
        if self.mode == "Scroll":
            return "Move your hand up or down to scroll"
        if self.grab:
            if self.in_target():
                return "Open your fingers to drop the puck"
            return "Hold the pinch and drag to the ring"
        if self.phase == "Pinch":
            return "Open your fingers and aim for the puck"
        if self.over():
            return "Pinch thumb and index to pick up the puck"
        return "Move the cursor onto the puck"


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


def field(c, f):
    c.save()
    rounded(c, -20, -20, 1040, 640, 18)
    color(c, PANEL)
    c.fill_preserve()
    color(c, QUIET, 0.25)
    c.set_line_width(1.2)
    c.stroke_preserve()
    c.clip()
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
    if f.phase in ("Ready", "Pinch", "Frozen") and f.mode not in (
        "Offline",
        "Disarmed",
    ):
        r = 11 if f.phase == "Pinch" else 17
        ink = GOLD if f.phase == "Frozen" else WHITE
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
        "Offline": "Connecting Myo",
    }[f.mode]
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
    label(c, 41, 130, f.hint(), 27, WHITE, True)
    status = {
        "Lost": "Searching",
        "Spread": "Hand found",
        "Ready": "Ready",
        "Pinch": "Dragging" if f.grab else "Pinched",
        "Frozen": "Recovering",
    }[f.phase]
    if f.mode in ("Offline", "Disarmed"):
        status = "Paused"
    if f.mode == "Scroll":
        status = f"Scroll  {f.scroll:+d}"
    label(c, 1080, 128, status, 18, accent, True, 1)
    c.save()
    c.translate(60, 174)
    field(c, f)
    c.restore()
    label(c, 40, 831, "Preview only   ·   No desktop input", 16)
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

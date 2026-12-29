"""IR stereo lab using Monado's open Mercury models. No desktop input."""

import sys
from collections import Counter
from pathlib import Path

import numpy as np
import onnxruntime as ort


def stereo(packet):
    """YUYV is just the container. Even and odd bytes are the two IR eyes."""
    pixels = np.frombuffer(packet, np.uint8).reshape(240, 640, 2)
    return pixels[:, :, 0], pixels[:, :, 1]


def normalize(src):
    values = src.astype(np.float32)
    spread = values.std()
    if spread < 1:
        return None
    return ((values - values.mean()) * (0.25 / spread) + 0.5)[None, None]


def peaks(heat):
    """Refine each model peak with a local, positive-weight centroid."""
    n, h, w = heat.shape
    y, x = np.divmod(heat.reshape(n, -1).argmax(1), w)
    py, px = np.ogrid[:h, :w]
    local = (abs(px - x[:, None, None]) <= 3) & (abs(py - y[:, None, None]) <= 3)
    weights = np.maximum(0, heat) * local
    sums = weights.sum((1, 2)).clip(min=1e-8)
    xy = np.stack(
        [(weights * axis).sum((1, 2)) / sums + 0.5 for axis in (px, py)], axis=1
    )
    return xy, heat.max((1, 2))


def turn(points, quarter_turns):
    """Rotate coordinates in a 640-pixel square around its centre."""
    for _ in range(quarter_turns % 4):
        points = np.stack([points[:, 1], 640 - points[:, 0]], axis=1)
    return points


def rays(points, eye):
    """Experimental central-field inverse lens map, in 640 x 480 coordinates."""
    x, y = ((points - [320, 240] - eye["offset"]) / eye["focal_length"]).T
    r = x * x + y * y
    a, b, c, d, e, f = eye["radial"]
    scale = (1 + r * (a + r * (b + r * c))) / (1 + r * (d + r * (e + r * f)))
    p, q = eye["tangential"]
    u = x * scale - 2 * p * x * y - q * (r + 2 * x * x)
    v = y * scale - 2 * q * x * y - p * (r + 2 * y * y)
    i, j, k = eye["rotation"]
    skew = np.array([[0, -k, j], [k, 0, -i], [-j, i, 0]])
    rot = np.linalg.solve(np.eye(3) + skew, np.eye(3) - skew)
    axes = np.stack([u, v, np.ones_like(u)], axis=1) @ rot.T
    return axes[:, :2] / axes[:, 2:]


def triangulate(left, right, calibration):
    """Reject inconsistent pairs. Never substitute estimated depth for a lost joint."""
    with np.errstate(divide="ignore", invalid="ignore"):
        a, b = (
            rays(xy, calibration[eye]) for xy, eye in [(left, "left"), (right, "right")]
        )
        depth = calibration["baseline_mm"] / (a[:, 0] - b[:, 0])
        error = np.abs(a[:, 1] - b[:, 1]) * depth
        if not np.all((depth > 60) & (depth < 700) & (error < 18)):
            return None
        return np.column_stack([(a + b) * (depth[:, None] * 0.5), depth])


COMPETING = 0.75
CONFIDENT = 0.90
KNUCKLES = [5, 9, 13, 17]
PALM = [0, *KNUCKLES]
TIPS = [4, 8, 12, 16, 20]


def single_slot(scores):
    # A weak second proposal is common near a forearm. Do not select between
    # two plausible hands or let one eye compensate for a miss in the other.
    slot = int(scores.argmax())
    best, other = scores[slot], scores[1 - slot]
    if best >= 0.4 and (other < 0.4 or (best >= 0.8 and best - other >= 0.30)):
        return slot
    return None


def aperture(left, right):
    """Measure closure separately in the two square-pixel image planes.

    The wrist-to-middle-knuckle length supplies a scale for each view. Keep
    the less convincing view of each cue. No assumed hand size or depth.
    """
    gap = []
    thumb = []
    extension = []
    for eye in (left, right):
        length = np.linalg.norm(eye[9] - eye[0])
        if not np.isfinite(length) or length < 8:
            return None
        gap.append(np.linalg.norm(eye[4] - eye[8]) / length)
        thumb.append(np.linalg.norm(eye[4] - eye[5]) / length)
        fingers = np.linalg.norm(eye[[12, 16, 20]] - eye[0], axis=1)
        extension.append(np.median(fingers) / length)
    return min(gap), max(gap), max(thumb), min(extension)


def unstable_depth(coords, limit=0.8):
    # A disparity error can stretch one short finger segment nearly across
    # the palm. Rank a second solution by anatomy, never by pinch distance.
    width = np.linalg.norm(coords[5] - coords[17])
    lengths = np.linalg.norm(coords[[2, 3, 6, 7]] - coords[[3, 4, 7, 8]], axis=1)
    return lengths.max() > limit * width


def refit_scale(coords, hinted):
    if coords is None:
        return 0.9
    # An unhinted fit can confuse an occluded tip with part of the palm.
    # Give it more surrounding context before using it to resume a hold.
    if not hinted:
        return 1.20 if unstable_depth(coords) else None
    # Preserve a consistent track through modest depth noise. A stretched
    # segment with conflicting depth merits a fresh, tighter fit.
    wide = np.linalg.norm(coords[4] - coords[8]) > 95
    return 0.9 if unstable_depth(coords, limit=0.8 if wide else 1.10) else None


def palm_order(points, origin=0):
    """Signed angle from the wrist (or a visible tip) to the outer knuckles."""
    a, b = points[5] - points[origin], points[17] - points[origin]
    area = a[0] * b[1] - a[1] * b[0]
    length = np.linalg.norm(a) * np.linalg.norm(b)
    if length == 0 or abs(area) < 0.35 * length:
        return 0  # Edge-on palms do not distinguish mirror hypotheses.
    return 1 if area > 0 else -1


def best_pair(hypotheses, verify, prior=(None, None)):
    """Prefer a consistent palm orientation, subject to stereo verification."""
    if not hypotheses:
        return None, None
    order = 0
    if prior[0] is not None:
        a, b = map(palm_order, prior)
        if a == b:
            order = a

    ranked = sorted(hypotheses, key=lambda result: result[2], reverse=True)
    for proposal in ranked:
        if order and all(palm_order(eye) == -order for eye in proposal[4:6]):
            continue
        coords = verify(proposal)
        if coords is not None:
            return proposal, coords
    return ranked[0], None


def sample_crop(frame, center, edge, rotation, flip):
    """Bilinear sampling at pixel centres, with zero padding beyond either edge."""
    line = (np.arange(128) - 63.5) * edge / 128
    # Quarter turns either swap the axes or reflect them. Each source axis
    # therefore needs only a 128-element lookup, even for the rotated views.
    x, y = turn(np.column_stack((line, line)) + center, -rotation).T
    x, y = x - 0.5, (y - 80) / 2 - 0.5
    ix, iy = np.floor(x).astype(int), np.floor(y).astype(int)
    wx = (x - ix).astype(np.float32)
    wy = (y - iy).astype(np.float32)[:, None]

    def sample(col, row):
        valid = (col >= 0) & (col < 640) & ((row >= 0) & (row < 240))[:, None]
        return frame[row.clip(0, 239)[:, None], col.clip(0, 639)] * valid

    top = sample(ix, iy) * (1 - wx) + sample(ix + 1, iy) * wx
    bottom = sample(ix, iy + 1) * (1 - wx) + sample(ix + 1, iy + 1) * wx
    image = top * (1 - wy) + bottom * wy
    if rotation % 2:
        image = image.T
    return image[:, ::-1] if flip else image


def prior_input(landmarks, center, edge, rotation, flip):
    """Reproject last frame's measured landmarks into the new 128 px crop."""
    points = (turn(landmarks + [0, 80], rotation) - center) * (2 / edge)
    if not np.isfinite(points).all() or abs(points).max() >= 1.25:
        return None
    if flip:
        points[:, 0] *= -1
    return points.astype(np.float32).reshape(1, 42)


def align_boxes(boxes, rotation):
    """Match crop scale and vertical position across views. Retain horizontal disparity."""
    adjusted = boxes.copy()
    vertical = 1 if rotation % 2 else 2
    adjusted[:, vertical] = boxes[:, vertical].mean()
    adjusted[:, 3] = boxes[:, 3].mean()
    return adjusted


def nearby(boxes, rotation, old_points):
    # Reject a jump in either image before asking the model for any
    # continuation. Use the projected hand extent rather than wrist depth.
    for box, points in zip(boxes, old_points):
        xy = turn(points + [0, 80], rotation)
        center = (xy.max(0) + xy.min(0)) * 0.5
        if np.linalg.norm(center - (box[1:3] + 1) * 320) > abs(box[3]) * 320:
            return False
    return True


def choose_slot(detections, rotation, previous):
    scores = np.minimum(detections[0][:, 0], detections[1][:, 0])
    slot = single_slot(scores)
    if slot is None and previous is not None and previous[0][0] == rotation:
        # Continue a strong track past a weaker, spatially distinct proposal.
        # Never use this rule for initial acquisition or competing strong hands.
        old = previous[0][1]
        other = 1 - old
        if (
            scores[old] >= CONFIDENT
            and scores[other] < COMPETING
            and nearby([d[old] for d in detections], rotation, previous[4:6])
            and not nearby([d[other] for d in detections], rotation, previous[4:6])
        ):
            slot = old
    return slot, scores


def unmirror_boxes(detections):
    other = detections[:, ::-1].copy()
    other[:, :, 1] *= -1
    return other


def misaligned(boxes):
    """A desk-view stereo pair should agree vertically within half a box."""
    return abs(boxes[0, 2] - boxes[1, 2]) > abs(boxes[:, 3]).mean() * 0.5


def extends_track(previous, slot, boxes, alternate, competitor):
    """Only a known palm can outlast a vertically inconsistent second proposal."""
    if previous is None or previous[0] != (0, slot):
        return False
    points = previous[4:6]
    return (
        misaligned(competitor)
        and not nearby(competitor, 0, points)
        and not misaligned(boxes)
        and not misaligned(alternate)
        and nearby(boxes, 0, points)
        and nearby(alternate, 0, points)
    )


def different_proposals(native, other, proposed, alternate):
    """Check that two strong passes represent the same palm in both eyes."""
    a, b = native[:, proposed], other[:, proposed]
    separation = np.linalg.norm(a[:, 1:3] - b[:, 1:3], axis=1)
    return proposed != alternate or np.any(
        separation > np.maximum(abs(a[:, 3]), abs(b[:, 3]))
    )


def native_boxes(native, reflected, previous):
    """Reconcile stereo proposals without pooling confidence between views."""
    slot, scores = choose_slot(native, 0, previous)
    conflict = (None, None, True)
    fallback = (
        conflict
        if scores.min() >= COMPETING
        else (slot, native[:, slot] if slot is not None else None, False)
    )
    if reflected is None:
        return fallback

    other = unmirror_boxes(reflected)
    alt, strength = choose_slot(other, 0, previous)
    if strength.min() >= COMPETING:
        return conflict
    agreement = min(scores.max(), strength.max())
    if agreement < COMPETING:
        return fallback

    proposed = int(scores.argmax())
    if different_proposals(native, other, proposed, strength.argmax()):
        return conflict
    a, b = native[:, proposed], other[:, proposed]
    if agreement < CONFIDENT or (slot is None and alt is None):
        return fallback

    # A forearm can trigger a second proposal that doesn't line up in
    # stereo. Require both detectors to agree on the previously tracked
    # palm and the independent pass to reject the apparent competitor.
    if scores.min() >= COMPETING and not (
        scores.min() < CONFIDENT
        and strength.min() < 0.50
        and extends_track(previous, proposed, a, b, native[:, 1 - proposed])
    ):
        return conflict

    # Use detector channel 1 for both physical hands. Keep the track
    # slot and coordinates in the original camera frame.
    return proposed, a if proposed == 1 else b, False


def filtered_boxes(native, reflected, previous):
    """Use channel 1 in either orientation after suppressing desk clutter."""
    if native is None:
        if reflected is None:
            return None, None, False
        return native_boxes(unmirror_boxes(reflected), None, previous)
    if reflected is None:
        return native_boxes(native, None, previous)
    if any(view[:, :, 0].min() >= COMPETING for view in (native, reflected)):
        return None, None, True
    # Once acquired, follow the same channel without switching crops when
    # the scores fluctuate. The returned boxes stay in camera coordinates.
    if previous is not None:
        other = unmirror_boxes(reflected)
        a, b = (view[:, :, 0].min(0) for view in (native, other))
        if min(a.max(), b.max()) >= COMPETING and different_proposals(
            native, other, a.argmax(), b.argmax()
        ):
            return None, None, True
        preferred = other if previous[0] == (0, 0) else native
        return native_boxes(preferred, None, previous)
    if native[:, 1, 0].min() >= reflected[:, 1, 0].min():
        return native_boxes(native, reflected, None)
    slot, boxes, conflict = native_boxes(reflected, native, None)
    if slot is None:
        return None, None, conflict
    boxes = boxes.copy()
    boxes[:, 1] *= -1
    return 1 - slot, boxes, False


def fresh_prior(previous, last_ms, ms):
    """Use capture time even during offline replay. Match Rust's 100 ms limit."""
    if last_ms is None or not 0 < ms - last_ms <= 100:
        return None
    return previous


def same_palm(before, after, limit, *, strict=False):
    """Compare the wrist and four knuckles. Occluded fingertips move independently."""
    width = np.linalg.norm(before[1] - before[-1])
    span = np.linalg.norm(after[1] - after[-1])
    delta = np.linalg.norm(after - before, axis=1)
    distance = delta.max() if strict else np.median(delta)
    return (
        width > 0
        and 0.7 * width <= span <= 1.3 * width
        and distance <= min(limit, 0.75 * width)
    )


def visible(quality, left, right, indices):
    """Require confident landmarks in the frame in both views."""
    return (
        np.isfinite(quality[indices]).all()
        and quality[indices].min() >= 0.18
        and all(
            np.all((p >= 0) & (p < [640, 480])) for p in (left[indices], right[indices])
        )
    )


def fit_wrist(before, after, weights):
    """Map the old wrist into a current view using a weighted similarity fit.

    Estimate only image-plane scale and orientation for the open-hand check.
    The four measured MCP joints supply all cursor displacement.
    """
    old, new = before[KNUCKLES], after[KNUCKLES]
    start = np.average(old, axis=0, weights=weights)
    end = np.average(new, axis=0, weights=weights)
    u, v = old - start, new - end
    denom = np.sum(weights * np.sum(u * u, axis=1))
    width = np.linalg.norm(old[0] - old[-1])
    if denom <= 0 or width < 12:
        return None
    a = np.sum(weights * np.sum(u * v, axis=1)) / denom
    b = np.sum(weights * (u[:, 0] * v[:, 1] - u[:, 1] * v[:, 0])) / denom
    transform = np.array([[a, b], [-b, a]])
    if not (
        0.85 <= np.hypot(a, b) <= 1.15
        and a > 0
        and abs(b) <= 0.35 * a
        and np.max(np.linalg.norm(new - old, axis=1)) <= min(35, 0.65 * width)
        and np.max(np.linalg.norm(u @ transform - v, axis=1)) <= min(6, 0.1 * width)
    ):
        return None
    return (before[0] - start) @ transform + end


class Track:
    """Keep a short identity reference separate from the model's frame hint."""

    def __init__(self):
        self.identity = 0
        self.latest = None
        self.anchor = None

    def prior(self, ms):
        if self.latest is None:
            return None
        last_ms, result, _ = self.latest
        return fresh_prior(result, last_ms, ms)

    def miss(self, ambiguous=False):
        self.anchor = None if ambiguous else self.anchor or self.latest
        self.latest = None

    def partial(self, ms, result, calibration):
        """Measure a palm during a miss without renewing the track or its hint."""
        self.miss()
        if self.anchor is None or calibration is None:
            return None
        last_ms, previous, coords = self.anchor
        key, score, _, quality, left, right = result
        if previous[0] != key or not 0 < ms - last_ms <= 150:
            return None
        if not (score >= CONFIDENT and visible(quality, left, right, PALM)):
            return None
        # Reject edge-on palms and conflicting mirror hypotheses. With fewer
        # landmarks every single point has to stay close to the original hand.
        order = palm_order(left)
        if not order or any(
            palm_order(eye) != order for eye in (right, *previous[4:6])
        ):
            return None
        if not all(
            same_palm(old[PALM], new[PALM], 35, strict=True)
            for old, new in zip(previous[4:6], (left, right))
        ):
            return None
        points = triangulate(left[PALM], right[PALM], calibration)
        if points is None or not same_palm(coords[PALM], points, 40, strict=True):
            return None
        spacing = np.linalg.norm(points[1:4] - points[2:5], axis=1)
        if not (
            30 < np.linalg.norm(points[1] - points[4]) < 120
            and 30 < np.linalg.norm(points[0] - points[2]) < 150
            and np.all((spacing > 5) & (spacing < 50))
        ):
            return None
        # A palm is useful even when the pose is unknown. Only permit
        # continued aiming if the tips still show a clear stereo spread.
        if not visible(quality, left, right, TIPS):
            return points, False
        ratios = aperture(left, right)
        if ratios is None or ratios[0] < 0.85 or ratios[3] < 1.30:
            return points, False
        tips = triangulate(left[TIPS], right[TIPS], calibration)
        return points, tips is not None and np.all(
            np.linalg.norm(tips - points, axis=1) < 150
        )

    def knuckles(self, ms, result, calibration):
        """Recover measured motion only, never a skeleton or a new reference."""
        self.miss()
        if self.anchor is None or calibration is None:
            return None
        last_ms, previous, coords = self.anchor
        key, score, _, quality, left, right = result
        if previous[0] != key or not 0 < ms - last_ms <= 100:
            return None
        if not (
            score >= CONFIDENT
            and visible(quality, left, right, KNUCKLES + TIPS)
            and visible(previous[3], *previous[4:6], PALM + TIPS)
        ):
            return None
        # An otherwise valid wrist cannot be discarded to bypass a conflict.
        if (
            visible(quality, left, right, [0])
            and triangulate(left[:1], right[:1], calibration) is not None
        ):
            return None
        weights = np.minimum(previous[3][KNUCKLES], quality[KNUCKLES])
        order = palm_order(previous[4])
        views = []
        for old, eye in zip(previous[4:6], (left, right)):
            # Check orientation using real tips, independently of the fit.
            if (
                not order
                or palm_order(old) != order
                or palm_order(old, 12) != -order
                or palm_order(eye, 12) != -order
            ):
                return None
            wrist = fit_wrist(old, eye, weights)
            if wrist is None:
                return None
            view = eye.copy()
            view[0] = wrist
            views.append(view)
        # Require a clear spread in both the measured anchor and the fit.
        # Use the stricter unpark threshold to avoid following a relaxed curl.
        for pair in (previous[4:6], views):
            ratios = aperture(*pair)
            if ratios is None or not (ratios[0] >= 0.85 and ratios[3] >= 1.50):
                return None
        indices = KNUCKLES + TIPS
        measured = triangulate(left[indices], right[indices], calibration)
        if measured is None:
            return None
        points, tips = measured[:4], measured[4:]
        # The full hand's original position bounds every return. Neither
        # inferred wrists nor intermediate observations move the search area.
        displacement = points - coords[KNUCKLES]
        width = np.linalg.norm(coords[5] - coords[17])
        if not (
            30 < np.linalg.norm(points[0] - points[-1]) < 120
            and np.linalg.norm(displacement, axis=1).max() <= min(40, 0.65 * width)
            and np.linalg.norm(
                displacement - np.median(displacement, axis=0), axis=1
            ).max()
            < 0.3 * width
            and np.linalg.norm(tips[0] - points[0]) < 150
            and np.all(np.linalg.norm(tips[1:] - points, axis=1) < 150)
        ):
            return None
        return points

    def matches(self, ms, result, coords):
        reference = self.anchor or self.latest
        if reference is None:
            return False
        last_ms, last_result, last_coords = reference
        if last_result[0] != result[0] or not 0 < ms - last_ms <= 200:
            return False
        if np.linalg.norm(last_coords[0] - coords[0]) > 75:
            return False
        if self.anchor is None:
            return True
        # A reflected fit can have the same wrist and median displacement.
        # Edge-on palms have no reliable orientation to contradict the match.
        for before, after in zip(last_result[4:6], result[4:6]):
            if palm_order(before) * palm_order(after) < 0:
                return False
        # Compare both confirmations to the same pre-loss hand. The first
        # return cannot move the search area or buy more time.
        return (
            same_palm(last_coords[PALM], coords[PALM], 45)
            and same_palm(last_result[4][PALM], result[4][PALM], 40)
            and same_palm(last_result[5][PALM], result[5][PALM], 40)
        )

    def accept(self, ms, result, coords):
        if self.prior(ms) is None:
            self.miss()
        if not self.matches(ms, result, coords):
            self.identity += 1
            self.anchor = None
        elif self.latest is not None:
            # Two consecutive fresh observations have now matched.
            self.anchor = None
        self.latest = (ms, result, coords)
        return self.identity


class DeskBackground:
    """Freeze a dim, stationary desk only if it repeatedly looks like two hands."""

    def __init__(self):
        self.reference = None
        self.remaining = 3

    @staticmethod
    def competing(boxes):
        scores = boxes[:, :, 0].min(0)
        return scores.min() >= 0.4 and scores.max() >= COMPETING

    @staticmethod
    def foreground(box, image, reference):
        # Check the centre half of a proposal in detector coordinates.
        # A clipped or invalid region cannot establish background.
        if not np.isfinite(box).all():
            return True
        x, y = np.rint((box[1:3] + 1) * 80).astype(int)
        r = round(abs(float(box[3])) * 40)
        if r < 5 or x - r < 0 or x + r > 160 or y - r < 20 or y + r > 140:
            return True
        patch = np.s_[y - r : y + r, x - r : x + r]
        return np.mean(abs(image[patch] - reference[patch]) > 30) >= 0.25

    def prepare(self, images, proposals, tracking):
        if self.remaining:
            if self.reference is None:
                self.reference = images
            if (
                tracking
                or any(
                    image.max() >= 100 or np.mean(abs(image - ref) > 20) > 0.005
                    for image, ref in zip(images, self.reference)
                )
                or not any(self.competing(boxes) for boxes in proposals())
            ):
                self.reference = None
                self.remaining = 0
            else:
                self.remaining -= 1
            return images
        if self.reference is None:
            return images

        # Filter only the downsampled detector inputs. Keep current bright
        # pixels even where the desk itself was reflective at startup.
        filtered = [
            np.where((image > ref + 30) | (image >= 100), image, 0)
            for image, ref in zip(images, self.reference)
        ]
        if not all(image.any() for image in filtered):
            return filtered
        # Either unfiltered detector pass can veto a conflicting pair.
        for boxes in proposals():
            if boxes[:, :, 0].min() >= COMPETING and all(
                self.foreground(box, image, ref)
                for eye, image, ref in zip(boxes, images, self.reference)
                for box in eye
            ):
                return None
        return filtered


class Tracker:
    def __init__(self, folder):
        self.background = DeskBackground()
        opts = ort.SessionOptions()
        opts.intra_op_num_threads = 1
        opts.inter_op_num_threads = 1
        self.detector, self.landmarks = (
            ort.InferenceSession(
                str(folder / f"grayscale_{tag}.onnx"),
                opts,
                providers=["CPUExecutionProvider"],
            )
            for tag in ["detection_160x160", "keypoint_jan18"]
        )

    @staticmethod
    def downsample(frame):
        # Restore square-pixel geometry by accounting for vertical binning.
        # Binning 4 columns by 2 rows produces a 160 x 120 detector input.
        if np.ptp(frame[1:-1]) < 8:
            return None
        small = frame.reshape(120, 2, 160, 4).mean((1, 3), dtype=np.float32)
        return np.pad(small, ((20, 20), (0, 0)))

    def locate(self, small, rotation):
        tensor = normalize(np.rot90(small, rotation))
        if tensor is None:
            return None
        outputs = self.detector.run(
            ["hand_exists", "cx", "cy", "size"], {"inputImg": tensor}
        )
        return np.column_stack([output[0] for output in outputs])

    def pose(self, crop, rotation, flip, prior):
        image, center, edge = crop
        tensor = normalize(image[:, ::-1] if flip else image)
        if tensor is None:
            return None
        keys = (
            prior_input(prior, center, edge, rotation, flip)
            if prior is not None
            else None
        )
        heat = self.landmarks.run(
            ["heatmap_xy"],
            {
                "inputImg": tensor,
                "lastKeypoints": keys
                if keys is not None
                else np.zeros((1, 42), np.float32),
                "useLastKeypoints": np.array([keys is not None], np.float32),
            },
        )[0][0]
        xy, confidence = peaks(heat)
        offsets = (xy / heat.shape[-1] - 0.5) * edge
        if flip:
            offsets[:, 0] *= -1
        return turn(offsets + center, -rotation) - [0, 80], confidence

    def stereo_boxes(self, small, rot, flip):
        left, right = (image[:, ::-1] for image in small) if flip else small
        a = self.locate(left, rot)
        if a is None or a[:, 0].max() < 0.4:
            return None
        b = self.locate(right, rot)
        return None if b is None else np.stack([a, b])

    def desk_proposals(self, small):
        for flip in (False, True):
            boxes = self.stereo_boxes(small, 0, flip)
            if boxes is not None:
                yield unmirror_boxes(boxes) if flip else boxes

    def detect_pair(self, small, rot, previous, *, filtered=False):
        detections = self.stereo_boxes(small, rot, False)
        if filtered and rot == 0:
            return filtered_boxes(
                detections, self.stereo_boxes(small, 0, True), previous
            )
        if detections is None:
            return None, None, False
        if rot == 0:
            # A native channel 1 track already has the desired crop. For
            # channel 0 retain the unreflected ambiguity and fallback checks.
            check = previous is None or previous[0] == (0, 0)
            reflected = (
                self.stereo_boxes(small, rot, True)
                if check and detections[:, :, 0].min(0).max() >= COMPETING
                else None
            )
            return native_boxes(detections, reflected, previous)
        slot, scores = choose_slot(detections, rot, previous)
        if scores.min() >= COMPETING:
            return None, None, True
        if filtered and slot is not None and previous is None:
            # A cropped sleeve can look like a hand entering sideways.
            # Mirror after rotation by rotating the reflection the other way.
            reflected = self.stereo_boxes(small, -rot, True)
            if reflected is None:
                return None, None, False
            alt, strength = choose_slot(unmirror_boxes(reflected), rot, None)
            if strength.min() >= COMPETING:
                return None, None, True
            if alt != slot:
                return None, None, False
        return slot, detections[:, slot] if slot is not None else None, False

    def estimate(self, eyes, rotations, calibration, previous=None):
        # Consider only a single matching detector slot seen by both eyes.
        self.ambiguous = False
        candidates = []
        raw_images = [self.downsample(eye) for eye in eyes]
        if any(image is None for image in raw_images):
            return None, None
        small = self.background.prepare(
            raw_images, lambda: self.desk_proposals(raw_images), previous is not None
        )
        if small is None:
            self.ambiguous = True
            return None, None
        filtered = small is not raw_images
        if filtered and not all(image.any() for image in small):
            return None, None
        for rot in rotations:
            slot, raw, self.ambiguous = self.detect_pair(
                small, rot, previous, filtered=filtered
            )
            if self.ambiguous:
                return None, None
            if slot is not None:
                score = raw[:, 0].min()
                candidates.append((score, rot, slot, raw))
                if rot == 0 and score >= CONFIDENT:
                    break
        if not candidates:
            return None, None
        score, rot, slot, raw = max(candidates, key=lambda x: x[0])

        boxes = align_boxes(raw, rot)
        priors = (None, None)
        if (
            previous is not None
            and previous[0] == (rot, slot)
            and nearby(boxes, rot, previous[4:6])
        ):
            priors = previous[4:6]

        def verify(proposal):
            return candidate_joints(proposal, calibration)

        def hypotheses(source, hints, scale):
            # Both mirror hypotheses use identical sample locations.
            crops = []
            for image, box in zip(eyes, source.copy()):
                box[3] *= scale
                _, cx, cy, size = box
                edge = np.clip(abs(size) * 640 * 1.60, 48, 620)
                center = np.array([cx + 1, cy + 1]) * 320
                crops.append(
                    (sample_crop(image, center, edge, rot, False), center, edge)
                )
            pairs = []
            for flip in (False, True):
                pair = [
                    self.pose(crop, rot, flip, hint) for crop, hint in zip(crops, hints)
                ]
                if all(v is not None for v in pair):
                    quality = np.minimum(pair[0][1], pair[1][1])
                    pairs.append(
                        (
                            (rot, slot),
                            score,
                            quality.mean(),
                            quality,
                            pair[0][0],
                            pair[1][0],
                        )
                    )
            return pairs

        result, coords = best_pair(hypotheses(boxes, priors, 1.0), verify, priors)
        # Refit a stretched digit without the temporal hint even when
        # the fingertips appear close together.
        if (
            calibration is not None
            and result is not None
            and score >= 0.8
            and result[2] >= 0.35
        ):
            scale = refit_scale(coords, hinted=priors[0] is not None)
            if scale is None:
                return result, coords
            alternative, retry = best_pair(
                hypotheses(raw, (None, None), scale), verify, priors
            )
            if coords is None and retry is None:
                alternative, retry = best_pair(
                    hypotheses(raw, (None, None), 1.10), verify, priors
                )
            if retry is not None and (coords is None or not unstable_depth(retry)):
                return alternative, retry
        return result, coords


def candidate_joints(result, calibration, rejected=None):
    def reject(reason):
        if rejected is not None:
            rejected[reason] += 1

    _, _, mean, quality, left, right = result
    # Keep weak landmarks observable as a paired detection, never as a pinch.
    if calibration is None:
        return reject("uncalibrated")
    if not (
        np.isfinite(quality).all() and mean >= 0.18 and quality[[0, 4, 8]].min() >= 0.13
    ):
        return reject("landmarks")
    if not all(np.all((p >= 0) & (p < [640, 480])) for p in (left, right)):
        return reject("outside")
    coords = triangulate(left, right, calibration)
    if coords is None:
        return reject("stereo")
    span = np.linalg.norm(coords[5] - coords[17])
    if not 30 < span < 120:
        return reject("span")
    if unstable_depth(coords, limit=1.25):
        return reject("anatomy")
    return coords


def run():
    import json

    lens = Path("lens.json")
    calibration = json.loads(lens.read_text()) if lens.exists() else None
    if calibration is None:
        print("Missing lens.json. Reporting paired detections only.", file=sys.stderr)
    tracker = Tracker(Path("."))
    track = Track()
    rejected = Counter()
    announced = False
    print("ready stereo-5", flush=True)
    while True:
        timestamp = sys.stdin.buffer.read(8)
        if not timestamp:
            if rejected:
                print(
                    "Rejected paired detections",
                    *[f"{reason}={count}" for reason, count in rejected.most_common()],
                    file=sys.stderr,
                )
            return
        if len(timestamp) != 8:
            raise ValueError("Incomplete capture timestamp")
        ms = int.from_bytes(timestamp, "little")
        previous = track.prior(ms)
        packet = sys.stdin.buffer.read(307200)
        rotations = range(4) if previous is None else [previous[0][0]]
        result, coords = tracker.estimate(
            stereo(packet), rotations, calibration, previous
        )
        if (
            not announced
            and tracker.background.remaining == 0
            and tracker.background.reference is not None
        ):
            print(
                "Stationary background filter active for this session", file=sys.stderr
            )
            announced = True
        if result is None:
            track.miss(tracker.ambiguous)
            print("ambiguous" if tracker.ambiguous else "none", flush=True)
            continue
        if coords is None and candidate_joints(result, calibration, rejected) is None:
            partial = track.partial(ms, result, calibration)
            if partial is not None:
                points, aiming = partial
                print("palm", track.identity, *points.ravel(), int(aiming), flush=True)
            elif (points := track.knuckles(ms, result, calibration)) is not None:
                print("knuckles", track.identity, *points.ravel(), flush=True)
            else:
                print("pair", flush=True)
            continue
        ratios = aperture(result[4], result[5]) if coords is not None else None
        if ratios is None:
            # Valid geometry can still reverse the palm in a single frame.
            rejected["orientation" if coords is None else "foreshortened"] += 1
            track.miss()
            print("pair", flush=True)
            continue
        identity = track.accept(ms, result, coords)
        print("xyz", identity, *coords.ravel(), *ratios, flush=True)


if __name__ == "__main__":
    try:
        run()
    except KeyboardInterrupt:
        pass

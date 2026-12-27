# Handrail stereo controls

On **ruin**, close other Handrail sessions and camera clients, then run the commands one at a time.

```sh
handrail --leap-probe
handrail-skeleton --seconds 30
```

1. Hold one hand palm down, centred about 20–30 cm above the Leap. Spread the fingers until **Ready to pinch** appears.
2. Bring thumb and index together, keeping the other fingers extended. Look for **Pinch candidate**. Keep touching for a moment, then open again to release and rearm.
3. Repeat while moving your wrist slightly. A short interruption may show **Position frozen** followed by **Pinch resumed**. The hold timer continues through recovery.
4. Take the hand away for half a second, then bring it back still pinched. The old gesture should be gone. Spread again to start another pinch.

The preview prints the estimated 3D gap in millimetres and the larger of the two camera views' gaps in palm lengths. These quantities can disagree when one fingertip partly obscures another. A candidate represents an intentional closing motion. It cannot establish physical contact. The preview emits no desktop input and saves no images. The older calibrated 2D pointer is separate.

The installed wrapper runs a local CPU worker with the models and lens parameters in `~/.local/share/handrail/mercury-37a8a81`. It uses Python packages currently in ruin's Nix store. A future store cleanup may require rebuilding that environment.

## Practice in the sandbox

Start with **Handrail Sandbox (Leap only)** on ruin. You can leave the Myo off. Choose **Handrail Sandbox (Myo + Leap)** to add the armband controls described below. Both launchers use gain 70 and run for two minutes. You can also start either mode or a replay from a graphical terminal.

```sh
handrail-skeleton --sandbox --gain 70
handrail-skeleton --sandbox --myo --gain 70
handrail-skeleton --sandbox --replay "$XDG_RUNTIME_DIR/handrail-pinch2.ir" --gain 70
```

The badge beside the prompt tells you which device to use. **LEAP** means the camera is watching your hand. **MYO** means the armband needs attention. **REPLAY** plays a recording with live controls off.

1. Spread one hand palm down about 20–30 cm above the Leap. Move your palm parallel to the camera to aim the white cursor at the mint puck. Try a short brisk sweep, then slow down for fine adjustments.
2. Pinch thumb and **index** together to grab. Keep the other fingers extended. Drag to the gold ring and open thumb and index to score. The target moves after each successful drop.
3. Between drags, curl your middle, ring and little fingers until **Pointer parked** appears. Bring your hand back over the centre of the camera, then spread to resume. Curling during a drag can release the puck.

**R** resets the board and gesture. **Esc** or closing the window stops the trial.

- Use `--gain` from 25 to 200 percent to adjust travel. For the tested desk orientation, decreasing camera X moves the cursor right and increasing camera Y moves it down. The sandbox and desktop mouse share this mapping. Use `--invert-x` to restore the previous horizontal direction or `--invert-y` to reverse vertical travel. Raising your hand changes depth and can disturb the fit.
- The window receives positions, clutch mode and practice results over a private pipe. It never receives infrared images. Playback uses the original capture times and cannot enable the Myo or desktop output. The interactive replay can run slowly on a busy CPU.

### Myo setup

On ruin, open **Handrail Sandbox (Myo + Leap)** or run `handrail-skeleton --sandbox --myo --gain 70`. The Myo enables the pointer and selects scroll mode. The Leap tracks all pointing, pinching and releasing. You can use the hand wearing the band for both devices.

1. Wear the unplugged armband, wake it and close other Myo apps. The first short pulse confirms connection. The pointer starts paused.
2. On the banded arm, quickly tap your thumb against your **middle fingertip** twice, then relax. Wait for **Myo engaged** and a short pulse. This is the [Myo double tap](https://www.cio.com/article/247234/thalmic-labs-myo-review-gesture-control-armband.html).
3. Spread over the Leap to aim. Pinch thumb and **index** to grab, then open to release. Hold either wave pose for 120 ms and move your open hand vertically to scroll. Relax and spread again to resume pointing.
4. Double-tap again to pause (medium pulse). A stale motion stream, lock, lost sync or disconnect also disarms the pointer. Always re-engage after a restart.

**Arm sync is separate from pointer engagement.** Try the double tap first if the band has stayed in place. If you see **Sync needed**, **Sync failed** or no pose after tapping, gently flex your wrist outward and hold until the band vibrates. Relax, then repeat the double tap. See the [archived Myo sync instructions](https://github.com/cpmpercussion/myo-to-osc/blob/master/README.md).

**Motion data only** means Handrail has fresh motion packets and has yet to see a pose or an arm sync report. **Receiving poses** means the band reported a gesture without repeating the sync event. Watch **Last pose** and the terminal while trying a fist and relaxing. If those register, try the double tap again with a relaxed hand between attempts.

Handrail reuses the saved Bluetooth address and the Leap's lens calibration. It stops the raw sensor streams on exit and avoids the [command that resets the onboard classifier](../../vendor/myohw.h#L194-L198). The band controls whether it retains arm sync across disconnection. Handrail never restores engagement from disk.

### Experimental COSMIC mouse

Only after testing both sandbox modes, try the next command on an empty workspace with a disposable window. The default config must contain the armband address. Stop other controllers first.

```sh
handrail-skeleton --desktop --myo --gain 70 --seconds 30
```

The command creates a real relative mouse and starts disarmed. Engagement uses the same clutch and optical rules as practice. Pinch and open for left click or hold and move to drag. **Releasing a button on loss can still commit a click or drop.** Disarm with a Myo double-tap and use Ctrl+C to exit. Physical mouse buttons, focus and compositor acceleration affect behavior. The `handrail --workspaces` pilot remains separate.

The controller verifies the pinned local, unlocked COSMIC Wayland session on seat0 at startup, before new presses and periodically during use. It rechecks the clutch and data age after verification. Session checks and event delivery are separate operations. If the controller stalls, the independent mouse owner attempts a button release after 180 ms without a heartbeat, then shuts down. Loss of control or Myo engagement also releases any held button. There is no keyboard injection in this path.

### Motion and validation

The wrist and four knuckles supply median displacement in two axes. A One Euro filter adapts to hand speed, with a 1.2 mm deadband. Two consecutive steps in the same direction can increase pointer travel. The multiplier rises from 1 at 125 mm/s to 2.2 at 225 mm/s, with a limit of 100 pixels per step and 3500 pixels per second. Slow corrections and scrolling stay linear.

Motion pauses while a pinch is being confirmed and at the first sign of opening. A sudden thumb retreat can pause motion without ending the drag. The controller resets the motion reference on grab, release, recovery and ownership changes so the next movement starts from the current hand position. The same integer deltas drive the practice cursor and the opt-in mouse.

Tests cover a full virtual pickup, frozen hold, resumed drag and scored release, along with interrupted control, delayed inference, partial output failure, a session change and a stalled output heartbeat. The moving recording was also replayed through the installed GTK window on an isolated Wayland output. New live hand movements, Myo recognition and real compositor delivery still need wearer validation.

## Optional guided recording and offline replay

**Only use `--record` if you want a file containing both infrared views and their surroundings.** Start with hands away. There is a three-second countdown, followed by eight four-second steps. Hold each pose until the next prompt. The terminal also shows what comes next.

```sh
trial="$XDG_RUNTIME_DIR/handrail-trial.ir"
handrail-skeleton --record "$trial"
handrail-skeleton --replay "$trial"
```

For a standalone `--record` command, choose a new filename each time. The recorder creates a private file with mode 0600 and refuses to overwrite it. Allow about 320 MiB of free space. Remove recordings when they're no longer needed. The example uses the user's temporary runtime directory. No upload is involved.

Replay uses the original timestamps, runs the same worker and gesture rules without opening the camera, and reports the duration of the recording. It does not measure live inference latency. Original 16-second trials use the same format. A `handrail-1` header specifies the device, geometry and stereo layout. Each frame stores the monotonic millisecond offset and sequence as two little-endian 64-bit integers, then 307,200 interleaved infrared bytes.

### Compare hands and retry a take

Close the sandbox. On ruin, run `handrail-record-hands`. From a checkout with `handrail-skeleton` on your path, run `bash tools/skeleton/handrail-record-hands.sh`. The helper uses Bash, flock and GNU coreutils. It saves two private 32-second stereo recordings under `$XDG_RUNTIME_DIR/handrail-hands`. Both views include the room around your hand. Allow about 1 GiB for two accepted takes and a replacement in progress.

1. Start with hands away. Press **Enter** to record the named hand, **S** to skip it or **Q** to quit. Keep the other hand outside the camera view. Use the same position and height on both sides.
2. After the take, press **Enter** to save it, **R** to discard it and retry that hand, or **Q** to discard it and quit. The previous file stays in place until the new recording completes and you accept it.
3. To retake just one side, run `handrail-record-hands left` or `handrail-record-hands right`. After an interruption, run the same command again.

```sh
handrail-skeleton --replay "$XDG_RUNTIME_DIR/handrail-hands/left.ir"
handrail-skeleton --replay "$XDG_RUNTIME_DIR/handrail-hands/right.ir"
```

Compare the timing and duration of all three holds. The same candidate count can hide a late pickup or an early release. Run `bash tools/skeleton/test_record_hands.sh` to check retry and replacement behaviour without a camera.

### Reproduce an interruption or change the hand orientation

On ruin, `handrail-check-replay` runs the installed tracker without opening the camera. It streams a transformed copy of a recording through a pipe. The original file and camera calibration stay unchanged.

```sh
take="$XDG_RUNTIME_DIR/handrail-hands/right.ir"
handrail-check-replay "$take"
handrail-check-replay "$take" --mirror
handrail-check-replay "$take" --blank-ms 27870
```

`--mirror` reflects both images horizontally, exchanges the two eyes and reflects their calibration to preserve stereo depth. `--blank-ms` replaces the first pair at or after the requested time with a black frame. Combine the flags to test both at once. The helper reports the actual capture timestamp. From a checkout, use `python3 -B tools/skeleton/check_replay.py "$take" --lab "$lab" --preview target/release/examples/leap_skeleton` in the worker's Python environment and append the same flags.

## Reading the results

| Result                           | Interpretation                                                                                            |
| -------------------------------- | --------------------------------------------------------------------------------------------------------- |
| Few processed pairs              | Check the probe first. Inference skips frames while busy.                                                 |
| Few paired detections            | The two eyes must agree on a detector slot. Centre one hand and try changing its distance or orientation. |
| `uncalibrated`                   | The model directory lacks lens.json.                                                                      |
| `landmarks`                      | The joint peaks are too weak, including at the wrist or fingertips needed for a pinch.                    |
| `outside`                        | At least one joint fell off an image.                                                                     |
| `stereo`                         | Rays disagree vertically or imply implausible depth.                                                      |
| `span`                           | Width across the four fingers is implausible.                                                             |
| `anatomy`                        | A short thumb or index segment exceeds 1.25 times the palm width.                                         |
| `orientation`                    | Both eyes show a sudden reversal of the tracked knuckle order.                                            |
| `foreshortened`                  | The wrist and middle knuckle are too close in an image to estimate hand scale.                            |
| Usable skeleton                  | All 21 positions passed geometry checks and the sample was fresh.                                         |
| Position frozen                  | A held pinch lost reliable tracking. Position updates stop during the search.                             |
| Pinch resumed                    | Two fresh observations matched the old pinch. This continues one candidate.                               |
| Pinch cancelled or Tracking lost | The gesture is cleared. Spread again to rearm.                                                            |

## Holding a pinch while moving

The tracker measures new landmarks in both images for every accepted sample. It gives the model a hint from the last verified hand when the same detector slot stays nearby in both views. The worker transforms the previous positions into the new crop, including rotation and reflection. When the track is lost, time goes backwards, or the gap exceeds 100 ms, that hint expires. A weak second proposal cannot claim an existing track. Competing strong detections block acquisition.

For the unrotated desk view, the worker compares detector boxes from the original and horizontally flipped images. When they agree on the same palm, it uses the same detector output channel for either hand and transforms the boxes back to camera coordinates. An established track already using that channel needs only one pass. The tracker rejects competing hands. It can ignore a second region on an existing track only if the region fails stereo alignment and the other pass strongly supports the original palm with no matching competitor.

Both views share the crop height and scale, preserving horizontal disparity for depth. With a recent fit the knuckles must keep a consistent order in both eyes unless the palm turns edge-on. A stretched thumb or index segment can trigger a fresh fit without a hint. On reacquisition the worker can widen the crop to include more of the hand. A severely stretched segment invalidates that fit.

Both eyes must see extended fingers and an opening of at least 0.85 palm lengths for 60 ms to arm. Closing requires at least two other fingers extended in each view and 40 ms of agreement. One palm length runs from the wrist to the middle knuckle.

| Closure cue                   | Maximum thumb–index gap in either eye | Maximum thumb–index knuckle distance | Maximum 3D tip gap |
| ----------------------------- | ------------------------------------: | -----------------------------------: | -----------------: |
| Standard                      |                            0.62 palms |                           0.55 palms |              65 mm |
| Rotated thumb with close tips |                            0.25 palms |                           0.70 palms |              24 mm |

The preview now reports the hold duration and distinguishes a release from a tracking reset. A clear opening in both eyes releases immediately. A wide gap in either eye or a loss of finger extension takes 50 ms to confirm. A partial opening takes 120 ms. Conflicting depth alone needs 180 ms. These durations apply only to fresh, valid observations of the same hand. The millimetre estimate still jumps when fingertips overlap, so use the printed gesture state to judge a hold.

## Recovering a held pinch

Only an established optical pinch can survive a brief tracking gap. A missed pair clears any partial attempt to arm or start a pinch. When a hold loses a frame or capture skips more than 100 ms, the preview pauses position updates. It makes no movement prediction and counts neither missing frames nor the first provisional match as usable.

The worker searches afresh without a stale landmark hint. Both returning observations must match the same pre-loss detector orientation and slot. It checks the median displacement of the wrist and four knuckles in 3D and in each camera view. Displacement is limited to three quarters of the old palm width, capped at 45 mm in space and 40 pixels per view. Palm width can change by up to 30%. This geometry is a heuristic. A similar hand in the same location could still fool it.

Both fresh observations must show the extended fingers and a closed pinch within **200 ms of the last reliable closure**. A clear opening, competing strong detections, a different track, a stale skeleton or expiry cancels the hold. A tight projected pinch with conflicting depth can preserve the old deadline. So can a single borderline view immediately after reliable closure, provided the thumb is still tucked and the other fingers remain extended. The cursor pauses during that borderline view. Neither case extends the deadline or counts toward confirming a return. The two returns must be at most 100 ms apart. A successful return preserves the original start time and adds one recovery to the summary.

Live mode includes inference time in the deadline. Replay uses the saved capture clock. The controller polls the clock and clutch during capture and inference waits. An expired hold cancels even if no further camera frame arrives. The independent desktop watchdog protects against a stalled controller.

## Replay results on ruin

### Orientation and recovery

The two labelled trials each contained three holds. Compare the original and reflected views at the same capture timestamps. For the final hold, try dropping one stereo pair at 26800, 27870 and 27970 ms in separate replays. A successful run should show **Pinch resumed**, with no extra grab or early release. These timestamps refer to the development recordings and will vary after a retake.

All four tuning recordings produced three pinch candidates each, both as recorded and reflected. On the moving trial, the second reflected hold increased from 0.44 s to 4.06 s, matching the original. The anatomy check rejected one extra frame between holds, leaving 658 of 868 usable on the original take.

All 12 one-frame interruptions above resumed within 108–111 ms in the labelled clips, with the same eventual release times. One right-hand scenario needed another brief pause when the fitted knuckles reversed. A separate 340 ms blackout and an open hand on return both cancelled the hold. Trials starting closed, with one eye blank or with swapped eyes produced no pinches. These are offline measurements on a small tuning set. They do not measure end-to-end latency or establish equal performance on new hands.

### Earlier tracking and release measurements

The following results predate the orientation and anatomy checks.

The second guided recording included hand movement during and between pinches. Run the following while these private samples are still in the runtime directory.

```sh
handrail-skeleton --replay "$XDG_RUNTIME_DIR/handrail-pinch.ir"
handrail-skeleton --replay "$XDG_RUNTIME_DIR/handrail-pinch2.ir"
```

| Recording                      | Usable frames before | Usable frames after | Pinch candidates after |
| ------------------------------ | -------------------: | ------------------: | ---------------------: |
| First take, 16 s               |            338 / 432 |           338 / 432 |                      3 |
| Moving hand, 32 s              |            632 / 868 |           659 / 868 |                      3 |
| Moving hand, every other frame |                    — |           330 / 434 |                      3 |

The totals include deliberate empty-camera periods. The moving take had 21 losses followed by reacquisition before the final withdrawal. The updated tracker kept a single continuous track from 5.20 to 29.53 seconds and released on each opening. The three holds ran from 9.51 to 13.97 s, 16.81 to 20.87 s and 24.85 to 29.06 s. A separate 118-frame stress test started closed and included left and right camera occlusion and swapped views. It produced zero candidates.

At gain 70, the cursor travelled 6.1, 0 and 11.9 pixels in the final 120 ms of the three moving-hand pinches before release stabilization. Replaying the same tracked joints with stabilization gave 0, 0 and 1 pixel. All three release times stayed the same. These are measurements on the tuning sample. A deliberate last-moment correction can also contribute to that distance.

### Deliberate interruptions

These tests streamed altered frames directly to offline replay on ruin. The source files stayed unchanged. The five short gaps below all resumed without another pinch candidate and released at the original times. Each window includes the start and excludes the end.

| Take   | Interval in ms | Interruption                   |
| ------ | -------------- | ------------------------------ |
| First  | 5650–5720      | Both views blank               |
| First  | 6190–6230      | Left view blank                |
| Moving | 10620–10690    | Right view blank               |
| Moving | 11890–11950    | Both views blank               |
| Moving | 12860–12930    | Skip frames, retain timestamps |

For a wider check, blank both views for 68 ms in separate replays of the moving take. Each clip starts at the indicated capture time and runs until 350 ms after the interruption starts.

| Clip start in ms | Resumed at these interruption starts in ms | Cancelled at these starts in ms |
| ---------------- | ------------------------------------------ | ------------------------------- |
| 8720             | 10120, 11350, 12280, 13300                 | —                               |
| 15700            | 19020                                      | 17200, 18100, 20250             |
| 23700            | 25250, 26230, 28400                        | 27100                           |

That gives 13 recoveries in 17 short interruptions. The four misses involved displacement, unreliable depth or insufficient fresh observations before expiry. Separate trials with a 340 ms blackout, an open hand on return and an abrupt 50-pixel shift all cancelled the old hold.

Both takes informed the changes. The results measure replay behavior only. Before connecting clicks, check natural movement, reaching, typing, other fingers, lighting changes and different wrist angles on new live trials. Measure misses and unintentional candidates separately.

## Reproduce from the repository root

Use the project's Rust build environment, Git LFS, Python with NumPy and ONNX Runtime, and the original f182:0003 camera. On ruin the worker ran under Python 3.14 with NumPy 2.5.4 and ONNX Runtime 1.27.1. Create a separate model directory for a new setup.

```sh
set -eu
umask 077
lab="$HOME/.local/share/handrail/mercury-test"
GIT_LFS_SKIP_SMUDGE=1 git clone https://gitlab.freedesktop.org/monado/utilities/hand-tracking-models.git "$lab"
git -C "$lab" lfs install --local
GIT_LFS_SKIP_SMUDGE=1 git -C "$lab" checkout 37a8a81bc8f433ac6cbdf2471909d2bac74beca1
git -C "$lab" lfs pull -I 'grayscale_detection_160x160.onnx,grayscale_keypoint_jan18.onnx'
(cd "$lab" && sha256sum -c - <<'SUMS'
1f1a039a266e13dc186bb884430ebd9c8216bdda680ab08a533d4c671f27ed36  grayscale_detection_160x160.onnx
40c0daa598cedb993b54fff17685231b7465d6db342656c401b01c2029efd1d5  grayscale_keypoint_jan18.onnx
SUMS
)
cp tools/skeleton/mercury.py tools/skeleton/sandbox.py "$lab/"
(cd tools/skeleton && python3 -B -m unittest test_mercury calibration)
cargo test --locked --example leap_skeleton
cargo run --locked --release --example leap_skeleton -- --lab "$lab" --seconds 20
```

The visual window also needs GTK 4, PyGObject with Cairo support and Pycairo in the same Python environment, with GI typelibs matching the installed GTK and GLib. Run `(cd tools/skeleton && python3 -B -m unittest test_sandbox)` for the window drawing tests. Add `--sandbox` to the example invocation to open the practice window.

Without calibration the last command can only show paired detections. On ruin reuse its existing directory for this particular camera by passing `--lab "$HOME/.local/share/handrail/mercury-37a8a81"` or use the installed wrapper.

## Read calibration on a different unit

Lens data is per camera. Stop all camera clients first. With one original Leap attached, try the normal V4L2 controls. Use the same shell and lab directory as above.

```sh
(cd tools/skeleton && python3 -B -c 'import calibration,json; print(json.dumps(calibration.read_calibration()))') > "$lab/lens.json.new" && mv "$lab/lens.json.new" "$lab/lens.json"
```

On ruin the kernel returned a constant 76 for saturation, similar to [LeapUVC issue 13](https://github.com/leapmotion/leapuvc/issues/13). In that case use the fallback below with libusb development headers and access to the specific USB device. It briefly detaches the kernel driver from the camera control interface, reads the selectors twice in opposite directions, restores the selector and releases the interface. Do not run this during capture. Check the camera is back afterwards. No firmware update is involved.

```sh
set -eu
umask 077
node=/dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index0
usb=/sys/class/video4linux/$(basename "$(readlink -f "$node")")/device/..
test "$(cat "$usb/idVendor"):$(cat "$usb/idProduct")" = f182:0003
cc -O2 -Wall -Wextra -o "$lab/read_calibration" tools/skeleton/read_calibration.c $(pkg-config --cflags --libs libusb-1.0)
"$lab/read_calibration" "$(cat "$usb/busnum")" "$(cat "$usb/devnum")" > "$lab/lens-record"
(cd tools/skeleton && python3 -B -c 'import calibration,json,sys; print(json.dumps(calibration.decode_calibration(sys.stdin.buffer.read())))') < "$lab/lens-record" > "$lab/lens.json.new"
mv "$lab/lens.json.new" "$lab/lens.json"
rm "$lab/lens-record"
```

The reader checks agreement and plausible intrinsics. It does not validate a vendor checksum. The unit on ruin returned a 40 mm baseline and focal lengths around 143 pixels at a 640 × 480 reference size. The inverse lens model in [mercury.py](mercury.py) is experimental. Test known distances and orientations before treating any position as accurate.

## Design and sources

[The Rust example](../../examples/leap_skeleton.rs) accepts only complete stereo frames and passes a new frame over a private pipe when the worker is ready. The Rust example and Python worker must be updated together. Their private `stereo-3` protocol passes capture time before the pixels and distinguishes competing hands from ordinary misses. The recording format is unchanged. Python separates the interleaved infrared views, searches four orientations, tests mirrored crops and triangulates landmarks. [The preview state machine](hand.rs) uses capture time and a single hand identity. The 2D pointer path is separate.

The camera control layout is described in [LeapUVC](https://github.com/leapmotion/leapuvc/blob/master/Python/leapuvc.py). The tracker uses [Collabora and Monado's Mercury models](https://gitlab.freedesktop.org/monado/utilities/hand-tracking-models) with reference to [Monado's model code](https://gitlab.freedesktop.org/monado/monado/-/blob/main/src/xrt/tracking/hand/mercury/hg_model.cpp) and [OpenLeap's desk-camera experiments](https://github.com/julianjc84/OpenLeap/blob/dd7ccdc4a88df313645f69a230aad094d33566ee/tracking/FINDINGS.md). The desk view differs from the head-mounted perspective the models were designed for. This experiment uses its own crop and stereo geometry. Model files and proprietary software are excluded from this repository.

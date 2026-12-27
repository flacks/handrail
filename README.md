# Handrail

Handrail connects a Myo armband and a first-generation Leap Motion Controller to Linux. Use a hand to aim, pinch to drag, and open to release. An optional Myo double tap enables the pointer, and a wave switches to scrolling. The experimental desktop controls target COSMIC on Wayland.

Start with the [stereo setup and calibration guide](tools/skeleton/README.md#reproduce-from-the-repository-root) to try the sandbox without sending desktop input. The examples below use `ruin`, the development machine. There, `handrail-skeleton` wraps the `leap_skeleton` example with its model directory and Python environment. On another machine, use the example command from the guide and append the same flags. Run one controller at a time.

## Try it on ruin

For Myo tests, start with the armband unplugged, awake, on your forearm and disconnected from other clients. The Myo's USB interface supplies device metadata. These tests use Bluetooth for sensor data. The saved device address is already configured on ruin. Stop each test before starting the next.

| Terminal command                              | What happens                                                                                                                                                                                                                               |
| --------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `handrail --myo-probe`                        | Read the firmware and active classifier, then count packets on four EMG feeds, the IMU and the classifier for five seconds.                                                                                                                |
| `handrail --myo-compare`                      | For 30 seconds, compare muscle activity with the band's pose reports. Relax until READY. Spread, relax, make a fist, relax, then repeat.                                                                                                   |
| `handrail --workspaces preview`               | Log the proposed workspace action and feel the haptic feedback. Also available as **Handrail Workspace Preview** in the app launcher.                                                                                                      |
| `handrail --leap-probe`                       | Measure actual stereo frame arrivals, incomplete images, gaps and brightness in both eyes.                                                                                                                                                 |
| `handrail-skeleton --sandbox --gain 70`       | Practice aiming, grabbing and dropping in **Handrail Sandbox (Leap only)**. No armband needed.                                                                                                                                             |
| `handrail-skeleton --sandbox --myo --gain 70` | Practice engaging and scrolling in **Handrail Sandbox (Myo + Leap)**.                                                                                                                                                                      |
| `handrail-skeleton --seconds 20`              | Run the experimental [open stereo tracker](tools/skeleton/README.md). Spread until **Ready to pinch**, touch thumb to index with the other fingers extended, then open again. Resuming a held pinch takes two fresh matches within 200 ms. |

None of these commands emits mouse or keyboard events. They do not save camera images or raw EMG. **Ctrl+C** stops the current command. The Myo probes take the saved address or `--device`. The sandbox's `--myo` option reads the saved address from the default config. An absence of pose events can mean the arm is unsynced or the classifier is quiet.

The comparison uses the average absolute signal from each 16-byte packet, a two-second rest baseline, separate activation and release thresholds, and five high or eight low packets respectively. Losing a stream forces new calibration. It measures arrival times on the host. Activity can also come from typing and is insufficient to label a gesture. Only the stock classifier and motion pipeline are connected to workspace actions.

## Practice before using the desktop

Start with [Handrail Sandbox (Leap only)](tools/skeleton/README.md#practice-in-the-sandbox). Both launchers use gain 70. The badge next to the prompt names the device to use now.

1. **Leap** — Spread one hand over the camera. Aim the white circle at the mint puck. A short, brisk sweep covers more ground. Slow down for fine adjustments.
2. **Leap** — Pinch thumb and **index** together and keep them touching as you drag. Open them over the gold ring to drop.
3. **Between drags** — Curl your middle, ring and little fingers. When **Pointer parked** appears, move your hand back to the centre of the Leap and spread again.

Press **R** to reset or **Esc** to exit. With the camera in the tested desk orientation, moving right moves the cursor right. Use `--invert-x` or `--invert-y` only if that axis runs backwards on your setup.

In **Handrail Sandbox (Myo + Leap)**, the armband adds pause and scroll controls. The Leap still handles every grab and drop. The first pulse confirms the Bluetooth connection. **Myo paused** means the pointer is off. On the arm wearing the band, quickly tap your thumb against your **middle fingertip** twice, then relax. Wait for **Myo engaged** and a short pulse. Now spread over the Leap and pinch with thumb and **index**. Double-tap again to pause. Holding either wave pose turns vertical hand travel into scrolling.

Each launch requires a fresh double tap. Try it before repeating arm sync. If no poses appear or the band reports sync loss, follow the [Myo setup steps](tools/skeleton/README.md#myo-setup).

**Real input is opt-in.** Once you have checked the gestures in both practice modes, `handrail-skeleton --desktop --myo --gain 70 --seconds 30` enables a real virtual mouse for a short trial. Use a disposable window, keep physical mouse buttons up and stop with Ctrl+C. A pinch presses the left button immediately upon confirmation. Recovery failure releases it, which can complete a click or drop. Workspace shortcuts remain a separate controller. Run one controller at a time.

## Workspace gestures

1. Hold still for about half a second. Wait for **Myo ready. Spread your fingers to arm** after connection or arm sync.
2. Spread your fingers and pause until you feel the arming pulse. An initial connection pulse is separate.
3. Keep your fingers spread and make one brisk left or right sweep to switch workspaces. To carry the focused window, make a fist immediately after arming, hold it briefly, then sweep. An intervening rest cancels the gesture.
4. Relax to start again. A double tap stops the workspace controller. Use Ctrl+C if the classifier misses it.

The current settings require a 180 ms spread with a still sample, a sweep in a two-second window and 160 horizontal pointer units within 360 ms. A fist adds a 100 ms settling interval. These thresholds need wearer testing. A lost or stale motion stream, arm unsync, classifier lock or sync failure clears pending gestures.

**Live control is opt-in.** After checking both directions in preview, use a disposable workspace, release physical modifier keys, then run `handrail --workspaces live`. Focus a test window before trying carry. This command creates a virtual keyboard, checks for your active unlocked COSMIC session on seat0 at startup, periodically and before acting, and uses the [COSMIC workspace shortcuts](https://github.com/pop-os/cosmic-comp/blob/epoch-1.12.0/data/keybindings.ron). It issues Ctrl+Super+Left/Right for a switch and adds Shift for a window move. A successful key write cannot confirm the desktop action. Session checks and event injection are separate operations. Physical modifiers and focus changes can affect the result.

## Pointer trial

On ruin, the separate `~/.config/handrail/myo-pilot.toml` enables only the Myo, starts disabled, requires deliberate engagement and enables double-tap disable. The original `config.toml` is unchanged. To deliberately enable real mouse output, run the following in a terminal.

```sh
handrail --config ~/.config/handrail/myo-pilot.toml --ipc-socket none --enable-mouse
```

Spread to aim. Move directly from spread to a held fist to drag, then relax to release. A fist from idle cannot press the button with engagement required. Double tap disarms mouse mode in this profile. Ctrl+C stops the daemon. This ordinary pointer mode does not use the workspace controller's COSMIC session checks. Stop it before leaving the desktop.

The daemon fixes motion ownership at startup. Myo owns motion when enabled by default. Use `--leap-pointer` to select optical motion explicitly, or start with only Leap enabled. Complete the existing Leap calibration through the IPC client before optical pointing. When both are requested with optical motion, Myo controls engagement and buttons. Losing one source never switches an active drag to the other. The stereo controller uses a separate relative motion path. Only its explicit `--desktop --myo` mode creates a mouse.

## Development

The normal build and the installation on ruin both use `handrail`. No desktop service or NixOS switch is required to run the pilot.

```sh
cargo test --locked --lib --bin handrail --example leap_skeleton
cargo clippy --locked --lib --bin handrail --example leap_skeleton -- -D warnings
cargo build --locked --release --bin handrail --example leap_skeleton
```

In an active COSMIC session with access to `/dev/uinput`, this extra smoke test briefly registers an empty keyboard and checks the udev classification. It emits no keys.

```sh
cargo test --locked --bin handrail -- --ignored --exact workspaces::tests::cosmic_session_and_udev_keyboard_without_keypresses
```

See [the Blood checks](verification/README.md) for reduced gesture and source-loss state machines. Rust remains the hardware runtime. The models do not establish tracking reliability or prove equivalence to the runtime.

## License

Handrail is available under the [MIT License](LICENSE). The Myo protocol header and its translated definitions carry [Apache 2.0 notices](NOTICE). The stereo models are downloaded separately from their upstream project.

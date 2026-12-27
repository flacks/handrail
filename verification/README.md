# Handrail gesture models

Run these tests from this directory with Blood 0.0.24. The first command fetches the pinned [verify package](https://github.com/anomalyco/blood/blob/v0.0.24/pkg/verify/README.md). The tests use no sensors and send no desktop input.

```sh
blood pkg fetch
blood test
blood test --engine native
```

## Workspace mode

[workspace_tests.blood](workspace_tests.blood) abstracts the controller in [workspaces.rs](../src/workspaces.rs) and the gesture recognizer in [gestures.rs](../src/gestures.rs). A completed spread hold and a valid left or right sweep each count as one event. A fist before the sweep selects a window move. Disconnect includes disabling the source. A stale stream clears the gesture, and the next accepted pose represents fresh samples.

An independent monitor tracks connection, spread, hold and emitted command count. Each command requires a fresh hold and must enter the state that waits for rest. A second command is forbidden until rest or a stream reset. The checker explores all 15 reachable states and 133 transitions, including pose and motion events while offline. It fails on a deadlock, a violation, an incomplete search at the 128-state limit or any unreachable command.

## Historical mouse cases

[source_loss_tests.blood](source_loss_tests.blood) preserves the default mouse behavior from Handrail `889d369`. Two tests require counterexamples. An old fist hold could survive disconnect, and releasing only the button could leave the spread active. The third test checks that clearing both on loss satisfies both invariants across 7 states and 34 transitions. The historical model omits the newer requirement to engage before starting a drag.

These are finite models. Use the Rust tests for timer boundaries, actual gesture transitions, event ordering and keyboard write failures. Hardware and compositor behavior still need separate validation.

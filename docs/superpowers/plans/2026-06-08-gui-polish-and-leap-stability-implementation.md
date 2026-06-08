# GUI Polish and Leap Stability Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the Handrail Lab GUI stable, scannable, and comfortable during live calibration. Fix scrolling, layout jitter, typography, and Leap camera stutter.

**Architecture:** QML component polish (MarqueeText, layout spacing, scroll behavior, LeapPreview redesign) plus a Rust-side fix to keep the V4L2 capture stream persistent instead of reopening per frame.

**Tech Stack:** Qt 6 QML, CXX-Qt 0.8, Rust, v4l crate, NixOS deployment to `ruin`.

---

## File Structure

### New files

- `qml/Handrail/components/MarqueeText.qml` — reusable carousel label for long live text
- `qml/Handrail/components/TelemetryRow.qml` — compact fixed-width telemetry row for Leap instrument panel

### Modified files

- `qml/Handrail/Main.qml` — scroll behavior overhaul
- `qml/Handrail/Theme.qml` — add `separatorMargin` constant
- `qml/Handrail/pages/MissionControlPage.qml` — text casing audit, section grouping, separator spacing
- `qml/Handrail/components/LeapPreview.qml` — instrument panel redesign
- `qml/Handrail/components/MetricCard.qml` — fixed-width tabular value, compact mode
- `qml/Handrail/components/StatusChip.qml` — minimum width for stability
- `qml/Handrail/components/ScenarioCard.qml` — sentence case for description text
- `qml/Handrail/components/GestureBindings.qml` — separator spacing, text casing
- `qml/Handrail/pages/ScenarioLabPage.qml` — separator spacing, text casing
- `src/leap.rs` — persistent V4L2 stream in `LeapCapture`
- `src/gui/state.rs` — new regression tests for layout/typography changes

---

### Task 1: MarqueeText Component

**Files:**

- Create: `qml/Handrail/components/MarqueeText.qml`
- Test: `src/gui/state.rs` (regression test)

- [ ] **Step 1: Write the failing test**

Add to `src/gui/state.rs` in the `tests` module:

```rust
#[test]
fn marquee_text_component_exists_and_carousels() {
    let marquee = include_str!("../../qml/Handrail/components/MarqueeText.qml");
    assert!(marquee.contains("id: root"));
    assert!(marquee.contains("property string text:"));
    assert!(marquee.contains("overflowing"));
    assert!(marquee.contains("contentX"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `rtk nix develop -c cargo test --features gui marquee_text_component_exists_and_carousels`
Expected: FAIL — file does not exist.

- [ ] **Step 3: Create MarqueeText.qml**

```qml
import QtQuick
import QtQuick.Controls

Item {
    id: root

    property string text: ""
    property color color: Theme.text
    property int pixelSize: 13
    property int pauseDuration: 2000
    property int scrollDuration: 6000

    readonly property bool overflowing: label.contentWidth > root.width

    implicitHeight: label.implicitHeight
    clip: true

    Label {
        id: label
        text: root.text
        color: root.color
        font.pixelSize: root.pixelSize
        y: 0

        SequentialAnimation on x {
            running: root.overflowing && root.visible
            loops: Animation.Infinite
            PauseAnimation { duration: root.pauseDuration }
            NumberAnimation {
                from: 0
                to: -(label.contentWidth - root.width)
                duration: root.scrollDuration
                easing.type: Easing.InOutQuad
            }
            PauseAnimation { duration: root.pauseDuration }
            NumberAnimation {
                from: -(label.contentWidth - root.width)
                to: 0
                duration: root.scrollDuration
                easing.type: Easing.InOutQuad
            }
        }
    }

    ToolTip {
        visible: root.overflowing && mouseArea.containsMouse
        text: root.text
        delay: 400
    }

    MouseArea {
        id: mouseArea
        anchors.fill: parent
        hoverEnabled: true
    }
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `rtk nix develop -c cargo test --features gui marquee_text_component_exists_and_carousels`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
rtk git add qml/Handrail/components/MarqueeText.qml src/gui/state.rs
rtk git commit -m "feat: add MarqueeText carousel component"
```

---

### Task 2: TelemetryRow Component

**Files:**

- Create: `qml/Handrail/components/TelemetryRow.qml`
- Test: `src/gui/state.rs` (regression test)

- [ ] **Step 1: Write the failing test**

Add to `src/gui/state.rs` in the `tests` module:

```rust
#[test]
fn telemetry_row_component_exists_with_fixed_width() {
    let row = include_str!("../../qml/Handrail/components/TelemetryRow.qml");
    assert!(row.contains("property string label:"));
    assert!(row.contains("property string value:"));
    assert!(row.contains("implicitWidth"));
    assert!(row.contains("monospace"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `rtk nix develop -c cargo test --features gui telemetry_row_component_exists_with_fixed_width`
Expected: FAIL — file does not exist.

- [ ] **Step 3: Create TelemetryRow.qml**

```qml
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

RowLayout {
    id: root

    property string label: "Metric"
    property string value: "--"
    property color accent: Theme.cyan
    property int valueWidth: 90

    spacing: 8

    Rectangle {
        width: 3
        height: 14
        radius: 1.5
        color: root.accent
    }

    Label {
        text: root.label
        color: Theme.muted
        font.pixelSize: 11
        font.letterSpacing: 0.8
        Layout.fillWidth: true
    }

    Label {
        text: root.value
        color: Theme.text
        font.family: "monospace"
        font.pixelSize: 12
        horizontalAlignment: Text.AlignRight
        Layout.preferredWidth: root.valueWidth
        elide: Text.ElideRight
    }
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `rtk nix develop -c cargo test --features gui telemetry_row_component_exists_with_fixed_width`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
rtk git add qml/Handrail/components/TelemetryRow.qml src/gui/state.rs
rtk git commit -m "feat: add TelemetryRow compact metric component"
```

---

### Task 3: Theme Separator Margin Constant

**Files:**

- Modify: `qml/Handrail/Theme.qml`
- Test: `src/gui/state.rs` (regression test)

- [ ] **Step 1: Write the failing test**

Add to `src/gui/state.rs` in the `tests` module:

```rust
#[test]
fn theme_exposes_separator_margin_constant() {
    let theme = include_str!("../../qml/Handrail/Theme.qml");
    assert!(theme.contains("separatorMargin"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `rtk nix develop -c cargo test --features gui theme_exposes_separator_margin_constant`
Expected: FAIL — `separatorMargin` not found.

- [ ] **Step 3: Add separatorMargin to Theme.qml**

In `qml/Handrail/Theme.qml`, after the `radius` property, add:

```qml
readonly property int separatorMargin: 18
```

- [ ] **Step 4: Run test to verify it passes**

Run: `rtk nix develop -c cargo test --features gui theme_exposes_separator_margin_constant`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
rtk git add qml/Handrail/Theme.qml src/gui/state.rs
rtk git commit -m "feat: add Theme.separatorMargin constant"
```

---

### Task 4: Scroll Behavior Overhaul

**Files:**

- Modify: `qml/Handrail/Main.qml`
- Test: `src/gui/state.rs` (regression test)

- [ ] **Step 1: Write the failing test**

Add to `src/gui/state.rs` in the `tests` module:

```rust
#[test]
fn scroll_behavior_uses_input_aware_multipliers() {
    let main = include_str!("../../qml/Handrail/Main.qml");
    assert!(main.contains("angleStepPixels"));
    assert!(main.contains("pixelMultiplier"));
    assert!(main.contains("minimumPixelStep"));
    assert!(main.contains("maximumFlickVelocity"));
    assert!(main.contains("flickDeceleration"));
    assert!(main.contains("boundsBehavior: Flickable.StopAtBounds"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `rtk nix develop -c cargo test --features gui scroll_behavior_uses_input_aware_multipliers`
Expected: FAIL

- [ ] **Step 3: Replace ScrollView section in Main.qml**

Replace the entire `ScrollView { ... }` block (lines 22-97) with:

```qml
Flickable {
    id: flickable

    anchors.fill: parent
    contentWidth: Math.max(360, width)
    contentHeight: contentColumn.implicitHeight + 80
    boundsBehavior: Flickable.StopAtBounds
    maximumFlickVelocity: 9600
    flickDeceleration: 2400
    pixelAligned: true

    property real angleStepPixels: 300
    property real pixelMultiplier: 3.2
    property real minimumPixelStep: 28

    WheelHandler {
        target: null
        acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad | PointerDevice.AllDevices
        onWheel: event => {
            const maxY = Math.max(0, flickable.contentHeight - flickable.height)
            if (maxY <= 0) {
                return
            }
            let delta = 0
            if (event.pixelDelta.y !== 0) {
                delta = event.pixelDelta.y * flickable.pixelMultiplier
                if (Math.abs(delta) < flickable.minimumPixelStep) {
                    delta = flickable.minimumPixelStep * Math.sign(delta)
                }
            } else if (event.angleDelta.y !== 0) {
                delta = (event.angleDelta.y / 120) * flickable.angleStepPixels
            }
            if (delta === 0) {
                return
            }
            flickable.contentY = Math.max(0, Math.min(maxY, flickable.contentY - delta))
            event.accepted = true
        }
    }

    ColumnLayout {
        id: contentColumn
        width: Math.max(360, flickable.width)
        spacing: Theme.gap

        Loader {
            Layout.fillWidth: true
            Layout.margins: Math.max(12, Math.min(24, window.width * 0.025))
            sourceComponent: handrailModel.calibration_active ? calibrationComponent : missionComponent
        }

        Component {
            id: missionComponent
            MissionControlPage {
                appModel: handrailModel
                narrow: window.width < 620
                width: window.width
            }
        }

        Component {
            id: calibrationComponent
            CalibrationPage {
                appModel: handrailModel
                narrow: window.width < 620
                width: window.width
            }
        }

        Item {
            Layout.fillHeight: true
            Layout.minimumHeight: 8
        }

        Label {
            text: "Handrail Lab // Spatial Input Telemetry And Calibration Shell"
            color: Theme.muted
            opacity: 0.72
            font.pixelSize: 11
            font.letterSpacing: 1.2
            horizontalAlignment: Text.AlignRight
            Layout.fillWidth: true
            Layout.leftMargin: Math.max(12, Math.min(24, window.width * 0.025))
            Layout.rightMargin: Math.max(12, Math.min(24, window.width * 0.025))
            Layout.bottomMargin: 16
        }
    }
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `rtk nix develop -c cargo test --features gui scroll_behavior_uses_input_aware_multipliers`
Expected: PASS

- [ ] **Step 5: Run full GUI test suite**

Run: `rtk nix develop -c cargo test --features gui --lib`
Expected: All tests pass.

- [ ] **Step 6: Commit**

```bash
rtk git add qml/Handrail/Main.qml src/gui/state.rs
rtk git commit -m "fix: overhaul scroll behavior with input-aware multipliers"
```

---

### Task 5: Text Casing Audit

**Files:**

- Modify: `qml/Handrail/pages/MissionControlPage.qml`
- Modify: `qml/Handrail/components/LeapPreview.qml`
- Modify: `qml/Handrail/components/ScenarioCard.qml`
- Modify: `qml/Handrail/components/GestureBindings.qml`
- Modify: `qml/Handrail/pages/ScenarioLabPage.qml`
- Test: `src/gui/state.rs` (regression test)

- [ ] **Step 1: Write the failing test**

Add to `src/gui/state.rs` in the `tests` module:

```rust
#[test]
fn sentence_text_does_not_use_title_case_wrapping() {
    let mission = include_str!("../../qml/Handrail/pages/MissionControlPage.qml");
    let leap = include_str!("../../qml/Handrail/components/LeapPreview.qml");
    let scenario = include_str!("../../qml/Handrail/components/ScenarioCard.qml");
    let gestures = include_str!("../../qml/Handrail/components/GestureBindings.qml");
    let lab = include_str!("../../qml/Handrail/pages/ScenarioLabPage.qml");

    assert!(!mission.contains("Theme.titleCase(\"Myo: \""));
    assert!(!mission.contains("Theme.titleCase(\"Leap: \""));
    assert!(!leap.contains("Theme.titleCase(root.detectorSummary)"));
    assert!(!leap.contains("Theme.titleCase(root.absenceReason)"));
    assert!(!scenario.contains("Theme.titleCase(root.description)"));
    assert!(!gestures.contains("Theme.titleCase(\"Waiting"));
    assert!(!lab.contains("Theme.titleCase(\"Responsive"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `rtk nix develop -c cargo test --features gui sentence_text_does_not_use_title_case_wrapping`
Expected: FAIL — several assertions fail.

- [ ] **Step 3: Fix MissionControlPage.qml**

Replace:

```qml
text: Theme.titleCase("Myo: " + root.appModel.myo_message)
```

With:

```qml
text: "Myo: " + root.appModel.myo_message
```

Replace:

```qml
text: Theme.titleCase("Leap: " + root.appModel.leap_message)
```

With:

```qml
text: "Leap: " + root.appModel.leap_message
```

- [ ] **Step 4: Fix LeapPreview.qml**

Replace:

```qml
text: Theme.titleCase(root.detectorSummary)
```

With:

```qml
text: root.detectorSummary
```

Replace:

```qml
text: Theme.titleCase(root.absenceReason)
```

With:

```qml
text: root.absenceReason
```

- [ ] **Step 5: Fix ScenarioCard.qml**

Replace:

```qml
text: Theme.titleCase(root.status) + " / " + Theme.titleCase(root.detail)
```

With:

```qml
text: Theme.titleCase(root.status) + " — " + root.detail
```

- [ ] **Step 6: Fix GestureBindings.qml**

Replace:

```qml
text: "Waiting For Daemon Config Before Enabling Gesture Writes."
```

With:

```qml
text: "Waiting for daemon config before enabling gesture writes."
```

Replace:

```qml
text: "No Custom Pose Bindings Yet. Add The Last Observed Pose Or Enter A Firmware Hex Code."
```

With:

```qml
text: "No custom pose bindings yet. Add the last observed pose or enter a firmware hex code."
```

- [ ] **Step 7: Fix ScenarioLabPage.qml**

Replace:

```qml
text: "Responsive Cockpit Checks For Hand, Pointer, And Mode Behavior. Cards Update From Live Telemetry."
```

With:

```qml
text: "Responsive cockpit checks for hand, pointer, and mode behavior. Cards update from live telemetry."
```

Replace:

```qml
text: "No Scenario Telemetry Available Yet."
```

With:

```qml
text: "No scenario telemetry available yet."
```

- [ ] **Step 8: Run test to verify it passes**

Run: `rtk nix develop -c cargo test --features gui sentence_text_does_not_use_title_case_wrapping`
Expected: PASS

- [ ] **Step 9: Commit**

```bash
rtk git add qml/Handrail/pages/MissionControlPage.qml qml/Handrail/components/LeapPreview.qml qml/Handrail/components/ScenarioCard.qml qml/Handrail/components/GestureBindings.qml qml/Handrail/pages/ScenarioLabPage.qml src/gui/state.rs
rtk git commit -m "fix: use sentence case for full sentences, Title Case for statuses"
```

---

### Task 6: Separator and Section Spacing

**Files:**

- Modify: `qml/Handrail/components/GestureBindings.qml`
- Modify: `qml/Handrail/pages/ScenarioLabPage.qml`
- Modify: `qml/Handrail/pages/MissionControlPage.qml`
- Test: `src/gui/state.rs` (regression test)

- [ ] **Step 1: Write the failing test**

Add to `src/gui/state.rs` in the `tests` module:

```rust
#[test]
fn separators_use_theme_separator_margin() {
    let gestures = include_str!("../../qml/Handrail/components/GestureBindings.qml");
    let lab = include_str!("../../qml/Handrail/pages/ScenarioLabPage.qml");

    assert!(gestures.contains("Theme.separatorMargin"));
    assert!(lab.contains("Theme.separatorMargin"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `rtk nix develop -c cargo test --features gui separators_use_theme_separator_margin`
Expected: FAIL

- [ ] **Step 3: Fix GestureBindings.qml separator**

Replace the `separatorBlock` Item:

```qml
Item {
    id: separatorBlock
    Layout.fillWidth: true
    Layout.topMargin: 10
    Layout.bottomMargin: 10
    implicitHeight: 1
    ...
}
```

With:

```qml
Item {
    id: separatorBlock
    Layout.fillWidth: true
    Layout.topMargin: Theme.separatorMargin
    Layout.bottomMargin: Theme.separatorMargin
    implicitHeight: 1
    ...
}
```

- [ ] **Step 4: Fix ScenarioLabPage.qml top accent bar**

In `ScenarioLabPage.qml`, the top accent bar Rectangle (lines 44-51) currently sits flush at the top. Add spacing above the card content by increasing the `ColumnLayout` top spacing. Replace the background block:

```qml
background: Rectangle {
    radius: Theme.radius
    color: Theme.panel
    border.color: Theme.panelRaised
    border.width: 1

    Rectangle {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        height: 1
        color: Theme.cyan
        opacity: 0.45
    }
}
```

And in the parent `MissionControlPage.qml`, add `Layout.topMargin: Theme.separatorMargin` to the `ScenarioLabPage` instance:

```qml
ScenarioLabPage {
    appModel: root.appModel
    narrow: root.narrow
    Layout.topMargin: Theme.separatorMargin
}
```

- [ ] **Step 5: Run test to verify it passes**

Run: `rtk nix develop -c cargo test --features gui separators_use_theme_separator_margin`
Expected: PASS

- [ ] **Step 6: Commit**

```bash
rtk git add qml/Handrail/components/GestureBindings.qml qml/Handrail/pages/ScenarioLabPage.qml qml/Handrail/pages/MissionControlPage.qml src/gui/state.rs
rtk git commit -m "fix: use Theme.separatorMargin for consistent separator spacing"
```

---

### Task 7: LeapPreview Instrument Panel Redesign

**Files:**

- Modify: `qml/Handrail/components/LeapPreview.qml`
- Test: `src/gui/state.rs` (regression test)

- [ ] **Step 1: Write the failing test**

Add to `src/gui/state.rs` in the `tests` module:

```rust
#[test]
fn leap_preview_uses_instrument_panel_layout() {
    let leap = include_str!("../../qml/Handrail/components/LeapPreview.qml");

    assert!(leap.contains("TelemetryRow"));
    assert!(leap.contains("coverageBar"));
    assert!(leap.contains("confidenceBar"));
    assert!(!leap.contains("columns: 3"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `rtk nix develop -c cargo test --features gui leap_preview_uses_instrument_panel_layout`
Expected: FAIL

- [ ] **Step 3: Rewrite LeapPreview.qml**

Replace the entire file with:

```qml
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

Frame {
    id: root

    property string leftSource: ""
    property string rightSource: ""
    property string frameText: "Waiting"
    property string presenceText: "Unknown"
    property string centroidText: "--,--"
    property string absenceReason: "No Leap primitive detector frame yet"
    property string signalText: "------"
    property string coverageText: "---%"
    property string thresholdText: "---"
    property string detectorSummary: "No Leap primitive detector frame yet"

    Layout.fillWidth: true
    padding: 16

    background: Rectangle {
        radius: Theme.radius
        color: Theme.panel
        border.color: Qt.rgba(0.39, 0.95, 0.60, 0.22)
        border.width: 1
    }

    function coveragePercent() {
        const match = /(\d+(?:\.\d+)?)%/.exec(root.coverageText)
        return match ? parseFloat(match[1]) : 0
    }

    function confidencePercent() {
        const match = /(\d+(?:\.\d+)?)%/.exec(root.presenceText)
        return match ? parseFloat(match[1]) : 0
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 12

        RowLayout {
            Layout.fillWidth: true
            spacing: 10

            Label {
                text: "Leap Infrared Preview"
                color: Theme.text
                font.pixelSize: 18
                font.bold: true
                font.letterSpacing: 1.1
                Layout.fillWidth: true
            }

            StatusChip {
                text: root.presenceText.indexOf("present") >= 0 ? "Streaming" : "Idle"
                accent: root.presenceText.indexOf("present") >= 0 ? Theme.green : Theme.amber
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 10

            PreviewPane {
                imageSource: root.leftSource
                title: "LEFT"
            }

            PreviewPane {
                imageSource: root.rightSource
                title: "RIGHT"
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 16

            ColumnLayout {
                Layout.fillWidth: true
                Layout.preferredWidth: parent.width * 0.55
                spacing: 6

                RowLayout {
                    spacing: 8
                    Layout.fillWidth: true

                    Label {
                        text: "Coverage"
                        color: Theme.muted
                        font.pixelSize: 11
                        Layout.preferredWidth: 70
                    }

                    Rectangle {
                        id: coverageBar
                        Layout.fillWidth: true
                        height: 8
                        radius: 4
                        color: Theme.panelRaised

                        Rectangle {
                            width: parent.width * Math.max(0, Math.min(1, root.coveragePercent() / 100))
                            height: parent.height
                            radius: parent.radius
                            color: Theme.green
                            Behavior on width {
                                NumberAnimation { duration: 160; easing.type: Easing.OutCubic }
                            }
                        }
                    }
                }

                RowLayout {
                    spacing: 8
                    Layout.fillWidth: true

                    Label {
                        text: "Confidence"
                        color: Theme.muted
                        font.pixelSize: 11
                        Layout.preferredWidth: 70
                    }

                    Rectangle {
                        id: confidenceBar
                        Layout.fillWidth: true
                        height: 8
                        radius: 4
                        color: Theme.panelRaised

                        Rectangle {
                            width: parent.width * Math.max(0, Math.min(1, root.confidencePercent() / 100))
                            height: parent.height
                            radius: parent.radius
                            color: Theme.cyan
                            Behavior on width {
                                NumberAnimation { duration: 160; easing.type: Easing.OutCubic }
                            }
                        }
                    }
                }
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: 4

                TelemetryRow {
                    label: "Centroid"
                    value: root.centroidText
                    accent: Theme.green
                }

                TelemetryRow {
                    label: "Signal"
                    value: root.signalText
                    accent: Theme.cyan
                }

                TelemetryRow {
                    label: "Frame"
                    value: root.frameText
                    accent: Theme.cyan
                }

                TelemetryRow {
                    label: "Threshold"
                    value: root.thresholdText
                    accent: Theme.amber
                }
            }
        }

        MarqueeText {
            text: root.detectorSummary
            color: Theme.text
            pixelSize: 12
            Layout.fillWidth: true
        }

        MarqueeText {
            text: root.absenceReason
            color: Theme.muted
            pixelSize: 12
            Layout.fillWidth: true
        }
    }

    component PreviewPane: Item {
        required property string imageSource
        required property string title

        Layout.fillWidth: true
        Layout.preferredHeight: 132

        Rectangle {
            anchors.fill: parent
            radius: Theme.radius
            color: Theme.panelRaised
            border.color: Qt.rgba(0.35, 0.92, 1.0, 0.16)
            border.width: 1
        }

        Image {
            anchors.fill: parent
            anchors.margins: 8
            source: parent.imageSource
            cache: false
            fillMode: Image.PreserveAspectFit
            smooth: false
            visible: source !== ""
        }

        Label {
            anchors.centerIn: parent
            text: parent.imageSource === "" ? "Waiting for raw Leap preview" : parent.title
            color: parent.imageSource === "" ? Theme.muted : Theme.cyan
            font.pixelSize: 12
            font.letterSpacing: 1.0
        }
    }
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `rtk nix develop -c cargo test --features gui leap_preview_uses_instrument_panel_layout`
Expected: PASS

- [ ] **Step 5: Run full GUI test suite**

Run: `rtk nix develop -c cargo test --features gui --lib`
Expected: All tests pass.

- [ ] **Step 6: Commit**

```bash
rtk git add qml/Handrail/components/LeapPreview.qml src/gui/state.rs
rtk git commit -m "feat: redesign LeapPreview as instrument panel with compact telemetry"
```

---

### Task 8: MetricCard Fixed-Width Tabular Values

**Files:**

- Modify: `qml/Handrail/components/MetricCard.qml`
- Test: `src/gui/state.rs` (regression test)

- [ ] **Step 1: Write the failing test**

Add to `src/gui/state.rs` in the `tests` module:

```rust
#[test]
fn metric_card_uses_fixed_width_value() {
    let card = include_str!("../../qml/Handrail/components/MetricCard.qml");
    assert!(card.contains("Layout.preferredWidth") || card.contains("implicitWidth"));
    assert!(card.contains("monospace"));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `rtk nix develop -c cargo test --features gui metric_card_uses_fixed_width_value`
Expected: FAIL — current MetricCard uses `Layout.fillWidth: true` on value label.

- [ ] **Step 3: Update MetricCard.qml**

Replace the value Label (lines 50-58):

```qml
Label {
    text: root.value
    color: Theme.text
    font.family: "monospace"
    font.pixelSize: 24
    font.bold: true
    elide: Text.ElideRight
    Layout.fillWidth: true
}
```

With:

```qml
Label {
    text: root.value
    color: Theme.text
    font.family: "monospace"
    font.pixelSize: 20
    font.bold: true
    elide: Text.ElideRight
    Layout.fillWidth: true
    Layout.maximumWidth: 280

    ToolTip {
        visible: parent.truncated && mouseArea.containsMouse
        text: root.value
        delay: 400
    }

    MouseArea {
        id: mouseArea
        anchors.fill: parent
        hoverEnabled: true
    }
}
```

- [ ] **Step 4: Run test to verify it passes**

Run: `rtk nix develop -c cargo test --features gui metric_card_uses_fixed_width_value`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
rtk git add qml/Handrail/components/MetricCard.qml src/gui/state.rs
rtk git commit -m "fix: constrain MetricCard value width and add tooltip for overflow"
```

---

### Task 9: Leap V4L2 Persistent Stream

**Files:**

- Modify: `src/leap.rs:25-38` (LeapCapture struct and impl)
- Modify: `src/leap.rs:329-351` (keep `capture_once` only for explicit one-shot debug/test callers)
- Test: `src/leap.rs` (unit tests)

- [ ] **Step 1: Confirm the current root cause in code**

Inspect `src/leap.rs` and confirm `LeapCapture::next_frame()` calls `capture_once(&self.config)`. This is the code evidence that live capture reopens/reconfigures V4L2 for every GUI preview frame.

- [ ] **Step 2: Write the failing test**

Add to `src/leap.rs` in the `tests` module:

```rust
#[test]
fn leap_capture_keeps_stream_open_between_frames() {
    let source = include_str!("leap.rs");
    let start = source.find("impl LeapCapture").expect("LeapCapture impl exists");
    let capture_impl = &source[start..source.find("#[derive(Debug, Clone, Copy, PartialEq, Eq)]").expect("next section exists")];

    assert!(capture_impl.contains("stream: Stream"));
    assert!(capture_impl.contains("Stream::with_buffers"));
    assert!(capture_impl.contains(".stream"));
    assert!(capture_impl.contains(".next()"));
    assert!(!capture_impl.contains("capture_once(&self.config)"));
}
```

- [ ] **Step 3: Run test to verify it fails**

Run: `rtk nix develop -c cargo test --features gui leap_capture_keeps_stream_open_between_frames`
Expected: FAIL — current `LeapCapture` has no persistent `stream: Stream` and `next_frame()` still calls `capture_once(&self.config)`.

- [ ] **Step 4: Rewrite LeapCapture to hold persistent stream**

Replace the `LeapCapture` struct and its impl (lines 25-38) with:

```rust
pub struct LeapCapture {
    config: LeapConfig,
    stream: Stream,
    width: u32,
    height: u32,
}

impl LeapCapture {
    pub fn open(config: LeapConfig) -> Result<Self> {
        let dev = Device::with_path(&config.device_path)
            .with_context(|| format!("failed to open Leap V4L2 device {}", config.device_path))?;

        let mut fmt = dev.format().context("failed to read Leap V4L2 format")?;
        fmt.width = config.width;
        fmt.height = config.height;
        fmt.fourcc = FourCC::new(b"YUYV");
        let fmt = dev
            .set_format(&fmt)
            .context("failed to set Leap V4L2 format")?;

        let stream = Stream::with_buffers(&dev, Type::VideoCapture, 4)
            .context("failed to create Leap V4L2 mmap stream")?;

        Ok(Self {
            config,
            stream,
            width: fmt.width,
            height: fmt.height,
        })
    }

    pub fn next_frame(&mut self) -> Result<LeapFrame> {
        let (buf, meta) = self
            .stream
            .next()
            .context("failed to capture Leap V4L2 frame")?;

        Ok(LeapFrame {
            frame: meta.sequence as u64,
            width: self.width,
            height: self.height,
            bytes: valid_payload_bytes(buf, meta.bytesused),
        })
    }
}
```

- [ ] **Step 5: Run test to verify it passes**

Run: `rtk nix develop -c cargo test --features gui leap_capture_keeps_stream_open_between_frames`
Expected: PASS

- [ ] **Step 6: Run a local frame-delivery smoke check when a Leap device is present**

Run: `rtk nix develop -c cargo test --features gui leap_retry_delay_backs_off_after_failures valid_payload_bytes_clamps_bytesused_to_buffer_length`
Expected: PASS. If a Leap device is available locally, additionally run the daemon and confirm recent logs show monotonically advancing Leap frame numbers without repeated open/retry messages.

- [ ] **Step 7: Run full test suite**

Run: `rtk nix develop -c cargo test --features gui --lib`
Expected: All tests pass.

- [ ] **Step 8: Run GUI binary test**

Run: `rtk nix develop -c cargo test --features gui --bin handrail-gui`
Expected: All tests pass.

- [ ] **Step 9: Commit**

```bash
rtk git add src/leap.rs
rtk git commit -m "fix: keep V4L2 stream persistent across frames instead of reopening"
```

---

### Task 10: Final Verification and Deploy

**Files:** None (verification only)

- [ ] **Step 1: Run format check**

Run: `rtk nix develop -c cargo fmt -- --check`
Expected: No output, exit 0.

- [ ] **Step 2: Run full lib test suite**

Run: `rtk nix develop -c cargo test --features gui --lib`
Expected: All tests pass.

- [ ] **Step 3: Run GUI binary test**

Run: `rtk nix develop -c cargo test --features gui --bin handrail-gui`
Expected: All tests pass.

- [ ] **Step 4: Run offscreen smoke check**

Run: `rtk nix develop -c bash -lc 'QT_QPA_PLATFORM=offscreen timeout 5s cargo run --features gui --bin handrail-gui 2>&1 | tee /tmp/handrail-smoke.log; case "$(cat /tmp/handrail-smoke.log)" in *TypeError*|*ReferenceError*) exit 1;; esac'`
Expected: No QML errors in output.

- [ ] **Step 5: Remove .qmlls.ini if generated**

Run: `rtk rm -f .qmlls.ini`

- [ ] **Step 6: Push to origin/main**

Run: `rtk git push origin HEAD:main`

- [ ] **Step 7: Update NixOS flake lock**

In `/home/jean/Sources/nixos`:
Run: `rtk nix flake update handrail`

- [ ] **Step 8: Deploy to ruin**

Run: `rtk nixos-rebuild switch --flake .#ruin --target-host ruin --sudo`

- [ ] **Step 9: Verify services**

```bash
rtk ssh ruin systemctl --user is-active handrail.service
rtk ssh ruin systemctl --user is-active jkm-daemon.service
rtk ssh ruin readlink -f /run/current-system
```

Expected: Both `active`, new system path.

- [ ] **Step 10: Request UAT**

Report verification evidence and ask user to UAT on `ruin`.

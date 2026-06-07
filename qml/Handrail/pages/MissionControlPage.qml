import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app
import "../components"

ColumnLayout {
    id: root

    required property var appModel
    property bool narrow: false

    function optionIndex(options, value) {
        for (let i = 0; i < options.length; i++) {
            if (options[i].value === value) {
                return i
            }
        }
        return 0
    }

    readonly property var pointingModes: [
        { label: "Canvas Gyro", value: "canvas_gyro" },
        { label: "Canvas Gyro Auto-Level", value: "canvas_gyro_auto_level" },
        { label: "Air Pointer", value: "air_pointer" },
        { label: "Manual Gyro", value: "manual_gyro" }
    ]

    readonly property var gyroAxes: [
        { label: "Gyro X", value: "x" },
        { label: "Gyro Y", value: "y" },
        { label: "Gyro Z", value: "z" }
    ]

    spacing: Theme.gap

    GridLayout {
        Layout.fillWidth: true
        columns: root.narrow ? 1 : 3
        columnSpacing: Theme.gap
        rowSpacing: Theme.gap

        MetricCard {
            label: "IPC"
            value: root.appModel.connection_status
            accent: root.appModel.connected ? Theme.green : Theme.amber
        }

        MetricCard {
            label: "Myo"
            value: root.appModel.myo_state
            accent: root.appModel.myo_enabled ? Theme.cyan : Theme.amber
        }

        MetricCard {
            label: "Leap"
            value: root.appModel.leap_state
            accent: root.appModel.leap_enabled ? Theme.cyan : Theme.amber
        }
    }

    LeapPreview {
        leftSource: root.appModel.leap_preview_source_left
        rightSource: root.appModel.leap_preview_source_right
        frameText: root.appModel.leap_frame_text
        presenceText: root.appModel.leap_presence_text + " " + root.appModel.leap_confidence_text
        centroidText: root.appModel.leap_centroid_text
        absenceReason: root.appModel.leap_absence_reason
        signalText: root.appModel.leap_signal_text
        coverageText: root.appModel.leap_coverage_text
        thresholdText: root.appModel.leap_threshold_text
        detectorSummary: root.appModel.leap_detector_summary
    }

    GestureBindings {
        appModel: root.appModel
        narrow: root.narrow
    }

    ScenarioLabPage {
        appModel: root.appModel
        narrow: root.narrow
    }

    Frame {
        Layout.fillWidth: true
        padding: 16

        background: Rectangle {
            radius: Theme.radius
            color: Theme.panel
            border.color: Theme.panelRaised
            border.width: 1
        }

        ColumnLayout {
            anchors.fill: parent
            spacing: 14

            RowLayout {
                Layout.fillWidth: true
                spacing: 10

                StatusChip {
                    text: root.appModel.active_mode
                    accent: root.appModel.active_mode === "mouse" ? Theme.green : Theme.amber
                }

                Label {
                    text: root.appModel.battery_text === "--" ? "Myo battery --" : "Myo battery " + root.appModel.battery_text
                    color: Theme.muted
                    font.pixelSize: 13
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                }
            }

            GridLayout {
                Layout.fillWidth: true
                columns: root.narrow ? 1 : 3
                columnSpacing: 12
                rowSpacing: 12

                Button {
                    text: "Disabled"
                    highlighted: root.appModel.active_mode === "disabled"
                    Layout.fillWidth: true
                    implicitHeight: 44
                    onClicked: root.appModel.setMode("disabled")
                }

                Button {
                    text: "Mouse"
                    highlighted: root.appModel.active_mode === "mouse"
                    Layout.fillWidth: true
                    implicitHeight: 44
                    onClicked: root.appModel.setMode("mouse")
                }

                Button {
                    text: root.appModel.myo_enabled ? "Myo Off" : "Myo On"
                    enabled: root.appModel.config_loaded
                    opacity: enabled ? 1.0 : 0.45
                    Layout.fillWidth: true
                    implicitHeight: 44
                    onClicked: root.appModel.setSourceEnabled("myo", !root.appModel.myo_enabled)
                }

                Button {
                    text: root.appModel.leap_enabled ? "Leap Off" : "Leap On"
                    enabled: root.appModel.config_loaded
                    opacity: enabled ? 1.0 : 0.45
                    Layout.fillWidth: true
                    implicitHeight: 44
                    onClicked: root.appModel.setSourceEnabled("leap", !root.appModel.leap_enabled)
                }

                Button {
                    text: "Recenter / Capture Roll"
                    Layout.fillWidth: true
                    implicitHeight: 44
                    onClicked: root.appModel.recenter()
                }

                Button {
                    text: "Save"
                    enabled: root.appModel.config_loaded
                    opacity: enabled ? 1.0 : 0.45
                    Layout.fillWidth: true
                    implicitHeight: 44
                    onClicked: root.appModel.saveConfig()
                }

                Button {
                    text: "Reset Defaults"
                    enabled: root.appModel.config_loaded
                    opacity: enabled ? 1.0 : 0.45
                    Layout.fillWidth: true
                    implicitHeight: 44
                    onClicked: root.appModel.resetDefaults()
                }

                Button {
                    text: "Start Calibration"
                    enabled: root.appModel.config_loaded
                    opacity: enabled ? 1.0 : 0.45
                    Layout.fillWidth: true
                    implicitHeight: 44
                    onClicked: root.appModel.startCalibration()
                }
            }

            GridLayout {
                Layout.fillWidth: true
                columns: root.narrow ? 1 : 2
                columnSpacing: 12
                rowSpacing: 12

                Label {
                    text: "Myo: " + root.appModel.myo_message
                    color: Theme.muted
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }

                Label {
                    text: "Leap: " + root.appModel.leap_message
                    color: Theme.muted
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }
        }
    }

    Frame {
        Layout.fillWidth: true
        padding: 16

        background: Rectangle {
            radius: Theme.radius
            color: Theme.panel
            border.color: Theme.panelRaised
            border.width: 1
        }

        ColumnLayout {
            anchors.fill: parent
            spacing: 14

            RowLayout {
                Layout.fillWidth: true
                spacing: 10

                Label {
                    text: "MYO POINTER LAB"
                    color: Theme.text
                    font.pixelSize: 18
                    font.bold: true
                    font.letterSpacing: 1.1
                    Layout.fillWidth: true
                }

                StatusChip {
                    text: root.appModel.pointing_mode
                    accent: root.appModel.roll_captured ? Theme.green : Theme.amber
                }
            }

            Label {
                visible: !root.appModel.config_loaded
                text: "Waiting for daemon config before enabling pointer tuning."
                color: Theme.amber
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }

            GridLayout {
                Layout.fillWidth: true
                columns: root.narrow ? 1 : 2
                columnSpacing: 12
                rowSpacing: 12
                enabled: root.appModel.config_loaded
                opacity: enabled ? 1.0 : 0.45

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 6

                    Label {
                        text: "Pointing Mode"
                        color: Theme.muted
                        font.pixelSize: 12
                    }

                    ComboBox {
                        Layout.fillWidth: true
                        model: root.pointingModes
                        textRole: "label"
                        currentIndex: root.optionIndex(root.pointingModes, root.appModel.pointing_mode)
                        onActivated: root.appModel.setPointingMode(root.pointingModes[currentIndex].value)
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 6

                    Label {
                        text: "Gyro X Axis"
                        color: Theme.muted
                        font.pixelSize: 12
                    }

                    ComboBox {
                        Layout.fillWidth: true
                        model: root.gyroAxes
                        textRole: "label"
                        currentIndex: root.optionIndex(root.gyroAxes, root.appModel.gyro_x_axis)
                        onActivated: root.appModel.setGyroXAxis(root.gyroAxes[currentIndex].value)
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 6

                    Label {
                        text: "Gyro Y Axis"
                        color: Theme.muted
                        font.pixelSize: 12
                    }

                    ComboBox {
                        Layout.fillWidth: true
                        model: root.gyroAxes
                        textRole: "label"
                        currentIndex: root.optionIndex(root.gyroAxes, root.appModel.gyro_y_axis)
                        onActivated: root.appModel.setGyroYAxis(root.gyroAxes[currentIndex].value)
                    }
                }

                CheckBox {
                    text: "Invert X"
                    checked: root.appModel.gyro_invert_x
                    Layout.fillWidth: true
                    onClicked: root.appModel.setGyroInvertX(checked)
                }

                CheckBox {
                    text: "Invert Y"
                    checked: root.appModel.gyro_invert_y
                    Layout.fillWidth: true
                    onClicked: root.appModel.setGyroInvertY(checked)
                }

                FineSlider {
                    label: "Gain X"
                    value: root.appModel.gyro_gain_x
                    from: 0.25
                    to: 4.0
                    stepSize: 0.05
                    onCommitted: value => root.appModel.commitGyroGainX(value)
                }

                FineSlider {
                    label: "Gain Y"
                    value: root.appModel.gyro_gain_y
                    from: 0.25
                    to: 4.0
                    stepSize: 0.05
                    onCommitted: value => root.appModel.commitGyroGainY(value)
                }

                FineSlider {
                    label: "Skew X From Y"
                    value: root.appModel.gyro_skew_x_from_y
                    from: -1.0
                    to: 1.0
                    stepSize: 0.05
                    onCommitted: value => root.appModel.commitGyroSkewXFromY(value)
                }

                FineSlider {
                    label: "Skew Y From X"
                    value: root.appModel.gyro_skew_y_from_x
                    from: -1.0
                    to: 1.0
                    stepSize: 0.05
                    onCommitted: value => root.appModel.commitGyroSkewYFromX(value)
                }

                FineSlider {
                    label: "Speed"
                    value: root.appModel.sensitivity
                    from: 0.02
                    to: 0.60
                    stepSize: 0.01
                    onCommitted: value => root.appModel.commitSensitivity(value)
                }

                FineSlider {
                    label: "Deadzone"
                    value: root.appModel.deadzone
                    from: 0
                    to: 80
                    stepSize: 1
                    onCommitted: value => root.appModel.commitDeadzone(value)
                }

                FineSlider {
                    label: "Sharpness"
                    value: root.appModel.sharpness
                    from: 1.0
                    to: 2.2
                    stepSize: 0.01
                    onCommitted: value => root.appModel.commitSharpness(value)
                }

                FineSlider {
                    label: "Smoothness"
                    value: root.appModel.smoothness
                    from: 0.05
                    to: 3.0
                    stepSize: 0.05
                    onCommitted: value => root.appModel.commitSmoothness(value)
                }

                FineSlider {
                    label: "Fast-Move Responsiveness"
                    value: root.appModel.fast_move_responsiveness
                    from: 0
                    to: 0.40
                    stepSize: 0.01
                    onCommitted: value => root.appModel.commitFastMoveResponsiveness(value)
                }

                FineSlider {
                    label: "Max Step"
                    value: root.appModel.max_step
                    from: 10
                    to: 180
                    stepSize: 1
                    onCommitted: value => root.appModel.commitMaxStep(value)
                }
            }

            GridLayout {
                Layout.fillWidth: true
                columns: root.narrow ? 1 : 3
                columnSpacing: 12
                rowSpacing: 12

                MetricCard {
                    label: "Gyro"
                    value: root.appModel.gyro_text
                    accent: Theme.cyan
                }

                MetricCard {
                    label: "Accel"
                    value: root.appModel.accel_text
                    accent: Theme.cyan
                }

                MetricCard {
                    label: "Quaternion"
                    value: root.appModel.quaternion_text
                    accent: Theme.cyan
                }

                MetricCard {
                    label: "Pointer Output"
                    value: root.appModel.pointer_output_text
                    accent: root.appModel.roll_captured ? Theme.green : Theme.amber
                }

                MetricCard {
                    label: "Bias"
                    value: root.appModel.bias_text
                    accent: Theme.cyan
                }

                MetricCard {
                    label: "Rest"
                    value: root.appModel.rest_text
                    accent: root.appModel.rest_text === "at rest" ? Theme.green : Theme.amber
                }

                MetricCard {
                    label: "Arm Signs"
                    value: root.appModel.arm_sign_text
                    accent: Theme.cyan
                }

                MetricCard {
                    label: "Roll"
                    value: root.appModel.roll_text
                    accent: root.appModel.roll_captured ? Theme.green : Theme.amber
                }

                MetricCard {
                    label: "Roll Confidence"
                    value: root.appModel.roll_confidence_text
                    accent: root.appModel.roll_captured ? Theme.green : Theme.amber
                }

                MetricCard {
                    label: "Gravity"
                    value: root.appModel.gravity_text
                    accent: Theme.cyan
                }

                MetricCard {
                    label: "Pre-Filter"
                    value: root.appModel.pre_filter_text
                    accent: Theme.cyan
                }

                MetricCard {
                    label: "Last Interaction"
                    value: root.appModel.last_interaction_text
                    accent: Theme.green
                }

                MetricCard {
                    label: "Raw Channel"
                    value: root.appModel.raw_channel_text
                    accent: Theme.amber
                }
            }
        }
    }
}

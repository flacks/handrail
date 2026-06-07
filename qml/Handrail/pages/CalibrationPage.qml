import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app
import "../components"

ColumnLayout {
    id: root

    required property var appModel
    property bool narrow: false
    readonly property bool calibrationComplete: root.appModel.calibration_stage === "Calibration Complete"

    spacing: Theme.gap

    Label {
        text: "Calibration Lab"
        color: Theme.text
        font.pixelSize: 28
        font.bold: true
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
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

            Label {
                text: root.appModel.calibration_stage
                color: Theme.amber
                font.pixelSize: 16
                font.bold: true
                Layout.fillWidth: true
            }

            ProgressBar {
                value: root.appModel.calibration_progress
                Layout.fillWidth: true
            }

            Label {
                text: root.appModel.calibration_wait_reason
                color: Theme.amber
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
        }
    }

    MetricCard {
        label: root.appModel.mapping_prompt_title
        value: root.appModel.mapping_prompt_instruction
        accent: Theme.cyan
        Layout.fillWidth: true
    }

    MetricCard {
        label: "Recommendation"
        value: root.appModel.mapping_review_text
        accent: Theme.green
        Layout.fillWidth: true
    }

    GridLayout {
        Layout.fillWidth: true
        columns: root.narrow ? 1 : 5
        columnSpacing: 12
        rowSpacing: 12

        Button {
            text: "Retake Movement"
            visible: !root.calibrationComplete
            Layout.fillWidth: true
            implicitHeight: 44
            onClicked: root.appModel.retakeMappingPrompt()
        }

        Button {
            text: "Continue"
            visible: !root.calibrationComplete
            enabled: root.appModel.mapping_can_continue
            Layout.fillWidth: true
            implicitHeight: 44
            onClicked: root.appModel.advanceMappingPrompt()
        }

        Button {
            text: "Apply Recommended Mapping"
            visible: !root.calibrationComplete
            enabled: root.appModel.mapping_can_apply
            Layout.fillWidth: true
            implicitHeight: 44
            onClicked: root.appModel.applyMappingRecommendation()
        }

        Button {
            text: "Keep Current Mapping"
            visible: !root.calibrationComplete
            enabled: root.appModel.mapping_can_keep_current
            Layout.fillWidth: true
            implicitHeight: 44
            onClicked: root.appModel.keepCurrentMapping()
        }

        Button {
            text: "Done"
            visible: root.calibrationComplete
            Layout.fillWidth: true
            implicitHeight: 44
            onClicked: root.appModel.cancelCalibration()
        }

        Button {
            text: "Restart"
            visible: root.calibrationComplete
            Layout.fillWidth: true
            implicitHeight: 44
            onClicked: root.appModel.restartCalibration()
        }

        Button {
            text: "Cancel Calibration"
            visible: !root.calibrationComplete
            Layout.fillWidth: true
            implicitHeight: 44
            onClicked: root.appModel.cancelCalibration()
        }
    }
}

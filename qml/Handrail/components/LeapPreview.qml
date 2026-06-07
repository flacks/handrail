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
    property string absenceReason: "No Leap Primitive Detector Frame Yet"
    property string signalText: "------"
    property string coverageText: "---%"
    property string thresholdText: "---"
    property string detectorSummary: "No Leap Primitive Detector Frame Yet"

    Layout.fillWidth: true
    padding: 16

    background: Rectangle {
        radius: Theme.radius
        color: Theme.panel
        border.color: Qt.rgba(0.39, 0.95, 0.60, 0.22)
        border.width: 1
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: Theme.gap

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
                text: root.presenceText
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

        GridLayout {
            Layout.fillWidth: true
            columns: 3
            columnSpacing: 12
            rowSpacing: 8

            MetricCard {
                label: "Frame"
                value: root.frameText
                accent: Theme.cyan
            }

            MetricCard {
                label: "Centroid"
                value: root.centroidText
                accent: Theme.green
            }

            MetricCard {
                label: "Signal"
                value: root.signalText
                accent: Theme.cyan
            }

            MetricCard {
                label: "Coverage"
                value: root.coverageText
                accent: Theme.green
            }

            MetricCard {
                label: "Threshold"
                value: root.thresholdText
                accent: Theme.amber
            }
        }

        Label {
            text: Theme.titleCase(root.detectorSummary)
            color: Theme.text
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }

        Label {
            text: Theme.titleCase(root.absenceReason)
            color: Theme.muted
            wrapMode: Text.WordWrap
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
            text: parent.imageSource === "" ? "Waiting For Raw Leap Preview" : Theme.titleCase(parent.title)
            color: parent.imageSource === "" ? Theme.muted : Theme.cyan
            font.pixelSize: 12
            font.letterSpacing: 1.0
        }
    }
}

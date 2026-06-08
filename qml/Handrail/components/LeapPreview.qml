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
                Layout.preferredWidth: 260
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
                Layout.preferredWidth: 220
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

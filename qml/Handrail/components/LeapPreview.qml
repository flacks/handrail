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
    property string trackingState: "No Hand"
    property string trackingReason: "No calibrated Leap tracking frame yet"
    property string shapeScoreText: "---%"
    property string stereoScoreText: "---%"
    property string temporalScoreText: "---%"
    property string fingertipText: "--,--"
    property string mouseLockText: "Mouse Locked"
    property string fpsText: "capture -- · tracking -- · preview --"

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

    function trackingAccent(state) {
        if (state === "Pointing" || state === "Palm")
            return Theme.green
        if (state === "Uncertain" || state === "Tracking Lost")
            return Theme.amber
        return Theme.muted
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
                Layout.minimumWidth: 0
                elide: Text.ElideRight
            }

            StatusChip {
                text: root.presenceText.indexOf("present") >= 0 ? "Streaming" : "Idle"
                accent: root.presenceText.indexOf("present") >= 0 ? Theme.green : Theme.amber
            }

            StatusChip {
                text: root.trackingState
                accent: root.trackingAccent(root.trackingState)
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

                TelemetryRow {
                    label: "Shape"
                    value: root.shapeScoreText
                    accent: Theme.green
                }

                TelemetryRow {
                    label: "Stereo"
                    value: root.stereoScoreText
                    accent: Theme.cyan
                }

                TelemetryRow {
                    label: "Temporal"
                    value: root.temporalScoreText
                    accent: Theme.amber
                }

                TelemetryRow {
                    label: "Fingertip"
                    value: root.fingertipText
                    accent: Theme.green
                }

                TelemetryRow {
                    label: "Mouse"
                    value: root.mouseLockText
                    accent: Theme.amber
                }
            }
        }

        MarqueeText {
            text: root.trackingReason + " · " + root.fpsText
            color: Theme.text
            pixelSize: 12
            Layout.fillWidth: true
        }

        MarqueeText {
            text: root.detectorSummary + " · " + root.absenceReason
            color: Theme.muted
            pixelSize: 12
            Layout.fillWidth: true
        }
    }

    component PreviewPane: Item {
        required property string imageSource
        required property string title
        property string displayedSource: ""
        property string pendingSource: ""

        Layout.fillWidth: true
        Layout.preferredHeight: 132

        onImageSourceChanged: {
            if (imageSource === "") {
                pendingSource = ""
                displayedSource = ""
            } else if (imageSource !== displayedSource) {
                pendingSource = imageSource
            }
        }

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
            source: parent.displayedSource
            cache: false
            fillMode: Image.PreserveAspectFit
            smooth: false
            visible: source !== ""
        }

        Image {
            id: preloader
            source: parent.pendingSource
            cache: false
            asynchronous: true
            visible: false

            onStatusChanged: {
                if (status === Image.Ready && source !== "")
                    parent.displayedSource = source
            }
        }

        Label {
            anchors.centerIn: parent
            text: parent.displayedSource === "" ? "Waiting for raw Leap preview" : parent.title
            color: parent.displayedSource === "" ? Theme.muted : Theme.cyan
            font.pixelSize: 12
            font.letterSpacing: 1.0
        }
    }
}

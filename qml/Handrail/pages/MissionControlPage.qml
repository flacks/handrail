import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app
import "../components"

ColumnLayout {
    id: root

    required property var appModel
    property bool narrow: false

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
                    Layout.fillWidth: true
                    implicitHeight: 44
                    onClicked: root.appModel.setSourceEnabled("myo", !root.appModel.myo_enabled)
                }

                Button {
                    text: root.appModel.leap_enabled ? "Leap Off" : "Leap On"
                    Layout.fillWidth: true
                    implicitHeight: 44
                    onClicked: root.appModel.setSourceEnabled("leap", !root.appModel.leap_enabled)
                }

                Button {
                    text: "Recenter"
                    Layout.fillWidth: true
                    implicitHeight: 44
                    onClicked: root.appModel.recenter()
                }

                Button {
                    text: "Save"
                    Layout.fillWidth: true
                    implicitHeight: 44
                    onClicked: root.appModel.saveConfig()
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
}

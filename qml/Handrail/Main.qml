import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQml
import com.handrail.app
import "components"

ApplicationWindow {
    id: window

    width: 980
    height: 720
    minimumWidth: 360
    minimumHeight: 640
    visible: true
    title: "Handrail Lab"
    color: Theme.canvas

    QtObject {
        id: appModel
        property string connection_status: "booting"
        property string active_mode: "disabled"
        property bool connected: false
    }

    ScrollView {
        anchors.fill: parent
        contentWidth: availableWidth

        ColumnLayout {
            width: Math.max(360, window.width)
            spacing: Theme.gap

            Rectangle {
                Layout.fillWidth: true
                implicitHeight: 180
                color: Theme.canvas

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: Math.max(20, Math.min(44, window.width * 0.05))
                    spacing: 10

                    Label {
                        text: "Handrail Futurist Lab"
                        color: Theme.text
                        font.pixelSize: window.width < 620 ? 30 : 42
                        font.bold: true
                        wrapMode: Text.WordWrap
                        Layout.fillWidth: true
                    }

                    Label {
                        text: "Spatial input telemetry and calibration shell"
                        color: Theme.muted
                        font.pixelSize: 16
                        wrapMode: Text.WordWrap
                        Layout.fillWidth: true
                    }
                }
            }

            GridLayout {
                Layout.fillWidth: true
                Layout.margins: Math.max(16, Math.min(36, window.width * 0.04))
                columns: window.width < 620 ? 1 : 3
                columnSpacing: Theme.gap
                rowSpacing: Theme.gap

                MetricCard {
                    label: "IPC"
                    value: appModel.connection_status
                    accent: Theme.cyan
                }

                MetricCard {
                    label: "Mode"
                    value: appModel.active_mode
                    accent: Theme.green
                }

                MetricCard {
                    label: "Daemon"
                    value: appModel.connected ? "online" : "offline"
                    accent: appModel.connected ? Theme.green : Theme.amber
                }
            }

            Item {
                Layout.fillHeight: true
                Layout.minimumHeight: 24
            }
        }
    }
}

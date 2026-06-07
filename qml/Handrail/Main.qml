import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app
import "pages"

ApplicationWindow {
    id: window

    width: 980
    height: 720
    minimumWidth: 360
    minimumHeight: 640
    visible: true
    title: "Handrail Lab"
    color: Theme.canvas

    HandrailAppModel {
        id: appModel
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

            Loader {
                Layout.fillWidth: true
                Layout.margins: Math.max(16, Math.min(36, window.width * 0.04))
                sourceComponent: appModel.calibration_active ? calibrationComponent : missionComponent
            }

            Component {
                id: missionComponent

                MissionControlPage {
                    appModel: appModel
                    narrow: window.width < 620
                    width: window.width
                }
            }

            Component {
                id: calibrationComponent

                CalibrationPage {
                    appModel: appModel
                    narrow: window.width < 620
                    width: window.width
                }
            }

            Item {
                Layout.fillHeight: true
                Layout.minimumHeight: 24
            }
        }
    }
}

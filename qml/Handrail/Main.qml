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
        id: handrailModel
    }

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
}

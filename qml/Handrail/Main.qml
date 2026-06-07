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

    ScrollView {
        id: scrollView

        anchors.fill: parent
        contentWidth: availableWidth
        property real wheelBoost: 220
        property real wheelStepBoost: wheelBoost
        property real wheelPixelBoost: 4

        WheelHandler {
            target: null
            onWheel: event => {
                const flickable = scrollView.contentItem
                const maxY = Math.max(0, flickable.contentHeight - flickable.height)
                if (maxY <= 0) {
                    return
                }
                const pixelDelta = event.pixelDelta.y
                const wheelDelta = pixelDelta !== 0 ? pixelDelta * scrollView.wheelPixelBoost : event.angleDelta.y / 120 * scrollView.wheelStepBoost
                if (wheelDelta === 0) {
                    return
                }
                flickable.contentY = Math.max(0, Math.min(maxY, flickable.contentY - wheelDelta))
                event.accepted = true
            }
        }

        ColumnLayout {
            width: Math.max(360, scrollView.availableWidth)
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

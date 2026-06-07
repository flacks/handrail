import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

Frame {
    id: root

    property string label: "Control"
    property real value: 0
    property real from: 0
    property real to: 1
    property real stepSize: 0.01

    signal committed(real value)

    Layout.fillWidth: true
    padding: 14

    background: Rectangle {
        radius: Theme.radius
        color: Theme.panel
        border.color: Theme.panelRaised
        border.width: 1
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 8

        RowLayout {
            Layout.fillWidth: true
            spacing: 10

            Label {
                text: root.label.toUpperCase()
                color: Theme.muted
                font.pixelSize: 12
                font.letterSpacing: 1.2
                Layout.fillWidth: true
                elide: Text.ElideRight
            }

            TextField {
                text: Number(root.value).toFixed(root.stepSize >= 1 ? 0 : 2)
                color: Theme.cyan
                font.family: "monospace"
                font.pixelSize: 15
                font.bold: true
                horizontalAlignment: TextInput.AlignRight
                inputMethodHints: Qt.ImhFormattedNumbersOnly
                selectByMouse: true
                Layout.preferredWidth: 96
                implicitHeight: 44
                onAccepted: {
                    const parsed = Number(text)
                    if (!Number.isNaN(parsed))
                        root.committed(Math.max(root.from, Math.min(root.to, parsed)))
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 10

            Button {
                text: "-"
                implicitWidth: 44
                implicitHeight: 44
                onClicked: root.committed(Math.max(root.from, root.value - root.stepSize))
            }

            Slider {
                id: control

                Layout.fillWidth: true
                implicitHeight: 44
                from: root.from
                to: root.to
                stepSize: root.stepSize
                value: root.value
                live: false
                snapMode: Slider.SnapAlways

                onMoved: {
                    root.committed(value)
                }

                background: Rectangle {
                    x: control.leftPadding
                    y: control.topPadding + control.availableHeight / 2 - height / 2
                    width: control.availableWidth
                    height: 6
                    radius: 3
                    color: Theme.panelRaised

                    Rectangle {
                        width: control.visualPosition * parent.width
                        height: parent.height
                        radius: 3
                        color: Theme.cyan
                    }
                }

                handle: Rectangle {
                    x: control.leftPadding + control.visualPosition * (control.availableWidth - width)
                    y: control.topPadding + control.availableHeight / 2 - height / 2
                    width: 28
                    height: 28
                    radius: 14
                    color: control.pressed ? Theme.green : Theme.text
                    border.color: Theme.cyan
                    border.width: 2
                }
            }

            Button {
                text: "+"
                implicitWidth: 44
                implicitHeight: 44
                onClicked: root.committed(Math.min(root.to, root.value + root.stepSize))
            }
        }
    }
}

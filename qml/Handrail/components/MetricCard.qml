import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

Frame {
    id: root

    property string label: "Metric"
    property string value: "--"
    property color accent: Theme.cyan

    Layout.fillWidth: true
    implicitHeight: Math.max(88, content.implicitHeight + 28)
    topPadding: 14
    rightPadding: 16
    bottomPadding: 14
    leftPadding: 36

    background: Rectangle {
        radius: Theme.radius
        color: Theme.panel
        border.color: root.accent
        border.width: 1

        Rectangle {
            width: 4
            radius: 2
            color: root.accent
            anchors.left: parent.left
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            anchors.margins: 12
        }
    }

    ColumnLayout {
        id: content
        anchors.fill: parent
        spacing: 8

        Label {
            text: Theme.titleCase(root.label)
            color: Theme.muted
            font.pixelSize: 12
            font.letterSpacing: 1.4
            Layout.fillWidth: true
        }

        Label {
            text: root.value
            color: Theme.text
            font.family: "monospace"
            font.pixelSize: 20
            font.bold: true
            elide: Text.ElideRight
            Layout.fillWidth: true
            Layout.preferredWidth: 280
            Layout.maximumWidth: 280

            ToolTip {
                visible: parent.truncated && mouseArea.containsMouse
                text: root.value
                delay: 400
            }

            MouseArea {
                id: mouseArea
                anchors.fill: parent
                hoverEnabled: true
            }
        }
    }
}

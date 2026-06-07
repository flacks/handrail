import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

Frame {
    id: root

    property string text: "status"
    property color accent: Theme.cyan

    padding: 0
    implicitHeight: 32
    implicitWidth: chipRow.implicitWidth + 26

    background: Rectangle {
        radius: height / 2
        color: Theme.panelRaised
        border.color: root.accent
        border.width: 1
    }

    RowLayout {
        id: chipRow
        anchors.centerIn: parent
        spacing: 8

        Rectangle {
            width: 8
            height: 8
            radius: 4
            color: root.accent
        }

        Label {
            text: Theme.titleCase(root.text)
            color: Theme.text
            font.pixelSize: 11
            font.letterSpacing: 1.2
            font.bold: true
        }
    }
}

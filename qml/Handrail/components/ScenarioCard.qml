import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

Frame {
    id: root

    property string title: "Scenario"
    property string description: ""
    property string status: "not measured"
    property string score: "--%"
    property string detail: ""
    property color accent: Theme.cyan

    padding: 16
    implicitHeight: Math.max(190, content.implicitHeight + 32)

    background: Rectangle {
        radius: Theme.radius
        color: Theme.panelGlass
        border.color: root.accent
        border.width: 1

        Rectangle {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            height: 3
            radius: 2
            color: root.accent
            opacity: 0.95
        }

        Rectangle {
            id: scoreBubble
            width: 40
            height: 40
            radius: 20
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: 12
            color: root.accent
            opacity: 0.10
        }
    }

    ColumnLayout {
        id: content
        anchors.fill: parent
        spacing: 12

        RowLayout {
            Layout.fillWidth: true
            spacing: 10

            Label {
                text: root.title
                color: Theme.text
                font.pixelSize: 17
                font.bold: true
                font.letterSpacing: 0.4
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }

            Label {
                text: root.score
                color: root.accent
                font.family: "monospace"
                font.pixelSize: 11
                font.bold: true
                horizontalAlignment: Text.AlignRight
                elide: Text.ElideRight
                Layout.preferredWidth: 42
                Layout.maximumWidth: 42
            }
        }

        Label {
            text: root.description
            color: Theme.muted
            font.pixelSize: 13
            lineHeight: 1.12
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }

        Rectangle {
            Layout.fillWidth: true
            implicitHeight: 8
            radius: 4
            color: Theme.panelRaised

            Rectangle {
                width: parent.width * (root.score === "--%" ? 0.08 : Math.max(0, Math.min(1, parseInt(root.score) / 100)))
                height: parent.height
                radius: parent.radius
                color: root.accent

                Behavior on width {
                    NumberAnimation { duration: 160; easing.type: Easing.OutCubic }
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 10

            Rectangle {
                width: 10
                height: 10
                radius: 5
                color: root.accent
                Layout.alignment: Qt.AlignTop
                Layout.topMargin: 4
            }

            Label {
                text: Theme.titleCase(root.status) + " - " + root.detail
                color: Theme.text
                opacity: 0.86
                font.pixelSize: 12
                font.letterSpacing: 0.7
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
        }
    }
}

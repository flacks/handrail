import QtQuick
import QtQuick.Controls
import com.handrail.app

Item {
    id: root

    property string text: ""
    property color color: Theme.text
    property int pixelSize: 13
    property int pauseDuration: 1800
    property int scrollDuration: 5200
    property real contentX: 0

    readonly property bool overflowing: label.contentWidth > root.width

    implicitHeight: label.implicitHeight
    clip: true

    onOverflowingChanged: {
        if (!overflowing) {
            contentX = 0
        }
    }

    Label {
        id: label
        x: -root.contentX
        text: root.text
        color: root.color
        font.pixelSize: root.pixelSize
        elide: root.overflowing ? Text.ElideNone : Text.ElideRight
        verticalAlignment: Text.AlignVCenter
    }

    SequentialAnimation on contentX {
        running: root.overflowing && root.visible
        loops: Animation.Infinite

        PauseAnimation { duration: root.pauseDuration }
        NumberAnimation {
            from: 0
            to: Math.max(0, label.contentWidth - root.width)
            duration: root.scrollDuration
            easing.type: Easing.InOutQuad
        }
        PauseAnimation { duration: root.pauseDuration }
        NumberAnimation {
            from: Math.max(0, label.contentWidth - root.width)
            to: 0
            duration: root.scrollDuration
            easing.type: Easing.InOutQuad
        }
    }

    ToolTip {
        visible: root.overflowing && mouseArea.containsMouse
        text: root.text
        delay: 400
    }

    MouseArea {
        id: mouseArea
        anchors.fill: parent
        hoverEnabled: true
    }
}

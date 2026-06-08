import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

RowLayout {
    id: root

    property string label: "Metric"
    property string value: "--"
    property color accent: Theme.cyan
    property int valueWidth: 104

    implicitWidth: labelText.implicitWidth + valueText.implicitWidth + 20
    spacing: 8

    Rectangle {
        width: 3
        height: 14
        radius: 1.5
        color: root.accent
    }

    Label {
        id: labelText
        text: root.label
        color: Theme.muted
        font.pixelSize: 11
        font.letterSpacing: 0.8
        Layout.fillWidth: true
        elide: Text.ElideRight
    }

    Label {
        id: valueText
        text: root.value
        color: Theme.text
        font.family: "monospace"
        font.pixelSize: 12
        horizontalAlignment: Text.AlignRight
        Layout.preferredWidth: root.valueWidth
        elide: Text.ElideRight
    }
}

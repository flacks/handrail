import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app
import "../components"

Frame {
    id: root

    required property var appModel
    property bool narrow: false
    property var scenarioCards: parseCards(appModel.scenario_cards_json || "[]")
    readonly property bool medium: width < 780
    readonly property real cardWidth: narrow ? Math.max(0, cardsFlow.width) : (medium ? Math.max(0, (cardsFlow.width - 12) / 2) : Math.max(0, (cardsFlow.width - 24) / 3))
    readonly property int topInsetClearance: Theme.separatorMargin + 10

    function parseCards(json) {
        try {
            var parsed = JSON.parse(json || "[]")
            return Array.isArray(parsed) ? parsed : []
        } catch (error) {
            return []
        }
    }

    function accentFor(status) {
        if (status === "pass")
            return Theme.green
        if (status === "watch")
            return Theme.amber
        if (status === "fail")
            return Theme.red
        return Theme.cyan
    }

    Layout.fillWidth: true
    padding: narrow ? 12 : 16

    background: Rectangle {
        radius: Theme.radius
        color: Theme.panel
        border.color: Theme.panelRaised
        border.width: 1

        Rectangle {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.topMargin: 8
            anchors.leftMargin: 12
            anchors.rightMargin: 12
            height: 1
            color: Theme.cyan
            opacity: 0.45
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.topMargin: root.topInsetClearance
        spacing: 14

        RowLayout {
            Layout.fillWidth: true
            spacing: 12

            ColumnLayout {
                Layout.fillWidth: true
                spacing: 4

                Label {
                    text: "Scenario Lab"
                    color: Theme.text
                    font.pixelSize: root.narrow ? 18 : 20
                    font.bold: true
                    font.letterSpacing: 1.4
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                }

                Label {
                    text: "Responsive cockpit checks for hand, pointer, and mode behavior. Cards update from live telemetry."
                    color: Theme.muted
                    font.pixelSize: 13
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                }
            }

            StatusChip {
                visible: !root.narrow
                text: root.scenarioCards.length + " cards"
                accent: Theme.cyan
            }
        }

        Flow {
            id: cardsFlow
            Layout.fillWidth: true
            spacing: 12

            Repeater {
                model: root.scenarioCards

                ScenarioCard {
                    width: root.cardWidth
                    title: modelData.title || "Scenario"
                    description: modelData.description || ""
                    status: modelData.status || "not measured"
                    score: modelData.score || "--%"
                    detail: modelData.detail || ""
                    accent: root.accentFor(status)
                }
            }
        }

        Label {
            visible: root.scenarioCards.length === 0
            text: "No scenario telemetry available yet."
            color: Theme.amber
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
    }
}

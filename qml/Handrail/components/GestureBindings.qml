import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import com.handrail.app

Frame {
    id: root

    required property var appModel
    property bool narrow: false

    function actionIndex(value) {
        const index = actions.indexOf(value)
        return index < 0 ? 0 : index
    }

    function actionLabel(value) {
        return Theme.titleCase(value)
    }

    readonly property var customBindings: {
        try {
            return JSON.parse(root.appModel.custom_bindings_json)
        } catch (error) {
            return []
        }
    }

    readonly property var actions: [
        "none",
        "left_click",
        "right_click",
        "middle_click",
        "left_button_hold",
        "scroll_up",
        "scroll_down",
        "recenter",
        "engage_pointer"
    ]

    Layout.fillWidth: true
    topPadding: 16
    rightPadding: 16
    bottomPadding: 16
    leftPadding: 36

    background: Rectangle {
        radius: Theme.radius
        color: Theme.panel
        border.color: Theme.panelRaised
        border.width: 1

        Rectangle {
            anchors.left: parent.left
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            anchors.margins: 12
            width: 4
            radius: 2
            color: Theme.green
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 14

        RowLayout {
            Layout.fillWidth: true
            spacing: 10

            Label {
                text: "Gesture Bindings"
                color: Theme.text
                font.pixelSize: 18
                font.bold: true
                font.letterSpacing: 1.1
                Layout.fillWidth: true
            }

            Label {
                text: root.appModel.last_pose_hex_text
                color: Theme.green
                font.family: "monospace"
                font.pixelSize: 14
            }
        }

        Label {
            visible: !root.appModel.config_loaded
            text: "Waiting for daemon config before enabling gesture writes."
            color: Theme.amber
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }

        GridLayout {
            Layout.fillWidth: true
            columns: root.narrow ? 1 : 2
            columnSpacing: 12
            rowSpacing: 8
            enabled: root.appModel.config_loaded
            opacity: enabled ? 1.0 : 0.45

            CheckBox {
                text: "Engagement Required"
                checked: root.appModel.engagement_required
                Layout.fillWidth: true
                onClicked: root.appModel.setEngagementRequired(checked)
            }

            CheckBox {
                text: "Safety Double-Tap Disable"
                checked: root.appModel.safety_double_tap_disable
                Layout.fillWidth: true
                onClicked: root.appModel.setSafetyDoubleTapDisable(checked)
            }

            FineSlider {
                label: "Pose Hold"
                value: root.appModel.pose_hold_ms
                from: 50
                to: 2000
                stepSize: 10
                Layout.columnSpan: root.narrow ? 1 : 2
                onCommitted: value => root.appModel.commitPoseHoldMs(value)
            }
        }

        GridLayout {
            Layout.fillWidth: true
            columns: root.narrow ? 1 : 2
            columnSpacing: 12
            rowSpacing: 12
            enabled: root.appModel.config_loaded
            opacity: enabled ? 1.0 : 0.45

            Repeater {
                model: [
                    { label: "Fist", slot: "fist", value: root.appModel.fist_action },
                    { label: "Fingers Spread", slot: "fingers_spread", value: root.appModel.fingers_spread_action },
                    { label: "Wave In", slot: "wave_in", value: root.appModel.wave_in_action },
                    { label: "Wave Out", slot: "wave_out", value: root.appModel.wave_out_action }
                ]

                delegate: ColumnLayout {
                    required property var modelData

                    Layout.fillWidth: true
                    spacing: 6

                    Label {
                        text: Theme.titleCase(modelData.label)
                        color: Theme.muted
                        font.pixelSize: 12
                        font.letterSpacing: 1.2
                    }

                    ComboBox {
                        Layout.fillWidth: true
                        model: root.actions
                        displayText: root.actionLabel(currentText)
                        currentIndex: root.actionIndex(modelData.value)
                        delegate: ItemDelegate {
                            width: parent ? parent.width : 0
                            text: root.actionLabel(modelData)
                        }
                        onActivated: root.appModel.setBuiltInBinding(modelData.slot, root.actions[currentIndex])
                    }
                }
            }
        }

        Item {
            id: separatorBlock

            Layout.fillWidth: true
            Layout.topMargin: Theme.separatorMargin
            Layout.bottomMargin: Theme.separatorMargin
            implicitHeight: 1

            Rectangle {
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                height: 1
                color: Theme.panelRaised
            }
        }

        Label {
            text: "Custom Pose Bindings"
            color: Theme.muted
            font.pixelSize: 12
            font.letterSpacing: 1.2
            Layout.fillWidth: true
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 10
            enabled: root.appModel.config_loaded
            opacity: enabled ? 1.0 : 0.45

            Repeater {
                model: root.customBindings

                delegate: GridLayout {
                    required property int index
                    required property var modelData

                    Layout.fillWidth: true
                    columns: root.narrow ? 1 : 4
                    columnSpacing: 10
                    rowSpacing: 8

                    Label {
                        text: modelData.raw_hex
                        color: Theme.cyan
                        font.family: "monospace"
                        Layout.fillWidth: true
                    }

                    Label {
                        text: modelData.name
                        color: Theme.text
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }

                    ComboBox {
                        model: root.actions
                        displayText: root.actionLabel(currentText)
                        currentIndex: root.actionIndex(modelData.action)
                        Layout.fillWidth: true
                        delegate: ItemDelegate {
                            width: parent ? parent.width : 0
                            text: root.actionLabel(modelData)
                        }
                        onActivated: root.appModel.setCustomBindingAction(index, root.actions[currentIndex])
                    }

                    Button {
                        text: "Remove"
                        implicitHeight: 40
                        Layout.fillWidth: true
                        onClicked: root.appModel.removeCustomBinding(index)
                    }
                }
            }

            Label {
                visible: root.customBindings.length === 0
                text: "No custom pose bindings yet. Add the last observed pose or enter a firmware hex code."
                color: Theme.muted
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
        }

        Label {
            text: "Add Custom Pose"
            color: Theme.muted
            font.pixelSize: 12
            font.letterSpacing: 1.2
            Layout.fillWidth: true
        }

        GridLayout {
            Layout.fillWidth: true
            columns: root.narrow ? 1 : 5
            columnSpacing: 10
            rowSpacing: 10
            enabled: root.appModel.config_loaded
            opacity: enabled ? 1.0 : 0.45

            TextField {
                id: rawHexField
                text: root.appModel.last_pose_hex_text
                placeholderText: "0x0400"
                color: Theme.cyan
                font.family: "monospace"
                selectByMouse: true
                Layout.fillWidth: true
            }

            Button {
                text: "Use Last Pose"
                implicitHeight: 44
                Layout.fillWidth: true
                onClicked: rawHexField.text = root.appModel.last_pose_hex_text
            }

            TextField {
                id: nameField
                placeholderText: "Optional Name"
                color: Theme.text
                selectByMouse: true
                Layout.fillWidth: true
            }

            ComboBox {
                id: customActionField
                model: root.actions
                displayText: root.actionLabel(currentText)
                currentIndex: root.actionIndex("left_click")
                Layout.fillWidth: true
                delegate: ItemDelegate {
                    width: parent ? parent.width : 0
                    text: root.actionLabel(modelData)
                }
            }

            Button {
                text: "Add"
                implicitHeight: 44
                Layout.fillWidth: true
                onClicked: {
                    root.appModel.addCustomBinding(rawHexField.text, nameField.text, root.actions[customActionField.currentIndex])
                    nameField.text = ""
                }
            }
        }
    }
}

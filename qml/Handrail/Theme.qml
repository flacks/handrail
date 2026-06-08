pragma Singleton

import QtQuick

QtObject {
    readonly property color canvas: "#071014"
    readonly property color panel: "#0d1b22"
    readonly property color panelRaised: "#142932"
    readonly property color text: "#e7fbff"
    readonly property color muted: "#87a6ad"
    readonly property color cyan: "#2de7ff"
    readonly property color green: "#5cff9d"
    readonly property color amber: "#ffbf47"
    readonly property color red: "#ff5f7e"
    readonly property color panelGlass: "#10232c"
    readonly property int gap: 16
    readonly property int radius: 18
    readonly property int separatorMargin: 18

    function titleCase(value) {
        const acronyms = {
            "ipc": "IPC",
            "myo": "Myo",
            "leap": "Leap",
            "imu": "IMU",
            "v4l2": "V4L2"
        }
        return String(value || "")
            .replace(/_/g, " ")
            .split(/\s+/)
            .map(word => {
                const lower = word.toLowerCase()
                if (acronyms[lower] !== undefined) {
                    return acronyms[lower]
                }
                return lower.length === 0 ? "" : lower[0].toUpperCase() + lower.slice(1)
            })
            .join(" ")
    }
}

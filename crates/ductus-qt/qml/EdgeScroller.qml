import QtQuick

// Scrolls a list while something is dragged near its top or bottom.
Timer {
    required property ListView list
    required property bool dragging
    /// The pointer's place in the list.
    required property real at
    property int edge: 32

    interval: 16
    repeat: true
    running: dragging && (at < edge || at > list.height - edge)
    onTriggered: {
        const end = list.originY + Math.max(0, list.contentHeight - list.height)
        list.contentY = Math.max(list.originY, Math.min(end, list.contentY + (at < edge ? -12 : 12)))
    }
}

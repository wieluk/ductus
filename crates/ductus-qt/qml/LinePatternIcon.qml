import QtQuick
import Ductus

Item {
    id: icon

    property string pattern: "solid"
    property color color: Theme.text

    implicitWidth: 24
    implicitHeight: 24

    Row {
        anchors.centerIn: parent
        spacing: 3
        Repeater {
            model: ({ solid: 1, dashed: 3, dotted: 5 })[icon.pattern] ?? 3
            delegate: Rectangle {
                width: ({ solid: 22, dotted: 3 })[icon.pattern] ?? 6
                height: 3
                radius: 1.5
                color: icon.color
                // A light rim keeps dark pen colors visible on the dark theme.
                border.width: Theme.dark ? 0.75 : 0
                border.color: Qt.rgba(1, 1, 1, 0.5)
            }
        }
    }
}

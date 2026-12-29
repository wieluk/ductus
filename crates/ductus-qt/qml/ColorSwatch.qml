import QtQuick
import QtQuick.Controls
import Ductus

TipButton {
    id: control

    property color swatch
    property bool selected: false

    implicitWidth: 28
    implicitHeight: 28
    tip: Theme.colorName(swatch)
    Accessible.checkable: true
    Accessible.checked: selected
    opacity: enabled ? 1 : 0.35

    contentItem: Item {}
    background: Item {
        Rectangle {
            anchors.centerIn: parent
            width: 26
            height: 26
            radius: 13
            color: "transparent"
            border.width: 2
            border.color: control.selected ? Theme.accent : (control.hovered ? Theme.separator : "transparent")
        }
        Rectangle {
            anchors.centerIn: parent
            width: 18
            height: 18
            radius: 9
            color: control.swatch
            // A light rim keeps dark colors visible on the dark theme.
            border.width: 1
            border.color: Theme.dark ? Qt.rgba(1, 1, 1, 0.45) : Qt.darker(control.swatch, 1.3)
        }
    }
}

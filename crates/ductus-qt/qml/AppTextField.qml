import QtQuick
import QtQuick.Controls
import Ductus

TextField {
    id: field

    property bool wrong: false

    implicitHeight: 34
    leftPadding: 10
    rightPadding: 10
    font.pixelSize: 13
    color: Theme.text
    placeholderTextColor: Theme.textMuted
    selectByMouse: true
    Accessible.name: placeholderText
    background: Rectangle {
        radius: Theme.radius
        color: Theme.field
        border.width: 1
        border.color: field.wrong ? Theme.danger : field.activeFocus ? Theme.accent : Theme.separator
    }
}

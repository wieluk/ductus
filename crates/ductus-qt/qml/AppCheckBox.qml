import QtQuick
import QtQuick.Controls
import Ductus

CheckBox {
    id: box

    implicitHeight: 34
    leftPadding: 0
    spacing: 8
    font.pixelSize: 13
    // With Tab only: clicking it leaves a name being typed the keyboard.
    focusPolicy: Qt.TabFocus
    FocusRing {
        anchors.leftMargin: -4
        anchors.rightMargin: -4
    }
    indicator: Rectangle {
        y: (box.height - height) / 2
        width: 18
        height: 18
        radius: 4
        color: box.checked ? Theme.accent : Theme.field
        opacity: box.enabled ? 1 : 0.5
        border.width: 1
        border.color: box.checked ? Theme.accent : box.hovered ? Theme.textMuted : Theme.separator
        Icon {
            size: 14
            anchors.centerIn: parent
            visible: box.checked
            icon: "check"
            color: Theme.accentText
        }
    }
    contentItem: Label {
        leftPadding: box.indicator.width + box.spacing
        text: box.text
        font: box.font
        color: box.enabled ? Theme.text : Theme.textDisabled
        verticalAlignment: Text.AlignVCenter
        wrapMode: Text.WordWrap
    }
}

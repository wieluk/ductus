import QtQuick
import QtQuick.Controls
import QtQuick.Controls.impl
import Ductus

CheckBox {
    id: box

    implicitHeight: 34
    leftPadding: 0
    spacing: 8
    font.pixelSize: 13
    focusPolicy: Qt.NoFocus
    indicator: Rectangle {
        y: (box.height - height) / 2
        width: 18
        height: 18
        radius: 4
        color: box.checked ? Theme.accent : Theme.field
        opacity: box.enabled ? 1 : 0.5
        border.width: 1
        border.color: box.checked ? Theme.accent : box.hovered ? Theme.textMuted : Theme.separator
        IconImage {
            anchors.centerIn: parent
            visible: box.checked
            source: Qt.resolvedUrl("icons/check.svg")
            sourceSize: Qt.size(14, 14)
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

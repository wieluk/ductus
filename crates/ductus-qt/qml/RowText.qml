import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

// A list row's name and what is known about it.
ColumnLayout {
    property alias title: titleLabel.text
    property alias detail: detailLabel.text

    Layout.fillWidth: true
    spacing: 1
    Label {
        id: titleLabel
        Layout.fillWidth: true
        textFormat: Text.PlainText
        elide: Text.ElideRight
        color: Theme.text
        font.pixelSize: 13
    }
    Label {
        id: detailLabel
        Layout.fillWidth: true
        visible: text.length > 0
        textFormat: Text.PlainText
        elide: Text.ElideMiddle
        color: Theme.textMuted
        font.pixelSize: 11
    }
}

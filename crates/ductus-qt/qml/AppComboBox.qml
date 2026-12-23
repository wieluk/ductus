import QtQuick
import QtQuick.Controls
import QtQuick.Controls.impl
import Ductus

ComboBox {
    id: box

    implicitHeight: 34
    font.pixelSize: 13

    contentItem: Label {
        leftPadding: 10
        rightPadding: 4
        text: box.displayText
        font: box.font
        color: box.enabled ? Theme.text : Theme.textDisabled
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }
    indicator: IconImage {
        x: box.width - width - 8
        y: (box.height - height) / 2
        source: Qt.resolvedUrl("icons/chevron.svg")
        sourceSize: Qt.size(14, 14)
        rotation: 90
        color: box.enabled ? Theme.textMuted : Theme.textDisabled
    }
    background: Rectangle {
        radius: Theme.radius
        color: box.down || (box.hovered && box.enabled) ? Theme.hover : Theme.field
        border.width: 1
        border.color: box.activeFocus || box.popup.visible ? Theme.accent : Theme.separator
    }

    // The Basic style draws the chosen row white on white with our palette: rows look like menu items.
    delegate: ItemDelegate {
        required property var modelData
        required property int index
        width: ListView.view ? ListView.view.width : implicitWidth
        implicitHeight: 34
        leftPadding: 14
        rightPadding: 14
        highlighted: box.highlightedIndex === index
        contentItem: Label {
            text: box.textRole ? modelData[box.textRole] : modelData
            font.pixelSize: 13
            font.bold: box.currentIndex === index
            color: Theme.text
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }
        background: Rectangle {
            anchors.fill: parent
            anchors.leftMargin: 6
            anchors.rightMargin: 6
            radius: 4
            color: highlighted ? Theme.hover : "transparent"
        }
    }
    popup: Popup {
        y: box.height + 4
        width: box.width
        height: Math.min(contentItem.implicitHeight + 12, 320)
        topPadding: 6
        bottomPadding: 6
        leftPadding: 0
        rightPadding: 0
        contentItem: ListView {
            clip: true
            implicitHeight: contentHeight
            model: box.delegateModel
            currentIndex: box.highlightedIndex
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: AppScrollBar {}
        }
        background: Rectangle {
            radius: 8
            color: Theme.popup
            border.width: 1
            border.color: Theme.ribbonBorder
        }
    }
}

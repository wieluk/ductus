import QtQuick
import QtQuick.Layouts
import Ductus

// What to do with selected PDF text, above it, and a handle at each of its ends.
Item {
    id: overlay

    required property InkCanvas canvas
    property real leftInset: 8
    property real rightInset: 8
    readonly property rect first: canvas.textSelectionStart
    readonly property rect last: canvas.textSelectionEnd
    property bool moving: false

    signal searchRequested(string text)

    anchors.fill: parent
    visible: canvas.textSelected

    component Handle: Item {
        id: handle
        required property bool first
        required property point at
        width: 36
        height: 36
        x: at.x - width / 2
        y: at.y
        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 14
            height: 14
            radius: 7
            color: Theme.accent
            border.width: 1.5
            border.color: "#ffffff"
        }
        MouseArea {
            anchors.fill: parent
            preventStealing: true
            cursorShape: Qt.SizeHorCursor
            // Held below the line it moves along.
            property point offset
            onPressed: (mouse) => {
                offset = Qt.point(mouse.x - width / 2, mouse.y + 8)
                overlay.moving = true
                overlay.canvas.grabTextSelection(handle.first)
            }
            onPositionChanged: (mouse) => {
                const p = mapToItem(overlay, mouse.x, mouse.y)
                overlay.canvas.moveTextSelection(Qt.point(p.x - offset.x, p.y - offset.y))
            }
            onReleased: overlay.moving = false
            onCanceled: overlay.moving = false
        }
    }
    Handle {
        objectName: "textHandleStart"
        first: true
        at: Qt.point(overlay.first.x, overlay.first.y + overlay.first.height)
    }
    Handle {
        objectName: "textHandleEnd"
        first: false
        at: Qt.point(overlay.last.x + overlay.last.width, overlay.last.y + overlay.last.height)
    }

    PopupFrame {
        id: bar
        objectName: "pdfTextBar"
        visible: !overlay.moving && !overlay.canvas.selectingText
        readonly property real above: overlay.first.y - height - 10
        readonly property real below: overlay.last.y + overlay.last.height + 26
        x: Math.max(overlay.leftInset, Math.min(overlay.first.x + overlay.first.width / 2 - width / 2,
                                              overlay.width - width - overlay.rightInset))
        y: above >= 8 ? above : Math.max(8, Math.min(below, overlay.height - height - 8))
        width: row.implicitWidth + 12
        height: row.implicitHeight + 8

        // Presses between the buttons don't reach the page.
        MouseArea { anchors.fill: parent }
        RowLayout {
            id: row
            anchors.centerIn: parent
            spacing: 2
            RibbonButton {
                objectName: "pdfTextCopy"
                iconName: "copy"
                // Half of a split on a tablet has no room for the word.
                text: overlay.width - overlay.leftInset - overlay.rightInset < 270 ? "" : qsTr("Copy")
                tip: qsTr("Copy (Ctrl+C)")
                onClicked: {
                    overlay.canvas.copySelection()
                    overlay.canvas.clearSelection()
                }
            }
            BarSeparator {}
            Repeater {
                model: ["#ffd91a", "#5cc8ff", "#ff8fd0"]
                delegate: ColorSwatch {
                    required property string modelData
                    required property int index
                    objectName: "pdfTextHighlight" + index
                    swatch: modelData
                    tip: qsTr("Highlight: %1").arg(Theme.colorName(swatch))
                    onClicked: overlay.canvas.highlightSelectedText(modelData)
                }
            }
            BarSeparator {}
            RibbonButton {
                objectName: "pdfTextSearch"
                iconName: "search"
                tip: qsTr("Search for it in all pages")
                onClicked: overlay.searchRequested(overlay.canvas.selectedText())
            }
        }
    }
}

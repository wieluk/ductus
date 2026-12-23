import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

// Presenting shows nothing but the page and this: a tablet has no keys to turn pages or leave.
PopupFrame {
    id: bar

    required property InkCanvas canvas
    signal closed()

    implicitWidth: row.implicitWidth + 12
    implicitHeight: row.implicitHeight + 8
    opacity: hover.hovered ? 1 : 0.55
    Behavior on opacity { NumberAnimation { duration: 120 } }

    HoverHandler { id: hover }

    component Tool: RibbonButton {
        required property int tool
        choice: true
        checked: bar.canvas.shownTool === tool
        onClicked: bar.canvas.tool = tool
    }

    RowLayout {
        id: row
        anchors.centerIn: parent
        spacing: 2

        RibbonButton {
            objectName: "presentPrevious"
            iconName: "chevron"
            rotation: 180
            tip: qsTr("Previous page (Page Up)")
            enabled: bar.canvas.sheetCount === 0 || bar.canvas.currentSheet > 0
            onClicked: bar.canvas.turnPage(-1)
        }
        Label {
            objectName: "presentPage"
            visible: bar.canvas.sheetCount > 0
            text: (bar.canvas.currentSheet + 1) + " / " + bar.canvas.sheetCount
            color: Theme.text
            font.pixelSize: 13
        }
        RibbonButton {
            objectName: "presentNext"
            iconName: "chevron"
            tip: qsTr("Next page (Page Down)")
            enabled: bar.canvas.sheetCount === 0 || bar.canvas.currentSheet < bar.canvas.sheetCount - 1
            onClicked: bar.canvas.turnPage(1)
        }
        BarSeparator {}
        Tool {
            objectName: "presentLaser"
            iconName: "laser"
            tip: qsTr("Laser pointer")
            tool: InkCanvas.Laser
        }
        Tool {
            objectName: "presentPen"
            iconName: "pen"
            tip: qsTr("Pen")
            tool: InkCanvas.Pen
        }
        BarSeparator {}
        RibbonButton {
            objectName: "presentClose"
            iconName: "close"
            tip: qsTr("Stop presenting (Esc)")
            onClicked: bar.closed()
        }
    }
}

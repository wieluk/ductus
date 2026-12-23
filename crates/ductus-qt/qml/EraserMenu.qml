import QtQuick
import Ductus

// How the eraser works; a choice also picks it up.
AppMenu {
    id: menu

    required property InkCanvas canvas
    /// Starts the object names of the choices, for tests.
    property string namePrefix: "eraser"

    component Mode: AppMenuItem {
        required property bool whole
        choice: true
        checked: menu.canvas.eraserWholeStrokes === whole
        onTriggered: {
            menu.canvas.eraserWholeStrokes = whole
            menu.canvas.tool = InkCanvas.Eraser
        }
    }

    Mode {
        objectName: menu.namePrefix + "Partial"
        text: qsTr("Erase only what you touch")
        whole: false
    }
    Mode {
        objectName: menu.namePrefix + "Whole"
        text: qsTr("Erase whole strokes")
        whole: true
    }
    AppMenuSeparator {}
    Repeater {
        model: [{ size: 4, label: qsTr("Small eraser") }, { size: 8, label: qsTr("Medium eraser") },
                { size: 16, label: qsTr("Large eraser") }, { size: 30, label: qsTr("Extra large eraser") }]
        delegate: AppMenuItem {
            required property var modelData
            objectName: menu.namePrefix + "Size" + modelData.size
            text: modelData.label
            choice: true
            checked: menu.canvas.eraserSize === modelData.size
            onTriggered: {
                menu.canvas.eraserSize = modelData.size
                menu.canvas.tool = InkCanvas.Eraser
            }
        }
    }
}

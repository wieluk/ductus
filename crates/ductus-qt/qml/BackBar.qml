import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

// After a jump within the page, by a link or the table of contents: the way back.
PopupFrame {
    id: bar

    required property InkCanvas canvas

    visible: canvas.sheetBefore >= 0
    implicitWidth: row.implicitWidth + 8
    implicitHeight: row.implicitHeight + 8

    RowLayout {
        id: row
        anchors.centerIn: parent
        spacing: 0

        RibbonButton {
            objectName: "backToPage"
            iconName: "undo"
            text: qsTr("Back to page %1").arg(bar.canvas.sheetBefore + 1)
            tip: qsTr("Back to where you jumped from (Alt+Left)")
            onClicked: bar.canvas.goBack()
        }
        RibbonButton {
            objectName: "stayOnPage"
            iconName: "close"
            tip: qsTr("Stay here")
            onClicked: bar.canvas.stayHere()
        }
    }
}

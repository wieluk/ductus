import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

// Deleted pages, PDFs and folders: put back where they were, or gone for good.
AppDialog {
    id: dialog

    property var rows: []

    function show() {
        reload()
        open()
    }

    function reload() {
        rows = AppController.trashRows()
    }

    objectName: "trashDialog"
    help: "trash"
    title: qsTr("Trash")
    acceptText: qsTr("Close")
    rejectText: ""
    acceptButton.objectName: "trashClose"

    body: ColumnLayout {
        spacing: 8
        Note {
            Layout.fillWidth: true
            text: qsTr("Deleted items stay here, on this device, until you delete them for good.")
        }
        AppListView {
            id: list
            objectName: "trashList"
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(320, Math.max(64, contentHeight))
            FocusReveal { flick: list }
            model: dialog.rows
            delegate: Item {
                id: item
                required property var modelData
                required property int index
                width: ListView.view.width
                height: 52
                RowLayout {
                    anchors.fill: parent
                    spacing: 8
                    Icon {
                        size: 18
                        icon: ["folder", "pdf"].includes(item.modelData.kind) ? item.modelData.kind : "page"
                    }
                    RowText {
                        title: item.modelData.name
                        detail: {
                            AppController.libraryPath // displayName() follows it.
                            return qsTr("From %1 · %2").arg(item.modelData.location || AppController.displayName(""))
                                .arg(item.modelData.deleted.toLocaleString(Qt.locale(), Locale.ShortFormat))
                        }
                    }
                    RibbonButton {
                        objectName: "trashRestore" + item.index
                        text: qsTr("Restore")
                        onClicked: {
                            AppController.restoreFromTrash(item.modelData.id)
                            dialog.reload()
                        }
                    }
                    RibbonButton {
                        objectName: "trashPurge" + item.index
                        iconName: "delete"
                        tip: qsTr("Delete for good")
                        onClicked: {
                            AppController.purgeFromTrash(item.modelData.id)
                            dialog.reload()
                        }
                    }
                }
            }
            Note {
                anchors.centerIn: parent
                visible: list.count === 0
                text: qsTr("The trash is empty.")
                font.pixelSize: 13
            }
        }
        RibbonButton {
            id: emptyButton
            objectName: "trashEmpty"
            Layout.alignment: Qt.AlignLeft
            enabled: list.count > 0
            iconName: "delete"
            property bool confirming: false
            text: confirming ? qsTr("Delete everything for good?") : qsTr("Empty trash")
            onClicked: {
                if (!confirming) {
                    confirming = true
                    return
                }
                confirming = false
                AppController.emptyTrash()
                dialog.reload()
            }
        }
    }
    onClosed: emptyButton.confirming = false
}

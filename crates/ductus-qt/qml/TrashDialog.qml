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

    // Not in the row's button: its row is gone by then.
    function restore(id) {
        if (!AppController.restoreFromTrash(id))
            reload()
    }

    // Also when a message's Undo puts something back.
    Connections {
        target: AppController
        enabled: dialog.visible
        function onTrashGone(id) {
            dialog.reload()
            if (id.length === 0 || id === purgeDialog.trashId || dialog.rows.length === 0)
                purgeDialog.close()
        }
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
                        onClicked: dialog.restore(item.modelData.id)
                    }
                    RibbonButton {
                        objectName: "trashPurge" + item.index
                        iconName: "delete"
                        tip: qsTr("Delete for good")
                        onClicked: purgeDialog.ask(item.modelData.id, item.modelData.name)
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
            objectName: "trashEmpty"
            Layout.alignment: Qt.AlignLeft
            enabled: list.count > 0
            iconName: "delete"
            text: qsTr("Empty trash…")
            onClicked: purgeDialog.ask("", "")
        }
    }

    // Elsewhere than the button that asked, so a double click doesn't answer it.
    AppDialog {
        id: purgeDialog
        objectName: "purgeDialog"
        /// "" for everything in the trash.
        property string trashId
        property string name
        function ask(id, label) {
            trashId = id
            name = label
            open()
        }
        parent: Overlay.overlay
        title: trashId.length > 0 ? qsTr("Delete “%1” for good?").arg(name) : qsTr("Delete everything for good?")
        message: qsTr("This can't be undone.")
        acceptText: qsTr("Delete")
        destructive: true
        acceptButton.objectName: "confirmPurge"
        onAccepted: {
            if (trashId.length > 0)
                AppController.purgeFromTrash(trashId)
            else
                AppController.emptyTrash()
            dialog.reload()
        }
    }
}

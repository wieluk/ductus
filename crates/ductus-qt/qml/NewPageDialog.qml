import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

// Name, place and paper of a new page before it exists: a notebook, one of its sections or the Inbox.
AppDialog {
    id: dialog

    property string folder
    property var targets: []
    property string kind: "endless"
    property string pattern: "dotted"

    function show(target) {
        targets = AppController.pageTargets()
        folder = target.length > 0 ? target : AppController.defaultPageFolder()
        // A folder that is no notebook (opened from Folders) is offered as it is.
        if (!targets.some(t => t.path === folder))
            targets = [{ path: folder, name: folder.split("/").join(" › ") }].concat(targets)
        nameField.text = qsTr("Untitled page")
        const paper = AppController.newPagePaper()
        kind = paper.kind
        pattern = paper.pattern
        landscape.checked = paper.landscape
        open()
    }

    objectName: "newPageDialog"
    help: "newPage"
    preferredWidth: 480
    title: qsTr("New page")
    acceptText: qsTr("Create")
    acceptButton.enabled: nameField.valid
    onOpened: nameField.focusAll()
    onAccepted: AppController.addPage(folder, nameField.text,
                                      { kind: kind, landscape: landscape.checked && kind !== "endless", pattern: pattern })

    component Caption: Note {
        Layout.topMargin: 8
    }

    body: ColumnLayout {
        spacing: 6
        Caption {
            Layout.topMargin: 0
            text: qsTr("Name")
        }
        NameField {
            id: nameField
            fieldName: "newPageName"
            Layout.fillWidth: true
            onAccepted: if (dialog.acceptButton.enabled) dialog.accept()
        }
        Caption { text: qsTr("Saved in") }
        AppComboBox {
            objectName: "newPageWhere"
            Accessible.name: qsTr("Saved in")
            Layout.fillWidth: true
            model: dialog.targets
            textRole: "name"
            valueRole: "path"
            currentIndex: dialog.targets.findIndex(t => t.path === dialog.folder)
            onActivated: dialog.folder = currentValue
            ToolTip.visible: hovered && !popup.visible
            ToolTip.delay: 600
            ToolTip.text: {
                AppController.libraryPath // placeLabel() follows it.
                return qsTr("Folder: %1").arg(AppController.placeLabel(dialog.folder))
            }
        }
        Caption { text: qsTr("Paper") }
        Flow {
            Layout.fillWidth: true
            spacing: 6
            Repeater {
                model: Papers.sizes
                delegate: RibbonButton {
                    required property var modelData
                    objectName: "newPageKind_" + modelData.key
                    text: modelData.label
                    tip: modelData.tip
                    choice: true
                    checked: dialog.kind === modelData.key
                    onClicked: dialog.kind = modelData.key
                }
            }
            AppCheckBox {
                id: landscape
                objectName: "newPageTurned"
                enabled: dialog.kind !== "endless"
                text: qsTr("Landscape")
            }
        }
        GridLayout {
            Layout.fillWidth: true
            columns: dialog.availableWidth < 380 ? 4 : 7
            columnSpacing: 4
            rowSpacing: 4
            uniformCellWidths: true
            Repeater {
                model: Papers.patterns
                delegate: TipButton {
                    id: tile
                    required property var modelData
                    readonly property bool chosen: dialog.pattern === modelData.key
                    objectName: "newPagePaper_" + modelData.key
                    Layout.fillWidth: true
                    implicitHeight: 70
                    text: modelData.label
                    tip: modelData.tip
                    onClicked: dialog.pattern = modelData.key
                    background: Rectangle {
                        radius: Theme.radius
                        color: tile.chosen ? Theme.checked : tile.hovered ? Theme.hover : "transparent"
                        border.width: 1
                        border.color: tile.chosen ? Theme.accent : Theme.separator
                    }
                    contentItem: Item {
                        Icon {
                            anchors.horizontalCenter: parent.horizontalCenter
                            y: 8
                            size: 36
                            icon: "pattern-" + tile.modelData.key
                            color: Theme.text
                        }
                        Label {
                            anchors.bottom: parent.bottom
                            anchors.bottomMargin: 6
                            width: parent.width
                            horizontalAlignment: Text.AlignHCenter
                            text: tile.text
                            color: Theme.text
                            font.pixelSize: 11
                            elide: Text.ElideRight
                        }
                    }
                }
            }
        }
    }
}

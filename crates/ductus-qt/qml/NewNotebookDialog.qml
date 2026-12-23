import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

// A notebook's name and where it is saved, or an existing folder turned into a notebook.
AppDialog {
    id: dialog

    property alias location: place.location
    /// The folder itself becomes the notebook; nothing new is created.
    property bool markOnly: false

    function show(where) {
        markOnly = false
        location = where
        place.browsing = false
        ownFolder.checked = true
        nameField.text = qsTr("New notebook")
        open()
    }

    function showForFolder(folder) {
        markOnly = true
        location = folder
        place.browsing = false
        nameField.text = folder.split("/").pop()
        open()
    }

    objectName: "newNotebookDialog"
    help: "notebooks"
    title: markOnly ? qsTr("Make this folder a notebook") : qsTr("New notebook")
    acceptText: markOnly ? qsTr("Make notebook") : qsTr("Create")
    /// Only a new folder takes the name on disk; a marked one just shows it.
    readonly property bool newFolder: ownFolder.checked && !markOnly
    // The library folder itself is no notebook.
    acceptButton.enabled: nameField.valid && (newFolder || location.length > 0)
    onOpened: nameField.focusAll()
    onAccepted: AppController.addNotebook(location, nameField.text, newFolder)

    contentItem: ColumnLayout {
        spacing: 6
        Note {
            text: qsTr("Name")
        }
        NameField {
            id: nameField
            fieldName: "newNotebookName"
            fileName: dialog.newFolder
            Layout.fillWidth: true
            onAccepted: if (dialog.acceptButton.enabled) dialog.accept()
        }
        PlacePicker {
            id: place
            Layout.fillWidth: true
            title: dialog.markOnly ? qsTr("Folder") : qsTr("Saved in")
            changeable: !dialog.markOnly
        }
        AppCheckBox {
            id: ownFolder
            objectName: "newNotebookOwnFolder"
            visible: !dialog.markOnly
            checked: true
            text: qsTr("In a new folder with its name")
        }
        Note {
            Layout.fillWidth: true
            text: !dialog.newFolder
                  ? qsTr("The folder keeps its name on disk; the notebook shows as “%1”.").arg(nameField.text.trim())
                  : qsTr("Creates the folder “%1” with a first page.").arg(AppController.placeLabel(dialog.location) + " › " + nameField.text.trim())
            font.pixelSize: 11
        }
    }
}

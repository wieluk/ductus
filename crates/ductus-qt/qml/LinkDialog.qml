import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

// Picks the page or PDF a link leads to.
AppDialog {
    id: dialog

    /// The page written on, offered only as a PDF, whose pages may link to each other.
    required property string page
    property var targets: []
    readonly property var target: targets[list.currentIndex] || null
    readonly property bool isPdf: target !== null && AppController.isPdf(target.path)

    /// Asked of the PDF only once a page is typed: a large file takes a moment.
    readonly property bool numbered: isPdf && sheetField.text.length > 0
    readonly property int pages: numbered ? AppController.pdfPages(target.path) : 0
    /// 0 pages is a PDF that can't be read now.
    readonly property bool beyond: numbered && (sheetField.number === 0 || pages > 0 && sheetField.number > pages)

    /// `sheet` is a page of a PDF, or -1.
    signal picked(string path, string title, int sheet)

    function show() {
        field.text = ""
        sheetField.text = ""
        run()
        open()
    }

    function run() {
        targets = AppController.pagesNamed(field.text).filter(t => t.path !== page || AppController.isPdf(t.path))
        list.currentIndex = targets.length > 0 ? 0 : -1
        list.positionViewAtBeginning()
    }

    objectName: "linkDialog"
    help: "links"
    title: qsTr("Link to page")
    acceptText: qsTr("Insert link")
    acceptButton.objectName: "linkConfirm"
    acceptButton.enabled: target !== null && !beyond
    onOpened: field.forceActiveFocus()
    onAccepted: picked(target.path, target.title, isPdf ? sheetField.number - 1 : -1)

    body: ColumnLayout {
        spacing: 8
        AppTextField {
            id: field
            objectName: "linkSearch"
            Layout.fillWidth: true
            placeholderText: qsTr("Page name")
            onTextEdited: dialog.run()
            Keys.onDownPressed: list.incrementCurrentIndex()
            Keys.onUpPressed: list.decrementCurrentIndex()
            onAccepted: if (dialog.acceptButton.enabled) dialog.accept()
        }
        AppListView {
            id: list
            objectName: "linkTargets"
            Layout.fillWidth: true
            Layout.preferredHeight: 260
            model: dialog.targets
            delegate: AbstractButton {
                id: row
                required property var modelData
                required property int index
                objectName: "linkTarget" + index
                text: modelData.title
                width: ListView.view.width
                height: 44
                focusPolicy: Qt.NoFocus
                onClicked: list.currentIndex = index
                onDoubleClicked: if (dialog.acceptButton.enabled) dialog.accept()
                background: Rectangle {
                    radius: Theme.radius
                    color: row.ListView.isCurrentItem ? Theme.checked : row.hovered ? Theme.hover : "transparent"
                }
                contentItem: RowLayout {
                    spacing: 10
                    Icon {
                        Layout.leftMargin: 8
                        size: 18
                        icon: AppController.isPdf(row.modelData.path) ? "pdf" : "page"
                    }
                    RowText {
                        spacing: 0
                        title: row.modelData.title
                        detail: row.modelData.location
                    }
                }
            }
            Note {
                anchors.centerIn: parent
                visible: list.count === 0
                text: qsTr("Nothing found.")
            }
        }
        // Kept in the layout, so the dialog doesn't jump between pages and PDFs.
        RowLayout {
            opacity: dialog.isPdf ? 1 : 0
            enabled: dialog.isPdf
            spacing: 8
            Label {
                text: qsTr("Page of the PDF")
                color: Theme.text
                font.pixelSize: 13
            }
            NumberField {
                id: sheetField
                objectName: "linkSheet"
                Layout.preferredWidth: 72
                placeholderText: "1"
                Accessible.name: qsTr("Page of the PDF")
                wrong: dialog.beyond
                onAccepted: if (dialog.acceptButton.enabled) dialog.accept()
            }
            Note {
                objectName: "linkSheets"
                visible: dialog.pages > 0
                text: "/ " + dialog.pages
                color: dialog.beyond ? Theme.danger : Theme.textMuted
            }
        }
    }
}

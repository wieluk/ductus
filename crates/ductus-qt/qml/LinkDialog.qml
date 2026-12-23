import QtQuick
import QtQuick.Controls
import QtQuick.Controls.impl
import QtQuick.Layouts
import Ductus

// Picks the page or PDF a link leads to.
AppDialog {
    id: dialog

    /// The page written on, offered only as a PDF, whose pages may link to each other.
    required property string page
    property var targets: []
    readonly property var target: targets[list.currentIndex] || null
    readonly property bool isPdf: target !== null && target.path.toLowerCase().endsWith(".pdf")

    /// `sheet` is a page of a PDF, or -1.
    signal picked(string path, string title, int sheet)

    function show() {
        field.text = ""
        sheetField.text = ""
        run()
        open()
    }

    function run() {
        targets = AppController.pagesNamed(field.text).filter(t => t.path !== page || t.path.toLowerCase().endsWith(".pdf"))
        list.currentIndex = targets.length > 0 ? 0 : -1
        list.positionViewAtBeginning()
    }

    objectName: "linkDialog"
    help: "links"
    title: qsTr("Link to page")
    acceptText: qsTr("Insert link")
    acceptButton.objectName: "linkConfirm"
    acceptButton.enabled: target !== null
    onOpened: field.forceActiveFocus()
    onAccepted: picked(target.path, target.title, isPdf && sheetField.acceptableInput ? parseInt(sheetField.text) - 1 : -1)

    contentItem: ColumnLayout {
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
        ListView {
            id: list
            objectName: "linkTargets"
            Layout.fillWidth: true
            Layout.preferredHeight: 260
            clip: true
            model: dialog.targets
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: AppScrollBar {}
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
                onDoubleClicked: dialog.accept()
                background: Rectangle {
                    radius: Theme.radius
                    color: row.ListView.isCurrentItem ? Theme.checked : row.hovered ? Theme.hover : "transparent"
                }
                contentItem: RowLayout {
                    spacing: 10
                    IconImage {
                        Layout.leftMargin: 8
                        sourceSize: Qt.size(18, 18)
                        color: Theme.textMuted
                        source: Qt.resolvedUrl(row.modelData.path.toLowerCase().endsWith(".pdf") ? "icons/pdf.svg"
                                                                                               : "icons/page.svg")
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        Label {
                            Layout.fillWidth: true
                            text: row.modelData.title
                            textFormat: Text.PlainText
                            color: Theme.text
                            font.pixelSize: 13
                            elide: Text.ElideRight
                        }
                        Label {
                            Layout.fillWidth: true
                            visible: text.length > 0
                            text: row.modelData.location
                            textFormat: Text.PlainText
                            color: Theme.textMuted
                            font.pixelSize: 11
                            elide: Text.ElideMiddle
                        }
                    }
                }
            }
            Label {
                anchors.centerIn: parent
                visible: list.count === 0
                text: qsTr("Nothing found.")
                color: Theme.textMuted
                font.pixelSize: 12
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
            AppTextField {
                id: sheetField
                objectName: "linkSheet"
                Layout.preferredWidth: 72
                placeholderText: "1"
                inputMethodHints: Qt.ImhDigitsOnly
                validator: IntValidator { bottom: 1; top: 99999 }
                onAccepted: if (dialog.acceptButton.enabled) dialog.accept()
            }
        }
    }
}

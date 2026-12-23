import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

// The open page's sheets, drawn small, and the PDF's table of contents.
Rectangle {
    id: panel

    required property InkCanvas canvas
    property bool onLeft: false
    property bool showContents: false
    property var contents: []

    color: Theme.sidebar

    function refresh() {
        contents = visible ? canvas.contents() : []
        if (contents.length === 0)
            showContents = false
    }

    function askPage() {
        pageField.forceActiveFocus()
        pageField.selectAll()
    }

    onVisibleChanged: refresh()
    Component.onCompleted: refresh()

    Connections {
        target: panel.canvas
        // Another page, or one that grew.
        function onPageStyleChanged() { panel.refresh() }
        function onSheetsChanged() {
            if (!pages.moving)
                pages.positionViewAtIndex(panel.canvas.currentSheet, ListView.Contain)
        }
    }

    // Presses beside the pages don't reach the page beneath.
    MouseArea { anchors.fill: parent }

    Rectangle {
        x: panel.onLeft ? parent.width - 1 : 0
        width: 1
        height: parent.height
        color: Theme.sidebarBorder
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 6
        spacing: 6

        RowLayout {
            Layout.fillWidth: true
            visible: panel.contents.length > 0
            spacing: 2
            RibbonButton {
                objectName: "pagesTab"
                Layout.fillWidth: true
                implicitHeight: 30
                text: qsTr("Pages")
                checkable: true
                checked: !panel.showContents
                onClicked: panel.showContents = false
            }
            RibbonButton {
                objectName: "contentsTab"
                Layout.fillWidth: true
                implicitHeight: 30
                text: qsTr("Contents")
                tip: qsTr("The PDF's table of contents")
                checkable: true
                checked: panel.showContents
                onClicked: panel.showContents = true
            }
        }

        ListView {
            id: pages
            objectName: "pagesList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: !panel.showContents
            clip: true
            spacing: 10
            model: panel.visible ? panel.canvas.sheetCount : 0
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: AppScrollBar {}
            delegate: AbstractButton {
                id: page
                required property int index
                readonly property bool current: panel.canvas.currentSheet === index
                objectName: "sheet_" + index
                width: ListView.view.width
                height: picture.height + number.implicitHeight + 8
                focusPolicy: Qt.NoFocus
                Accessible.name: qsTr("Page %1").arg(index + 1)
                onClicked: panel.canvas.focusSheet(index)
                contentItem: Item {
                    Rectangle {
                        anchors.fill: picture
                        anchors.margins: -2
                        color: "transparent"
                        border.width: page.current ? 2 : 1
                        border.color: page.current ? Theme.accent : Theme.separator
                    }
                    SheetThumbnail {
                        id: picture
                        objectName: "sheetPicture_" + page.index
                        canvas: panel.canvas
                        sheet: page.index
                        // Room for the scroll bar at both sides, so the page stays centred.
                        width: page.width - 28
                        height: Math.round(width * aspect)
                        anchors.horizontalCenter: parent.horizontalCenter
                        y: 2
                    }
                    Label {
                        id: number
                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.top: picture.bottom
                        anchors.topMargin: 4
                        text: page.index + 1
                        color: page.current ? Theme.accent : Theme.textMuted
                        font.pixelSize: 11
                        font.weight: page.current ? Font.DemiBold : Font.Normal
                    }
                }
                background: null
            }
        }

        ListView {
            objectName: "contentsList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: panel.showContents
            clip: true
            model: panel.showContents ? panel.contents : []
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: AppScrollBar {}
            delegate: AbstractButton {
                id: entry
                required property var modelData
                required property int index
                objectName: "contents_" + index
                width: ListView.view.width
                height: 28
                focusPolicy: Qt.NoFocus
                onClicked: panel.canvas.focusSheet(modelData.sheet)
                contentItem: Label {
                    leftPadding: 6 + 10 * entry.modelData.depth
                    rightPadding: 6
                    verticalAlignment: Text.AlignVCenter
                    text: entry.modelData.title
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    color: panel.canvas.currentSheet === entry.modelData.sheet ? Theme.accent : Theme.text
                    font.pixelSize: 12
                }
                background: Rectangle {
                    radius: Theme.radius
                    color: entry.hovered ? Theme.hover : "transparent"
                }
                ToolTip.visible: hovered
                ToolTip.delay: 600
                ToolTip.text: qsTr("%1, page %2").arg(modelData.title).arg(modelData.sheet + 1)
            }
        }

        RowLayout {
            Layout.alignment: Qt.AlignHCenter
            spacing: 6
            AppTextField {
                id: pageField
                objectName: "pageField"
                Layout.preferredWidth: 48
                implicitHeight: 28
                leftPadding: 4
                rightPadding: 4
                horizontalAlignment: Text.AlignHCenter
                font.pixelSize: 12
                inputMethodHints: Qt.ImhDigitsOnly
                validator: IntValidator { bottom: 1; top: Math.max(1, panel.canvas.sheetCount) }
                Accessible.name: qsTr("Go to page")
                text: panel.canvas.currentSheet + 1
                // Typing replaces the binding; leaving the field brings it back.
                function follow() { text = Qt.binding(() => panel.canvas.currentSheet + 1) }
                onAccepted: {
                    panel.canvas.focusSheet(parseInt(text) - 1)
                    panel.canvas.forceActiveFocus()
                }
                onActiveFocusChanged: if (!activeFocus) follow()
                Keys.onEscapePressed: panel.canvas.forceActiveFocus()
            }
            Label {
                objectName: "pageCount"
                text: "/ " + panel.canvas.sheetCount
                color: Theme.textMuted
                font.pixelSize: 12
            }
        }
    }
}

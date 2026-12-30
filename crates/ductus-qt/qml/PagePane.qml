import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

// One half of the page area: its tabs, where its page is saved, and the page itself.
ColumnLayout {
    id: pane

    /// Declared by the window, which keeps its settings; it lies under this half's layers.
    required property InkCanvas canvas
    required property ApplicationWindow window
    default property alias pageContent: area.data
    property alias mathSyntax: mathLayer.syntax
    property alias mathFavorites: mathLayer.favoritesJson
    property alias mathCategory: mathLayer.category
    readonly property alias area: area
    /// Its top edge, below the tabs.
    readonly property real areaTop: areaRow.y
    /// The ribbon, pen bar and keys act on this half.
    readonly property bool active: AppController.canvas === pane.canvas
    readonly property var pages: active ? AppController.openPages : AppController.otherPages
    readonly property string page: active ? AppController.currentPage : AppController.otherPage
    /// The height its recording bar takes at the bottom.
    readonly property real barHeight: soundBar.visible ? soundBar.height + 10 : 0
    /// How much of that the pen bar has to leave free too.
    readonly property real barsBelow: soundBar.visible && soundBar.wholeWidth ? soundBar.height + 10 : 0
    /// Too narrow for the pages beside the page: they lie over it, until one is picked.
    readonly property bool pagesDrawer: width < 460
    property bool pagesOpen: false
    readonly property bool pagesShown: pagesDrawer ? pagesOpen && active : window.pagesPanelVisible
    function showPages(on) {
        if (pagesDrawer)
            pagesOpen = on
        else
            window.pagesPanelVisible = on
    }
    onPageChanged: pagesOpen = false
    /// Room the selection bar leaves for the pen bar.
    property real leftInset: 8
    property real rightInset: 8
    /// Where a dragged tab would go: "" nowhere, "pane" this half, "left" or "right" a new half there.
    property string dropHint

    signal newPageRequested()

    Connections {
        target: pane.canvas
        function onWebLinkTapped(url) { AppController.webLinkRequested(url) }
    }

    signal searchRequested(string text)
    signal tabDragged(string path, point scenePosition, bool dropped)

    spacing: 0

    /// Opens the pages panel with the page number selected.
    function askPage() { pagesPanel.askPage() }
    /// Opens it with a bookmark's name to be typed.
    function nameBookmark(index) { pagesPanel.nameBookmark(index) }

    PageTabs {
        Layout.fillWidth: true
        visible: pane.pages.length > 0 && !pane.window.fullScreen
        pages: pane.pages
        current: pane.page
        preview: pane.active ? AppController.previewPage : AppController.otherPreview
        focused: pane.active
        pageTitle: pane.active ? pane.window.pageTitle : AppController.displayName(pane.page)
        onTabDragged: (path, scenePosition, dropped) => pane.tabDragged(path, scenePosition, dropped)
    }

    LocationBar {
        objectName: pane.active ? "locationBar" : ""
        Layout.fillWidth: true
        page: pane.page
        visible: pane.page.length > 0 && !pane.window.fullScreen
                 // The page needs the room on a phone held sideways.
                 && pane.window.height >= 560
        onShowRequested: (path, view) => pane.window.showInSidebar(path, view)
    }

    Item {
        id: areaRow
        Layout.fillWidth: true
        Layout.fillHeight: true

        Item {
            id: area
            readonly property real taken: pagesPanel.visible && !pane.pagesDrawer ? pagesPanel.width : 0
            x: pagesPanel.onLeft ? taken : 0
            width: parent.width - taken
            height: parent.height
            clip: true

            // Plain desk instead of an empty page that can't be written on.
            Rectangle {
                anchors.fill: parent
                color: Theme.desk
                visible: !pane.canvas.enabled
            }

            ColumnLayout {
                objectName: pane.active ? "noPage" : ""
                anchors.centerIn: parent
                width: Math.min(360, parent.width - 40)
                visible: !pane.canvas.enabled
                spacing: 12
                Label {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.WordWrap
                    text: qsTr("No page open")
                    color: Theme.text
                    font.pixelSize: 18
                    font.weight: Font.DemiBold
                }
                Note {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    text: qsTr("Pick a page in the notebook list, or start a new one.")
                    font.pixelSize: 13
                }
                RibbonButton {
                    objectName: "noPageNewPage"
                    Layout.alignment: Qt.AlignHCenter
                    iconName: "page-add"
                    text: qsTr("New page…")
                    onClicked: pane.newPageRequested()
                }
            }

            TextLayer {
                objectName: pane.active ? "textLayer" : ""
                anchors.fill: parent
                canvas: pane.canvas
                page: pane.page
                onSearchRequested: (text) => pane.searchRequested(text)
                leftInset: pane.leftInset
                rightInset: pane.rightInset
            }

            MathLayer {
                id: mathLayer
                objectName: pane.active ? "mathLayer" : ""
                anchors.fill: parent
                canvas: pane.canvas
                leftInset: pane.leftInset
                rightInset: pane.rightInset
            }

            Ruler {
                anchors.fill: parent
                canvas: pane.canvas
            }

            SelectionBar {
                objectName: pane.active ? "selectionBar" : ""
                canvas: pane.canvas
                leftInset: pane.leftInset
                rightInset: pane.rightInset
            }

            PdfTextBar {
                objectName: pane.active ? "pdfTextLayer" : ""
                canvas: pane.canvas
                leftInset: pane.leftInset
                rightInset: pane.rightInset
                onSearchRequested: (text) => pane.searchRequested(text)
            }

            SoundBar {
                id: soundBar
                objectName: pane.active ? "soundBar" : ""
                leftInset: pane.leftInset
                rightInset: pane.rightInset
                // The audience doesn't get to see another page.
                pageOffered: !pane.window.presenting
                anchors.bottom: parent.bottom
                // Above the presenting bar.
                anchors.bottomMargin: pane.window.presenting ? 64 : 10
                canvas: pane.canvas
                page: pane.page
                active: pane.active
                onPageRequested: (path) => AppController.openPage(path)
            }

            BackBar {
                objectName: pane.active ? "backBar" : ""
                anchors.left: parent.left
                anchors.leftMargin: pane.leftInset
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 10 + pane.barHeight
                canvas: pane.canvas
            }

            // In a split, the half the ribbon and keys act on.
            Rectangle {
                anchors.fill: parent
                visible: pane.window.split && pane.active
                color: "transparent"
                border.width: 2
                border.color: Qt.alpha(Theme.accent, 0.6)
            }

            // Where a dragged tab lands.
            Rectangle {
                x: pane.dropHint === "right" ? parent.width / 2 : 0
                width: pane.dropHint === "pane" ? parent.width : parent.width / 2
                height: parent.height
                visible: pane.dropHint.length > 0
                color: Qt.alpha(Theme.accent, 0.12)
                border.width: 2
                border.color: Theme.accent
            }
        }

        Rectangle {
            anchors.fill: parent
            visible: pane.pagesDrawer && pagesPanel.visible
            color: "#66000000"
            MouseArea {
                anchors.fill: parent
                onClicked: pane.pagesOpen = false
            }
        }

        PagesPanel {
            id: pagesPanel
            objectName: pane.active ? "pagesPanel" : ""
            // On the side the pen bar isn't.
            x: onLeft ? 0 : parent.width - width
            width: pane.pagesDrawer ? Math.max(136, Math.min(200, parent.width - (onLeft ? pane.rightInset : pane.leftInset)))
                                    : 156
            height: parent.height
            onGone: pane.pagesOpen = false
            visible: pane.pagesShown && pane.canvas.enabled && !pane.window.presenting
                     // On an endless page there are only bookmarks to show.
                     && (pane.canvas.sheetCount > 0 || pane.canvas.bookmarks.length > 0)
            canvas: pane.canvas
            onLeft: pane.window.penBarRight
            onInsertPdfRequested: (after) => pane.window.askInsertedPdf(pane.canvas, after)
        }
    }
}

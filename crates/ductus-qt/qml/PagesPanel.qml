import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

// The open page's sheets, drawn small, the PDF's table of contents, and the bookmarks.
Rectangle {
    id: panel

    required property InkCanvas canvas
    property bool onLeft: false
    /// Picked by hand; what there is none of isn't shown.
    property string view: "pages"
    readonly property bool hasSheets: canvas.sheetCount > 0
    readonly property string shown: view === "bookmarks" || !hasSheets ? "bookmarks"
                                  : view === "contents" && contents.length > 0 ? "contents" : "pages"
    /// The bookmark whose name is being typed.
    property int renaming: -1
    property var contents: []

    /// A PDF's pages go after this one.
    signal insertPdfRequested(int after)
    /// A place on the page was gone to.
    signal gone()

    color: Theme.sidebar

    function refresh() { contents = visible ? canvas.contents() : [] }

    function bookmarked(sheet) { return canvas.bookmarks.some(b => b.sheet === sheet) }

    function removeBookmark(index) { canvas.removeBookmark(index) }

    function nameBookmark(index) {
        // Undone meanwhile.
        if (index >= canvas.bookmarks.length)
            return
        view = "bookmarks"
        renaming = index
        bookmarkField.text = canvas.bookmarks[index].title
        bookmarkField.forceActiveFocus()
        bookmarkField.selectAll()
        bookmarkList.positionViewAtIndex(index, ListView.Contain)
    }

    function askPage() {
        view = "pages"
        pageField.forceActiveFocus()
        pageField.selectAll()
    }

    readonly property alias sheets: pages
    /// A PDF's pages can be moved, turned, deleted and added.
    readonly property bool arrangeable: canvas.pageKind === "pdf"
    /// Pages picked with Ctrl or Shift, which are arranged together.
    property var picked: []
    property int pickedFrom: 0
    /// The page the menu or the pointer has hold of.
    property int held: -1
    property bool dragging: false
    property real dragY: 0
    /// The page the dragged ones go before.
    readonly property int dropAt: {
        if (!dragging)
            return -1
        const y = dragY + pages.contentY
        for (let i = 0; i < pages.count; i++) {
            const item = pages.itemAtIndex(i)
            // Anywhere on a page further up goes before it, anywhere on one further down after it.
            if (item && y < item.y + (i > held ? 0 : item.height))
                return i
        }
        // Pages further up aren't made.
        return pages.itemAtIndex(pages.count - 1) ? pages.count : -1
    }

    function targets() {
        return picked.includes(held) ? picked.slice().sort((a, b) => a - b) : held < 0 ? [] : [held]
    }

    function pick(index, modifiers) {
        if (arrangeable && modifiers & Qt.ShiftModifier) {
            const [first, last] = [Math.min(pickedFrom, index), Math.max(pickedFrom, index)]
            picked = Array.from({ length: last - first + 1 }, (_, i) => first + i)
            return
        }
        if (arrangeable && modifiers & Qt.ControlModifier) {
            const others = picked.length > 0 ? picked : [canvas.currentSheet]
            picked = others.includes(index) ? others.filter(i => i !== index) : others.concat(index)
            pickedFrom = index
            return
        }
        picked = []
        pickedFrom = index
        canvas.focusSheet(index)
        gone()
    }

    function all() { return Array.from({ length: canvas.sheetCount }, (_, i) => ({ from: i })) }

    /// Shows the first of the pages worked on, which stay picked.
    function arranged(list, moved) {
        const many = picked.includes(held)
        if (!AppController.arrangePages(canvas, list))
            return false
        const now = list.map((page, i) => moved.includes(page.from) && !page.blank ? i : -1).filter(i => i >= 0)
        picked = many ? now : []
        if (now.length > 0)
            canvas.focusSheet(now[0])
        return true
    }

    function turn(turns) {
        const which = targets()
        arranged(all().map(p => which.includes(p.from) ? { from: p.from, turns: turns } : p), which)
    }

    /// Puts the pages before the one now at `index`.
    function moveTo(index) {
        const which = targets()
        const rest = all().filter(p => !which.includes(p.from))
        let at = rest.findIndex(p => p.from >= index)
        if (at < 0)
            at = rest.length
        rest.splice(at, 0, ...which.map(i => ({ from: i })))
        if (rest.some((p, i) => p.from !== i))
            arranged(rest, which)
    }

    function addBlank() {
        const which = targets()
        const after = which[which.length - 1]
        const list = all()
        list.splice(after + 1, 0, { from: after, blank: true })
        picked = []
        if (AppController.arrangePages(canvas, list))
            canvas.focusSheet(after + 1)
    }

    function remove() {
        const which = targets()
        picked = []
        if (!AppController.arrangePages(canvas, all().filter(p => !which.includes(p.from))))
            return
        AppController.pagesDeleted(canvas, which.length)
    }

    function openMenu(index, item, x, y) {
        held = index
        menu.popup(item, x, y)
    }

    // Only a PDF's pages can be arranged.
    component ArrangeItem: AppMenuItem { visible: panel.arrangeable }

    AppMenu {
        id: menu
        objectName: "sheetMenu"
        // Also while it fades out.
        enabled: panel.held >= 0
        readonly property var sheets: panel.targets()
        readonly property int last: sheets.length > 0 ? sheets[sheets.length - 1] : -1
        AppMenuItem {
            objectName: "sheetBookmark"
            text: panel.bookmarked(panel.held) ? qsTr("Remove bookmark") : qsTr("Add bookmark")
            onTriggered: panel.canvas.toggleBookmark(panel.held)
        }
        AppMenuSeparator { visible: panel.arrangeable }
        ArrangeItem {
            objectName: "sheetTurnLeft"
            text: qsTr("Rotate left")
            onTriggered: panel.turn(3)
        }
        ArrangeItem {
            objectName: "sheetTurnRight"
            text: qsTr("Rotate right")
            onTriggered: panel.turn(1)
        }
        AppMenuSeparator { visible: panel.arrangeable }
        ArrangeItem {
            objectName: "sheetUp"
            text: qsTr("Move up")
            enabled: menu.sheets[0] > 0
            onTriggered: panel.moveTo(menu.sheets[0] - 1)
        }
        ArrangeItem {
            objectName: "sheetDown"
            text: qsTr("Move down")
            enabled: menu.last < panel.canvas.sheetCount - 1
            onTriggered: panel.moveTo(menu.last + 2)
        }
        AppMenuSeparator { visible: panel.arrangeable }
        ArrangeItem {
            objectName: "sheetAddBlank"
            text: qsTr("Add blank page after")
            onTriggered: panel.addBlank()
        }
        ArrangeItem {
            objectName: "sheetInsertPdf"
            text: qsTr("Insert pages of a PDF after…")
            onTriggered: panel.insertPdfRequested(menu.last)
        }
        ArrangeItem {
            objectName: "sheetDelete"
            text: menu.sheets.length > 1 ? qsTr("Delete %n page(s)", "", menu.sheets.length) : qsTr("Delete page")
            enabled: menu.sheets.length < panel.canvas.sheetCount
            onTriggered: panel.remove()
        }
    }

    onVisibleChanged: refresh()
    Component.onCompleted: refresh()

    Connections {
        target: panel.canvas
        // What was picked, and what the menu is for, were the pages of the one before.
        function onDocumentOpened() {
            menu.close()
            panel.held = -1
            panel.picked = []
            panel.pickedFrom = 0
            panel.dragging = false
        }
        // Another page, or one that grew.
        function onPageStyleChanged() {
            panel.refresh()
            panel.renaming = -1
        }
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
        id: rows
        anchors.fill: parent
        anchors.margins: 6
        spacing: 6

        RowLayout {
            Layout.fillWidth: true
            visible: panel.hasSheets
            spacing: 2
            Repeater {
                model: [
                    { view: "pages", icon: "pages", name: qsTr("Pages") },
                    { view: "contents", icon: "contents", name: qsTr("The PDF's table of contents") },
                    { view: "bookmarks", icon: "bookmark", name: qsTr("Bookmarks") }
                ]
                delegate: RibbonButton {
                    required property var modelData
                    objectName: modelData.view + "Tab"
                    visible: modelData.view !== "contents" || panel.contents.length > 0
                    Layout.fillWidth: true
                    implicitHeight: 30
                    iconName: modelData.icon
                    tip: modelData.name
                    checked: panel.shown === modelData.view
                    onClicked: panel.view = modelData.view
                }
            }
        }

        AppListView {
            id: pages
            objectName: "pagesList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: panel.shown === "pages"
            spacing: 10
            model: panel.visible ? panel.canvas.sheetCount : 0

            Rectangle {
                parent: pages
                visible: panel.dropAt >= 0
                readonly property Item next: visible ? pages.itemAtIndex(panel.dropAt) : null
                readonly property Item last: visible ? pages.itemAtIndex(panel.dropAt - 1) : null
                y: (next ? next.y - 7 : last ? last.y + last.height + 2 : 0) - pages.contentY
                width: parent.width
                height: 3
                radius: 1.5
                color: Theme.accent
            }
            EdgeScroller {
                list: panel.sheets
                dragging: panel.dragging
                at: panel.dragY
                edge: 40
            }

            delegate: Item {
                id: page
                required property int index
                readonly property bool current: panel.canvas.currentSheet === index
                readonly property bool picked: panel.picked.includes(index)
                objectName: "sheet_" + index
                width: ListView.view.width
                height: picture.height + number.implicitHeight + 8
                opacity: panel.dragging && panel.targets().includes(index) ? 0.4 : 1
                Accessible.role: Accessible.Button
                Accessible.name: qsTr("Page %1").arg(index + 1)
                Accessible.onPressAction: panel.canvas.focusSheet(index)
                MouseArea {
                    anchors.fill: parent
                    acceptedButtons: Qt.LeftButton | Qt.RightButton
                    /// A mouse drags right away; fingers and pens scroll the list unless they hold first.
                    property bool lifted: false
                    property bool byMouse: false
                    property bool moved: false
                    property point start
                    preventStealing: lifted
                    onPressed: (mouse) => {
                        byMouse = mouse.source === Qt.MouseEventNotSynthesized
                        lifted = byMouse && mouse.button === Qt.LeftButton
                        moved = false
                        start = Qt.point(mouse.x, mouse.y)
                    }
                    onPressAndHold: (mouse) => {
                        if (mouse.button === Qt.LeftButton && panel.arrangeable && !moved)
                            lifted = true
                        if (lifted && !byMouse)
                            panel.held = page.index
                    }
                    onPositionChanged: (mouse) => {
                        if (!moved && Math.hypot(mouse.x - start.x, mouse.y - start.y) < 8)
                            return
                        moved = true
                        if (!lifted || !panel.arrangeable)
                            return
                        panel.held = page.index
                        panel.dragY = mapToItem(pages, mouse.x, mouse.y).y
                        panel.dragging = true
                    }
                    onReleased: (mouse) => {
                        const to = panel.dropAt
                        const dragged = panel.dragging
                        panel.dragging = false
                        const held = lifted && !byMouse
                        lifted = false
                        if (dragged) {
                            // The list is made anew, and this with it.
                            if (to >= 0)
                                Qt.callLater(panel.moveTo, to)
                        } else if (held || mouse.button === Qt.RightButton) {
                            panel.openMenu(page.index, page, mouse.x, mouse.y)
                        } else if (!moved) {
                            panel.pick(page.index, mouse.modifiers)
                        }
                    }
                    onCanceled: {
                        panel.dragging = false
                        lifted = false
                    }
                }
                Item {
                    anchors.fill: parent
                    Rectangle {
                        visible: page.picked
                        anchors.fill: parent
                        anchors.topMargin: -3
                        radius: Theme.radius
                        color: Theme.checked
                    }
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
                    Icon {
                        size: 18
                        objectName: "sheetFlag_" + page.index
                        visible: panel.bookmarked(page.index)
                        anchors.right: picture.right
                        anchors.rightMargin: 2
                        y: -1
                        icon: "bookmark-set"
                        color: Theme.accent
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
            }
        }

        AppListView {
            objectName: "contentsList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: panel.shown === "contents"
            model: panel.shown === "contents" ? panel.contents : []
            delegate: TipButton {
                id: entry
                required property var modelData
                required property int index
                objectName: "contents_" + index
                width: ListView.view.width
                height: 28
                onClicked: {
                    panel.canvas.jumpToSheet(modelData.sheet)
                    panel.gone()
                }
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
                tip: qsTr("%1, page %2").arg(modelData.title).arg(modelData.sheet + 1)
            }
        }

        Note {
            visible: panel.shown === "bookmarks" && panel.canvas.bookmarks.length === 0
            Layout.fillWidth: true
            Layout.margins: 6
            text: qsTr("Mark a page to find it again quickly.")
        }
        AppListView {
            id: bookmarkList
            objectName: "bookmarksList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: panel.shown === "bookmarks"
            model: panel.canvas.bookmarks
            delegate: AbstractButton {
                id: mark
                required property var modelData
                required property int index
                readonly property bool renaming: panel.renaming === index
                readonly property string name: modelData.title.length > 0 ? modelData.title
                                             : modelData.sheet >= 0 ? qsTr("Page %1").arg(modelData.sheet + 1)
                                                                    : qsTr("Bookmark %1").arg(index + 1)
                readonly property bool here: panel.canvas.currentSheet === modelData.sheet && modelData.sheet >= 0
                objectName: "bookmark_" + index
                width: ListView.view.width
                height: 32
                focusPolicy: Qt.NoFocus
                Accessible.name: name
                onClicked: {
                    panel.canvas.focusBookmark(index)
                    panel.gone()
                }
                onPressAndHold: markMenu.popup(mark, pressX, pressY)
                TapHandler {
                    acceptedButtons: Qt.RightButton
                    onTapped: (point) => markMenu.popup(mark, point.position.x, point.position.y)
                }
                contentItem: RowLayout {
                    spacing: 2
                    Label {
                        objectName: "bookmarkName_" + mark.index
                        visible: !mark.renaming
                        Layout.fillWidth: true
                        leftPadding: 6
                        text: mark.name
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        color: mark.here ? Theme.accent : Theme.text
                        font.pixelSize: 12
                    }
                    RibbonButton {
                        objectName: "bookmarkMenu_" + mark.index
                        visible: !mark.renaming
                        implicitWidth: 26
                        implicitHeight: 28
                        padding: 4
                        iconName: "more"
                        tip: qsTr("More")
                        onClicked: markMenu.popup(this, 0, height)
                    }
                }
                background: Rectangle {
                    radius: Theme.radius
                    color: mark.hovered ? Theme.hover : "transparent"
                }
                AppMenu {
                    id: markMenu
                    AppMenuItem {
                        objectName: "bookmarkRename"
                        text: qsTr("Rename")
                        onTriggered: Qt.callLater(panel.nameBookmark, mark.index)
                    }
                    AppMenuItem {
                        objectName: "bookmarkRemove"
                        text: qsTr("Remove bookmark")
                        onTriggered: Qt.callLater(panel.removeBookmark, mark.index)
                    }
                }
            }
        }
        RibbonButton {
            objectName: "bookmarkAdd"
            readonly property bool set: panel.hasSheets && panel.bookmarked(panel.canvas.currentSheet)
            visible: panel.shown === "bookmarks"
            Layout.fillWidth: true
            iconName: set ? "bookmark-set" : "bookmark"
            text: set ? qsTr("Remove") : panel.hasSheets ? qsTr("Mark page %1").arg(panel.canvas.currentSheet + 1)
                                                         : qsTr("Mark this place")
            tip: qsTr("Mark this place, or remove its mark (Ctrl+D)")
            onClicked: {
                const added = panel.canvas.toggleBookmark()
                if (added >= 0)
                    panel.nameBookmark(added)
            }
        }

        RowLayout {
            Layout.alignment: Qt.AlignHCenter
            visible: panel.hasSheets
            spacing: 6
            NumberField {
                id: pageField
                objectName: "pageField"
                Layout.preferredWidth: 48
                implicitHeight: 28
                leftPadding: 4
                rightPadding: 4
                horizontalAlignment: Text.AlignHCenter
                font.pixelSize: 12
                highest: Math.max(1, panel.canvas.sheetCount)
                Accessible.name: qsTr("Go to page")
                text: panel.canvas.currentSheet + 1
                // Typing replaces the binding; leaving the field brings it back.
                function follow() { text = Qt.binding(() => panel.canvas.currentSheet + 1) }
                onAccepted: {
                    if (number === 0)
                        return
                    panel.canvas.jumpToSheet(number - 1)
                    panel.canvas.forceActiveFocus()
                    panel.gone()
                }
                onActiveFocusChanged: if (!activeFocus) follow()
                Keys.onEscapePressed: panel.canvas.forceActiveFocus()
            }
            Note {
                objectName: "pageCount"
                text: "/ " + panel.canvas.sheetCount
            }
            RibbonButton {
                id: arrange
                objectName: "arrangePages"
                implicitWidth: 28
                implicitHeight: 28
                padding: 4
                iconName: "more"
                tip: panel.arrangeable ? qsTr("Move, rotate or delete pages") : qsTr("More")
                onClicked: panel.openMenu(panel.picked.length > 0 ? panel.picked[0] : panel.canvas.currentSheet, arrange, 0, 0)
            }
        }
    }

    // Over the row it names, not in the list, which gives the focus to its current row.
    AppTextField {
        id: bookmarkField
        objectName: "bookmarkField"
        Accessible.name: qsTr("Name of the bookmark")
        visible: panel.renaming >= 0
        x: rows.x + bookmarkList.x
        y: rows.y + bookmarkList.y + 32 * panel.renaming - bookmarkList.contentY + 2
        width: bookmarkList.width
        implicitHeight: 28
        leftPadding: 5
        rightPadding: 5
        font.pixelSize: 12
        maximumLength: 200
        function finish(keep) {
            const index = panel.renaming
            panel.renaming = -1
            if (index >= 0 && keep)
                panel.canvas.renameBookmark(index, text)
        }
        onAccepted: panel.canvas.forceActiveFocus()
        onActiveFocusChanged: if (!activeFocus) finish(true)
        Keys.onEscapePressed: {
            finish(false)
            panel.canvas.forceActiveFocus()
        }
    }
}

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQml.Models
import Ductus

Rectangle {
    id: sidebar

    property string renaming: ""
    /// The row just shown from elsewhere, highlighted briefly.
    property string flashPath: ""
    Timer {
        id: flashTimer
        interval: 1500
        onTriggered: sidebar.flashPath = ""
    }
    property bool onRight: false
    readonly property alias rows: list

    /// Row menus open now; their rows must not be rebuilt under them.
    property int openMenus: 0
    HoverHandler { id: sidebarHover }
    Binding {
        target: AppController
        property: "holdRecent"
        value: sidebarHover.hovered || sidebar.openMenus > 0
    }

    // Dragging a row with mouse or pen (touch scrolls).
    property string dragging: ""
    property string draggingName: ""
    property point dragAt
    readonly property Item dropTarget: {
        if (dragging.length === 0)
            return null
        const item = list.itemAt(dragAt.x + list.contentX, dragAt.y + list.contentY)
        return item && item.path !== undefined && item.path !== dragging && !item.quick ? item : null
    }

    /// Onto a folder or a notebook's add row: into it. Onto a page: its place, or its folder.
    function dropDragged() {
        const target = dropTarget
        const path = dragging
        dragging = ""
        if (!target)
            return
        const into = target.isFolder || target.placeholder ? target.path : AppController.parentOf(target.path)
        if (into !== AppController.parentOf(path))
            AppController.moveTo(path, into)
        else if (!target.isFolder && !target.placeholder)
            AppController.moveBeside(path, target.path)
    }

    signal deleteRequested(string path, string name, bool isFolder)
    signal openFolderRequested()
    /// "" for the default place.
    signal newPageRequested(string folder)
    signal newNotebookRequested(string location)
    signal makeNotebookRequested(string folder)
    signal moveRequested(string path, string name, bool isFolder)
    signal historyRequested(string path)
    signal exportRequested(string folder, string name)

    color: Theme.sidebar

    Connections {
        target: AppController
        function onRenameRequested(path) {
            // A row just added is made now, so its field takes the focus.
            list.forceLayout()
            sidebar.renaming = path
        }
        function onRevealRequested(path) {
            const i = AppController.tree.treeIndexOf(path)
            if (i >= 0)
                list.positionViewAtIndex(i, ListView.Contain)
            sidebar.flashPath = path
            flashTimer.restart()
        }
    }

    function hasFilter(bit) { return (AppController.treeFilter & bit) !== 0 }
    function lastName(path) { return path.split(/[\\/]/).pop() }
    function shownKinds() {
        const kinds = []
        if (hasFilter(1)) kinds.push(qsTr("notes pages"))
        if (hasFilter(2)) kinds.push(qsTr("PDFs"))
        if (hasFilter(4)) kinds.push(qsTr("other files"))
        return kinds.join(", ")
    }

    readonly property bool focused: AppController.treeFocus.length > 0
    readonly property var crumbs: {
        const out = [{ name: lastName(AppController.libraryPath), path: "" }]
        const focus = AppController.treeFocus
        if (focus.length > 0) {
            const parts = focus.split("/")
            for (let i = 0; i < parts.length; ++i)
                out.push({ name: parts[i], path: parts.slice(0, i + 1).join("/") })
        }
        return out
    }

    component HeadButton: RibbonButton {
        implicitWidth: 28
        implicitHeight: 32
    }
    component FilterItem: AppMenuItem {
        required property int bit
        checkable: true
        checked: sidebar.hasFilter(bit)
        onTriggered: AppController.treeFilter ^= bit
    }

    Rectangle {
        x: sidebar.onRight ? 0 : parent.width - width
        height: parent.height
        width: 1
        color: Theme.sidebarBorder
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: sidebar.onRight ? 1 : 0
        anchors.rightMargin: sidebar.onRight ? 0 : 1
        spacing: 0

        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: 14
            Layout.rightMargin: 6
            Layout.topMargin: 6
            Layout.bottomMargin: 2
            spacing: 0

            Repeater {
                model: [{ notebooks: true, label: qsTr("Notebooks") },
                        { notebooks: false, label: qsTr("Folders") }]
                delegate: TipButton {
                    id: viewButton
                    required property var modelData
                    readonly property bool active: AppController.notebookView === modelData.notebooks
                    objectName: modelData.notebooks ? "viewNotebooks" : "viewFolders"
                    implicitHeight: 28
                    implicitWidth: viewLabel.implicitWidth + 12
                    // A narrow sidebar shortens the names rather than pushing the buttons out.
                    Layout.fillWidth: true
                    Layout.maximumWidth: implicitWidth
                    onClicked: AppController.notebookView = modelData.notebooks
                    text: modelData.label
                    tip: modelData.notebooks ? qsTr("All notebooks in your own order, with your favorites")
                                             : qsTr("The folders on disk, with PDFs and other files")
                    contentItem: Label {
                        id: viewLabel
                        text: viewButton.text
                        elide: Text.ElideRight
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        color: viewButton.active ? Theme.accent : Theme.textMuted
                        font.pixelSize: 12
                        font.weight: Font.DemiBold
                    }
                    background: Rectangle {
                        radius: Theme.radius
                        color: viewButton.active ? Theme.checked : (viewButton.hovered ? Theme.hover : "transparent")
                    }
                }
            }
            HeadButton {
                readonly property bool collapses: AppController.tree.anyExpanded
                objectName: collapses ? "collapseAll" : "expandAll"
                iconName: collapses ? "collapse-all" : "expand-all"
                tip: collapses ? qsTr("Collapse all") : qsTr("Expand all")
                implicitWidth: 24
                padding: 4
                icon.width: 16
                icon.height: 16
                onClicked: collapses ? AppController.collapseAll() : AppController.expandAll()
            }
            Item { Layout.fillWidth: true }
            HeadButton {
                objectName: "treeFilter"
                iconName: "filter"
                tip: qsTr("Show…")
                checked: AppController.treeFilter !== AppController.defaultTreeFilter
                onClicked: filterMenu.popup(this, 0, height)

                AppMenu {
                    id: filterMenu
                    FilterItem {
                        objectName: "filterNotes"
                        text: qsTr("Notes pages")
                        bit: 1
                    }
                    FilterItem {
                        objectName: "filterPdfs"
                        text: qsTr("PDFs")
                        bit: 2
                    }
                    FilterItem {
                        objectName: "filterOther"
                        text: qsTr("Other files")
                        bit: 4
                    }
                    AppMenuSeparator { visible: !AppController.notebookView }
                    FilterItem {
                        visible: !AppController.notebookView
                        objectName: "filterHideEmpty"
                        text: qsTr("Hide folders without these")
                        bit: 8
                    }
                }
            }
            HeadButton {
                objectName: "sidebarNewPage"
                iconName: "page-add"
                tip: qsTr("New page…")
                onClicked: sidebar.newPageRequested("")
            }
            HeadButton {
                objectName: "sidebarNewNotebook"
                iconName: "plus"
                tip: qsTr("New notebook…")
                onClicked: sidebar.newNotebookRequested(AppController.defaultNotebookLocation())
            }
        }

        // What the list is narrowed to: a folder under Folders, one notebook under Notebooks.
        Rectangle {
            objectName: "focusBar"
            visible: AppController.notebookView || sidebar.focused
            Layout.fillWidth: true
            Layout.leftMargin: 6
            Layout.rightMargin: 6
            Layout.bottomMargin: 2
            implicitHeight: 32
            radius: Theme.radius
            color: sidebar.focused ? Theme.checked : "transparent"

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 2
                anchors.rightMargin: 2
                spacing: 2

                RibbonButton {
                    objectName: "focusUp"
                    visible: !AppController.notebookView
                    iconName: "arrow-up"
                    tip: qsTr("Up one folder")
                    implicitHeight: 28
                    implicitWidth: 28
                    padding: 4
                    onClicked: AppController.treeFocus = AppController.parentOf(AppController.treeFocus)
                }
                ListView {
                    id: crumbList
                    visible: !AppController.notebookView
                    Layout.fillWidth: true
                    Layout.preferredHeight: 28
                    orientation: ListView.Horizontal
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds
                    model: sidebar.crumbs
                    // The deepest folder is the one that matters.
                    onCountChanged: positionViewAtEnd()
                    onWidthChanged: positionViewAtEnd()
                    delegate: AbstractButton {
                        id: crumb
                        required property var modelData
                        required property int index
                        readonly property bool last: index === crumbList.count - 1
                        objectName: "crumb_" + modelData.path
                        text: modelData.name
                        height: 28
                        implicitWidth: crumbLabel.implicitWidth + 8
                        focusPolicy: Qt.NoFocus
                        enabled: !last
                        onClicked: AppController.treeFocus = modelData.path
                        contentItem: Label {
                            id: crumbLabel
                            text: (crumb.index > 0 ? "› " : "") + crumb.modelData.name
                            verticalAlignment: Text.AlignVCenter
                            color: crumb.last ? Theme.text : crumb.hovered ? Theme.accent : Theme.textMuted
                            font.pixelSize: 12
                            font.weight: crumb.last ? Font.DemiBold : Font.Normal
                        }
                        background: Rectangle {
                            radius: Theme.radius
                            color: crumb.hovered && !crumb.last ? Theme.hover : "transparent"
                        }
                    }
                }

                AbstractButton {
                    id: switcher
                    objectName: "notebookSwitcher"
                    text: switcherLabel.text
                    visible: AppController.notebookView
                    Layout.fillWidth: true
                    implicitHeight: 28
                    focusPolicy: Qt.NoFocus
                    onClicked: switcherMenu.popup(this, 0, height)
                    contentItem: RowLayout {
                        spacing: 6
                        Icon {
                            Layout.leftMargin: 6
                            icon: "notebooks"
                            color: Theme.accent
                        }
                        Label {
                            id: switcherLabel
                            objectName: "notebookSwitcherLabel"
                            Layout.fillWidth: true
                            text: sidebar.focused ? AppController.notebookName(AppController.treeFocus)
                                                  : qsTr("All notebooks")
                            elide: Text.ElideRight
                            color: Theme.text
                            font.pixelSize: 13
                            font.weight: Font.DemiBold
                        }
                        Icon {
                            size: 14
                            icon: "chevron"
                            rotation: 90
                        }
                    }
                    background: Rectangle {
                        radius: Theme.radius
                        color: switcher.hovered ? Theme.hover : "transparent"
                    }

                    AppMenu {
                        id: switcherMenu
                        property var notebooks: []
                        onAboutToShow: notebooks = AppController.notebookList()
                        AppMenuItem {
                            objectName: "switchAllNotebooks"
                            text: qsTr("All notebooks")
                            choice: true
                            checked: !sidebar.focused
                            onTriggered: AppController.treeFocus = ""
                        }
                        AppMenuSeparator {}
                        Instantiator {
                            model: switcherMenu.notebooks
                            delegate: AppMenuItem {
                                required property var modelData
                                objectName: "switchNotebook_" + modelData.path
                                text: modelData.name
                                choice: true
                                checked: AppController.treeFocus === modelData.path
                                onTriggered: AppController.treeFocus = modelData.path
                            }
                            onObjectAdded: (index, item) => switcherMenu.insertItem(index + 2, item)
                            onObjectRemoved: (index, item) => switcherMenu.removeItem(item)
                        }
                    }
                }

                RibbonButton {
                    objectName: "focusClear"
                    visible: sidebar.focused
                    iconName: "close"
                    tip: qsTr("Show everything")
                    implicitHeight: 28
                    implicitWidth: 28
                    padding: 6
                    onClicked: AppController.treeFocus = ""
                }
            }
        }

        AppListView {
            id: list
            objectName: "notebookList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            // Mouse and pen drag rows; touch and the wheel scroll.
            acceptedButtons: Qt.NoButton
            model: AppController.tree
            spacing: 1

            // By keyboard: Tab goes to the list, the arrows through it. A name being typed has its own.
            readonly property bool byKeyboard: activeFocus && sidebar.renaming.length === 0
            activeFocusOnTab: true
            keyNavigationEnabled: byKeyboard
            highlightFollowsCurrentItem: false
            onByKeyboardChanged: if (byKeyboard) currentIndex = Math.max(0, AppController.tree.treeIndexOf(AppController.currentPage))
            onCurrentIndexChanged: if (byKeyboard) positionViewAtIndex(currentIndex, ListView.Contain)
            Keys.onReturnPressed: if (byKeyboard && currentItem) currentItem.activate()
            Keys.onEnterPressed: if (byKeyboard && currentItem) currentItem.activate()
            Keys.onSpacePressed: if (byKeyboard && currentItem) currentItem.activate()
            Keys.onRightPressed: if (byKeyboard && currentItem) currentItem.unfold(true)
            Keys.onLeftPressed: if (byKeyboard && currentItem) currentItem.unfold(false)
            Keys.onMenuPressed: if (byKeyboard && currentItem && !currentItem.placeholder) currentItem.showMenu(currentItem, 24, currentItem.height)

            EdgeScroller {
                list: sidebar.rows
                dragging: sidebar.dragging.length > 0
                at: sidebar.dragAt.y
            }

            section.property: AppController.tree.hasSections ? "section" : ""
            section.delegate: Item {
                id: heading
                required property string section
                width: ListView.view.width
                height: 26
                Note {
                    anchors.left: parent.left
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: 2
                    leftPadding: 14
                    text: ({ favorites: qsTr("Favorites"), recent: qsTr("Recent"),
                             notebooks: qsTr("Notebooks") })[heading.section] || ""
                    font.pixelSize: 11
                    font.weight: Font.DemiBold
                    font.capitalization: Font.AllUppercase
                }
                AbstractButton {
                    objectName: "clearRecent"
                    text: qsTr("Clear")
                    visible: heading.section === "recent"
                    anchors.right: parent.right
                    anchors.rightMargin: 12
                    anchors.bottom: parent.bottom
                    height: 22
                    implicitWidth: clearLabel.implicitWidth + 12
                    focusPolicy: Qt.NoFocus
                    onClicked: AppController.clearRecent()
                    contentItem: Label {
                        id: clearLabel
                        text: parent.text
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        color: parent.hovered ? Theme.accent : Theme.textMuted
                        font.pixelSize: 11
                    }
                    background: Rectangle {
                        radius: Theme.radius
                        color: parent.hovered ? Theme.hover : "transparent"
                    }
                }
            }

            delegate: Item {
                id: row

                required property int index
                required property string name
                required property string path
                required property int depth
                required property bool isFolder
                required property bool isPdf
                required property string color
                required property bool hasChildren
                required property bool expanded
                required property bool conflict
                required property bool isCurrent
                required property bool isFile
                required property string subtitle
                required property bool pinned
                required property bool quick
                required property bool isNotebook
                required property string section
                required property string notebookName
                required property string kind
                required property string placeholder
                // Folders shows which folders are notebooks under another name.
                readonly property string caption: subtitle.length > 0 ? subtitle
                    : isNotebook && !AppController.notebookView && notebookName !== name
                      ? qsTr("Notebook \u201c%1\u201d").arg(notebookName) : ""

                readonly property bool isSubject: isFolder && depth === 0 && kind === ""
                // Folders narrows to any folder, Notebooks to one notebook.
                readonly property bool canFocus: !quick && !placeholder
                    && (AppController.notebookView ? isNotebook && depth === 0 : isFolder)
                readonly property color mark: color.length > 0 ? color : Theme.accent
                readonly property bool isPage: !isFolder && !isFile && !placeholder
                readonly property bool renaming: sidebar.renaming === path && !quick && !placeholder
                /// What people call it: a notebook may be named differently from its folder.
                readonly property string title: isNotebook && notebookName.length > 0 ? notebookName : name
                readonly property string focusLabel: AppController.notebookView ? qsTr("Show only this notebook")
                                                                                : qsTr("Show only this folder")
                /// Made when first opened: most rows never show theirs.
                property AppMenu menu: null

                function showMenu(item, x, y) {
                    if (!menu)
                        menu = rowMenuMaker.createObject(row)
                    menu.popup(item, x, y)
                }

                objectName: (placeholder === "section" ? "addSection_" : placeholder ? "addPage_"
                             : section === "recent" ? "recent_" : quick ? "quick_" : "row_") + path
                Accessible.role: Accessible.ListItem
                Accessible.name: placeholder === "section" ? qsTr("New section") : placeholder ? qsTr("New page…") : title
                Accessible.description: [isFolder ? expanded ? qsTr("Open") : qsTr("Closed") : isPdf ? qsTr("PDF") : "",
                                         conflict ? qsTr("Conflict copy") : "", caption].filter(s => s).join(", ")
                Accessible.selectable: true
                Accessible.selected: isCurrent
                Accessible.focusable: true
                Accessible.focused: ListView.isCurrentItem && list.byKeyboard
                Accessible.onPressAction: activate()
                width: ListView.view.width
                height: caption.length > 0 ? 42 : 34

                function unfold(open) {
                    if (isFolder && !quick && !placeholder && expanded !== open)
                        AppController.toggleExpanded(path)
                }

                function activate() {
                    if (row.placeholder === "section")
                        AppController.newFolder(row.path, true)
                    else if (row.placeholder)
                        sidebar.newPageRequested(row.path)
                    else if (row.isFolder && row.quick)
                        AppController.reveal(row.path)
                    else if (row.isFolder)
                        AppController.toggleExpanded(row.path)
                    else if (row.isFile)
                        AppController.openExternally(row.path)
                    else
                        AppController.openPage(row.path)
                }

                HoverHandler { id: hover }
                DragHandler {
                    id: dragger
                    target: null
                    enabled: !row.quick && !row.placeholder && sidebar.renaming !== row.path
                    // Laptops report their pointer as a touchpad, and the pen arrives through it.
                    acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad | PointerDevice.Stylus
                    onActiveChanged: {
                        if (active) {
                            sidebar.dragging = row.path
                            sidebar.draggingName = row.title
                        } else if (sidebar.dragging === row.path) {
                            sidebar.dropDragged()
                        }
                    }
                    onCentroidChanged: if (active) sidebar.dragAt = row.mapToItem(list, centroid.position)
                }
                TapHandler {
                    acceptedButtons: Qt.LeftButton
                    acceptedModifiers: Qt.NoModifier
                    onTapped: row.activate()
                    onDoubleTapped: if (row.isPage) AppController.keepTab(row.path)
                    // At the touch point: touch does not move the cursor.
                    onLongPressed: if (!row.placeholder) row.showMenu(row, point.position.x, point.position.y)
                }
                // Like a link in a browser: Ctrl or the middle button opens a new tab.
                TapHandler {
                    acceptedButtons: Qt.LeftButton
                    acceptedModifiers: Qt.ControlModifier
                    onTapped: row.isPage ? AppController.openInNewTab(row.path) : row.activate()
                }
                TapHandler {
                    acceptedButtons: Qt.MiddleButton
                    enabled: row.isPage
                    onTapped: AppController.openInNewTab(row.path)
                }
                TapHandler {
                    acceptedButtons: Qt.RightButton
                    enabled: !row.placeholder
                    onTapped: (eventPoint) => row.showMenu(row, eventPoint.position.x, eventPoint.position.y)
                }

                Rectangle {
                    anchors.fill: parent
                    anchors.leftMargin: 6
                    anchors.rightMargin: 6
                    radius: Theme.radius
                    // Faded from "transparent", which is black, a row would flash dark.
                    color: row.isCurrent || sidebar.dropTarget === row
                           || row.path === sidebar.flashPath && !row.quick && !row.placeholder ? Theme.checked
                         : hover.hovered ? Theme.hover : Qt.alpha(Theme.hover, 0)
                    border.width: 2
                    border.color: row.ListView.isCurrentItem && list.byKeyboard ? Theme.accent : "transparent"
                    Behavior on color { ColorAnimation { duration: 250 } }
                }
                Rectangle {
                    visible: row.isCurrent
                    x: 6
                    width: 3
                    height: parent.height - 12
                    anchors.verticalCenter: parent.verticalCenter
                    radius: 1.5
                    color: Theme.mark(row.mark)
                }

                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 12 + row.depth * 16
                    anchors.rightMargin: 8
                    spacing: 6

                    Icon {
                        visible: !row.quick
                        // Keeps its place where there is nothing to unfold.
                        Layout.preferredWidth: size
                        size: 14
                        icon: row.isFolder && row.hasChildren ? "chevron" : ""
                        rotation: row.expanded ? 90 : 0
                    }
                    Rectangle {
                        visible: row.isSubject && !row.isNotebook
                        Layout.preferredWidth: 12
                        Layout.preferredHeight: 12
                        radius: 3
                        color: Theme.mark(row.mark)
                    }
                    Icon {
                        visible: !row.isSubject || row.isNotebook
                        icon: row.placeholder ? "plus"
                              : row.isNotebook ? "notebooks"
                              : row.kind === "section" ? "section"
                              : row.kind === "group" ? "section-group"
                              : row.isFolder ? "folder" : row.isPdf ? "pdf" : row.isFile ? "file" : "page"
                        color: row.isFolder ? Theme.mark(row.mark) : Theme.textMuted
                    }

                    ColumnLayout {
                        visible: !row.renaming
                        Layout.fillWidth: true
                        spacing: 0
                        Label {
                            Layout.fillWidth: true
                            text: row.placeholder === "section" ? qsTr("New section")
                                  : row.placeholder ? qsTr("New page…") : row.name
                            textFormat: Text.PlainText
                            elide: Text.ElideRight
                            color: row.isFile || row.placeholder ? Theme.textMuted : Theme.text
                            font.pixelSize: 13
                            font.weight: (row.isSubject && !row.quick) || row.isCurrent ? Font.DemiBold : Font.Normal
                        }
                        Label {
                            visible: row.caption.length > 0
                            Layout.fillWidth: true
                            text: row.caption
                            // The nearest folders tell same-named ones apart.
                            elide: Text.ElideLeft
                            color: Theme.textMuted
                            font.pixelSize: 11
                        }
                    }
                    Loader {
                        Layout.fillWidth: true
                        visible: row.renaming
                        active: row.renaming
                        // The keyboard must not stay with a field that is gone.
                        onActiveChanged: if (!active && activeFocus) sidebar.forceActiveFocus()
                        sourceComponent: AppTextField {
                            objectName: "renameField"
                            Accessible.name: qsTr("Name")
                            Accessible.description: problem
                            readonly property string problem: AppController.nameProblem(text)
                            text: row.name
                            implicitHeight: 28
                            leftPadding: 6
                            wrong: problem.length > 0
                            ToolTip.visible: problem.length > 0
                            ToolTip.text: problem
                            Component.onCompleted: {
                                forceActiveFocus()
                                selectAll()
                            }
                            function commit() {
                                // Enter keeps a name that can't be used open for fixing.
                                if (!row.renaming || problem.length > 0)
                                    return
                                const name = text
                                sidebar.renaming = ""
                                if (name.trim() !== row.name)
                                    AppController.rename(row.path, name)
                            }
                            onAccepted: commit()
                            onActiveFocusChanged: {
                                if (activeFocus)
                                    return
                                // Clicking away from a name that can't be used keeps the old one.
                                if (problem.length > 0 && row.renaming)
                                    sidebar.renaming = ""
                                else
                                    commit()
                            }
                            Keys.onEscapePressed: sidebar.renaming = ""
                        }
                    }

                    Icon {
                        visible: row.conflict
                        icon: "warning"
                        color: "#e08a00"
                        HoverHandler { id: conflictHover }
                        ToolTip.visible: conflictHover.hovered
                        ToolTip.text: qsTr("Sync conflict copy: its menu compares or combines the two")
                    }
                    RibbonButton {
                        objectName: "focus_" + row.path
                        visible: row.canFocus && hover.hovered && AppController.treeFocus !== row.path
                        iconName: AppController.notebookView ? "notebooks" : "folder-open"
                        tip: row.focusLabel
                        implicitWidth: 26
                        implicitHeight: 26
                        padding: 3
                        onClicked: AppController.treeFocus = row.path
                    }
                    RibbonButton {
                        objectName: "more_" + row.path
                        visible: (hover.hovered || row.isCurrent || (row.menu?.visible ?? false)) && !row.placeholder
                        iconName: "more"
                        tip: qsTr("More")
                        implicitWidth: 26
                        implicitHeight: 26
                        padding: 3
                        onClicked: row.showMenu(this, 0, height)
                    }
                }

                Component {
                    id: rowMenuMaker
                    AppMenu {
                        id: rowMenu
                        objectName: "rowMenu"

                        property int moves: 0
                        property string original
                        onAboutToShow: {
                            original = row.conflict ? AppController.conflictOriginal(row.path) : ""
                            moves = AppController.moveOptions(row.path)
                            sidebar.openMenus++
                        }
                        onAboutToHide: sidebar.openMenus--
                        Component.onDestruction: if (visible) sidebar.openMenus--

                        AppMenuItem {
                            visible: row.isPage
                            text: qsTr("Open in new tab")
                            objectName: "menuOpenInNewTab"
                            onTriggered: AppController.openInNewTab(row.path)
                        }
                        AppMenuItem {
                            visible: row.isPage
                            text: qsTr("Open side by side")
                            objectName: "menuOpenBeside"
                            onTriggered: AppController.openBeside(row.path)
                        }
                        AppMenuSeparator { visible: rowMenu.original.length > 0 }
                        AppMenuItem {
                            visible: rowMenu.original.length > 0
                            text: qsTr("Compare with the original")
                            objectName: "menuCompare"
                            onTriggered: AppController.compareConflict(row.path)
                        }
                        AppMenuItem {
                            visible: rowMenu.original.length > 0
                            text: qsTr("Combine both")
                            objectName: "menuCombine"
                            onTriggered: AppController.combineConflict(row.path)
                        }
                        AppMenuItem {
                            visible: rowMenu.original.length > 0
                            text: qsTr("Keep this version")
                            objectName: "menuKeepCopy"
                            onTriggered: AppController.keepConflictCopy(row.path)
                        }
                        AppMenuItem {
                            visible: rowMenu.original.length > 0
                            text: qsTr("Keep the original")
                            objectName: "menuKeepOriginal"
                            onTriggered: AppController.remove(row.path)
                        }
                        AppMenuSeparator { visible: rowMenu.original.length > 0 }
                        AppMenuItem {
                            visible: row.isFile
                            text: qsTr("Open with its program")
                            objectName: "menuOpenExternally"
                            onTriggered: AppController.openExternally(row.path)
                        }
                        AppMenuItem {
                            visible: row.canFocus && AppController.treeFocus !== row.path
                            text: row.focusLabel
                            objectName: "menuFocus"
                            onTriggered: AppController.treeFocus = row.path
                        }
                        AppMenuItem {
                            visible: row.isFolder
                            text: qsTr("New page…")
                            objectName: "menuNewPage"
                            onTriggered: sidebar.newPageRequested(row.path)
                        }
                        AppMenuItem {
                            visible: row.isFolder && !AppController.notebookView
                            text: qsTr("New notebook inside…")
                            objectName: "menuNewNotebook"
                            onTriggered: sidebar.newNotebookRequested(row.path)
                        }
                        AppMenuItem {
                            visible: row.isFolder
                            text: AppController.notebookView ? qsTr("New section") : qsTr("New folder inside")
                            objectName: "menuNewFolder"
                            // Beside a section, inside a notebook or group.
                            onTriggered: AppController.notebookView
                                         ? AppController.newFolder(row.kind === "section" ? AppController.parentOf(row.path) : row.path, true)
                                         : AppController.newFolder(row.path)
                        }
                        AppMenuItem {
                            visible: row.isFolder && !row.isNotebook && !AppController.notebookView
                            text: qsTr("Make this a notebook…")
                            objectName: "menuMakeNotebook"
                            onTriggered: sidebar.makeNotebookRequested(row.path)
                        }
                        AppMenuItem {
                            visible: row.isNotebook && !row.quick
                            text: qsTr("No longer a notebook")
                            objectName: "menuUnmarkNotebook"
                            onTriggered: AppController.setNotebook(row.path, "")
                        }
                        AppMenuItem {
                            text: row.pinned ? qsTr("Remove from favorites") : qsTr("Add to favorites")
                            objectName: "menuPin"
                            onTriggered: AppController.setPinned(row.path, !row.pinned)
                        }
                        AppMenuItem {
                            visible: AppController.notebookView && (row.quick || row.isNotebook)
                            text: qsTr("Show in folders")
                            objectName: "menuReveal"
                            onTriggered: AppController.reveal(row.path)
                        }
                        AppMenuItem {
                            visible: !AppController.notebookView && row.isNotebook
                            text: qsTr("Show in notebooks")
                            objectName: "menuShowNotebook"
                            onTriggered: AppController.showInNotebooks(row.path)
                        }
                        AppMenuItem {
                            text: qsTr("Show in file manager")
                            objectName: "menuShowInFolder"
                            onTriggered: AppController.showInFolder(row.path)
                        }
                        AppMenuSeparator {}
                        AppMenuItem {
                            visible: !row.quick
                            text: qsTr("Rename")
                            objectName: "menuRename"
                            onTriggered: sidebar.renaming = row.path
                        }
                        MenuItem {
                            visible: row.isFolder && !row.quick
                            height: visible ? 40 : 0
                            objectName: "menuColors"
                            contentItem: Row {
                                spacing: 0
                                leftPadding: 6
                                Repeater {
                                    model: Theme.colors
                                    delegate: ColorSwatch {
                                        required property string modelData
                                        required property int index
                                        objectName: "folderColor" + index
                                        swatch: modelData
                                        selected: Qt.colorEqual(row.mark, modelData)
                                        onClicked: {
                                            AppController.setColor(row.path, modelData)
                                            rowMenu.close()
                                        }
                                    }
                                }
                            }
                            background: null
                        }
                        AppMenuSeparator { visible: !row.quick }
                        AppMenuItem {
                            visible: !row.quick
                            text: qsTr("Move up")
                            objectName: "menuMoveUp"
                            enabled: (rowMenu.moves & 1) !== 0
                            onTriggered: AppController.moveBy(row.path, -1)
                        }
                        AppMenuItem {
                            visible: !row.quick
                            text: qsTr("Move down")
                            objectName: "menuMoveDown"
                            enabled: (rowMenu.moves & 2) !== 0
                            onTriggered: AppController.moveBy(row.path, 1)
                        }
                        AppMenuItem {
                            visible: !row.quick
                            text: qsTr("Move to…")
                            objectName: "menuMoveTo"
                            onTriggered: sidebar.moveRequested(row.path, row.title, row.isFolder)
                        }
                        AppMenuItem {
                            visible: row.isFolder
                            text: qsTr("Export as PDF…")
                            objectName: "menuExportFolder"
                            onTriggered: sidebar.exportRequested(row.path, row.title)
                        }
                        AppMenuItem {
                            visible: row.isPage
                            text: qsTr("Earlier versions…")
                            objectName: "menuHistory"
                            onTriggered: sidebar.historyRequested(row.path)
                        }
                        AppMenuSeparator {}
                        AppMenuItem {
                            text: qsTr("Delete…")
                            objectName: "menuDelete"
                            onTriggered: sidebar.deleteRequested(row.path, row.name, row.isFolder)
                        }
                    }
                }
            }

            ColumnLayout {
                readonly property int flags: AppController.treeFilter
                // Under Notebooks the filter only picks the pages inside them.
                readonly property bool filtered: !AppController.notebookView
                                                 && ((flags & 7) !== 7 && flags !== AppController.defaultTreeFilter
                                                     || (flags & 8) !== 0)
                anchors.centerIn: parent
                width: parent.width - 40
                visible: list.count === 0
                spacing: 8
                Label {
                    objectName: "emptyHint"
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.WordWrap
                    color: Theme.textMuted
                    text: parent.filtered
                          ? qsTr("Nothing matches the filter: only %1 are shown.").arg(sidebar.shownKinds())
                          : AppController.notebookView
                          ? qsTr("No notebooks yet.\nCreate one with the + button, or make a folder a notebook under Folders.")
                          : qsTr("Nothing to show in this folder.")
                }
                RibbonButton {
                    objectName: "showEverything"
                    visible: parent.filtered
                    Layout.alignment: Qt.AlignHCenter
                    iconName: "filter"
                    text: qsTr("Show all files")
                    onClicked: AppController.treeFilter = 7
                }
            }
        }

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 1
            color: Theme.sidebarBorder
        }
        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: 6
            Layout.rightMargin: 6
            Layout.topMargin: 4
            Layout.bottomMargin: 4
            Label {
                objectName: "libraryLabel"
                Layout.fillWidth: true
                Layout.leftMargin: 6
                text: AppController.libraryDisplayPath
                elide: Text.ElideMiddle
                color: Theme.textMuted
                font.pixelSize: 11
                ToolTip.visible: libraryHover.hovered
                ToolTip.text: AppController.libraryDisplayPath
                HoverHandler { id: libraryHover }
            }
            RibbonButton {
                objectName: "openLibrary"
                visible: AppController.canChooseLibrary
                iconName: "folder-open"
                tip: qsTr("Open library folder…")
                implicitHeight: 30
                implicitWidth: 30
                onClicked: sidebar.openFolderRequested()
            }
        }
    }

    // What is being dragged, beside the pointer.
    Rectangle {
        readonly property point at: sidebar.dragging.length > 0 ? list.mapToItem(sidebar, sidebar.dragAt) : Qt.point(0, 0)
        objectName: "dragLabel"
        visible: sidebar.dragging.length > 0
        z: 10
        x: Math.min(at.x + 14, sidebar.width - width - 4)
        y: at.y + 10
        width: dragText.implicitWidth + 16
        height: dragText.implicitHeight + 8
        radius: Theme.radius
        color: Theme.popup
        border.width: 1
        border.color: Theme.accent
        Label {
            id: dragText
            anchors.centerIn: parent
            text: sidebar.draggingName
            color: Theme.text
            font.pixelSize: 12
        }
    }
}

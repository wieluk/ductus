import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

Item {
    id: box

    property var results: []
    /// "page" (the open page), "names" (all page names), "all" (names and contents) or "todos"
    /// (open checklist items).
    property string scope: libraryScope
    /// The scope used when no page is open, and for Ctrl+K.
    property string libraryScope: "all"
    readonly property bool onPage: scope === "page"
    /// In use: a compact title bar widens the field only then, and gives the tabs their room back after.
    readonly property bool active: field.activeFocus || popup.visible
    readonly property var scopes: [
        { key: "page", icon: "page", label: qsTr("This page"),
          tip: qsTr("Text, formulas, PDF text and handwriting on the open page (Ctrl+F)") },
        { key: "names", icon: "file", label: qsTr("Page names"),
          tip: qsTr("The names of all pages and PDFs") },
        { key: "all", icon: "notebooks", label: qsTr("All pages"),
          tip: qsTr("Names and contents of all pages and PDFs (Ctrl+K); # lists the tags") },
        { key: "todos", icon: "checklist", label: qsTr("To-dos"),
          tip: qsTr("Checklist items on all pages that aren't ticked yet") }
    ]
    readonly property var current: scopes.find(s => s.key === scope) || scopes[2]

    /// `page`: search the open page if there is one (Ctrl+F), else the whole library.
    function focusSearch(page) {
        scope = page && AppController.currentPage.length > 0 ? "page" : libraryScope
        field.forceActiveFocus()
        field.selectAll()
        run()
    }

    /// In all pages: names alone would hardly hold it.
    function searchFor(text) {
        scope = "all"
        field.text = text.replace(/\s+/g, " ")
        field.forceActiveFocus()
        run()
    }

    function setScope(key) {
        scope = key
        if (key !== "page" && key !== "todos")
            libraryScope = key
        field.forceActiveFocus()
        run()
    }

    function run() {
        debounce.stop()
        const text = field.text.trim()
        // "#" lists the tags; one written out in full, or with more words, finds its places too.
        const tags = scope !== "todos" && /^#\S*$/.test(text) ? AppController.tags(text, onPage) : []
        const others = tags.filter(t => t.tag !== text.toLowerCase())
        results = others.map(t => ({ kind: "tag", title: t.tag, pages: t.pages, path: "", location: "", page: -1 }))
        if (text !== "#" && (text[0] !== "#" || others.length < tags.length || tags.length === 0))
            results = AppController.search(field.text, scope).concat(results)
        list.currentIndex = results.length > 0 ? 0 : -1
        if (field.activeFocus)
            popup.open()
    }

    /// The list may still be the one for what was typed a moment ago.
    function catchUp() {
        if (debounce.running)
            run()
    }

    /// Tab leads into the results' own buttons; beyond them there is nothing left to show.
    readonly property Item focused: Window.activeFocusItem
    onFocusedChanged: {
        if (!popup.opened || !focused || field.activeFocus)
            return
        for (let item = focused; item; item = item.parent)
            if (item === popup.contentItem)
                return
        popup.close()
    }

    /// On this page the results stay open, and the next match is picked for Enter.
    function openResult(index, advance) {
        if (index < 0 || index >= results.length)
            return
        const hit = results[index]
        if (hit.kind === "tag") {
            field.text = hit.title
            field.forceActiveFocus()
            run()
            return
        }
        if (onPage) {
            list.currentIndex = advance ? (index + 1) % results.length : index
            AppController.openSearchHit(hit)
            return
        }
        popup.close()
        field.focus = false
        AppController.openSearchHit(hit)
    }

    implicitWidth: 240
    implicitHeight: 28
    // Shrunk to its icon it may still hold what was searched for.
    clip: true

    Settings {
        category: "search"
        property alias scope: box.libraryScope
    }

    // Searching while the index fills up shows more as it arrives.
    Connections {
        target: AppController
        function onIndexStatusChanged() {
            if (popup.opened)
                box.run()
        }
        function onCurrentPageChanged() {
            if (!box.onPage)
                return
            if (AppController.currentPage.length === 0)
                box.scope = box.libraryScope
            if (popup.opened)
                box.run()
        }
    }

    Timer {
        id: debounce
        interval: 150
        onTriggered: box.run()
    }

    Rectangle {
        anchors.fill: parent
        radius: 6
        color: field.activeFocus ? Theme.popup : Theme.titleHover
        border.width: field.activeFocus ? 1 : 0
        border.color: Theme.accent
    }

    // Always says what is searched; a narrow field is little more than its icon.
    AbstractButton {
        id: chip
        objectName: "searchScope"
        Accessible.name: qsTr("Search in: %1").arg(box.current.label)
        anchors.left: parent.left
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        leftPadding: 8
        rightPadding: showLabel ? 4 : 8
        focusPolicy: Qt.NoFocus
        readonly property bool showLabel: box.width >= 150
        readonly property color tint: field.activeFocus ? Theme.textMuted : Theme.titleTextMuted
        ToolTip.visible: hovered && showLabel
        ToolTip.delay: 600
        ToolTip.text: box.current.tip
        onClicked: {
            field.forceActiveFocus()
            box.run()
        }
        contentItem: Row {
            spacing: 4
            Icon {
                anchors.verticalCenter: parent.verticalCenter
                icon: "search"
                color: chip.tint
            }
            Label {
                objectName: "searchScopeLabel"
                anchors.verticalCenter: parent.verticalCenter
                visible: chip.showLabel
                text: box.current.label
                font.pixelSize: 12
                font.weight: Font.DemiBold
                color: field.activeFocus ? Theme.accent : Theme.titleText
            }
            Icon {
                size: 12
                anchors.verticalCenter: parent.verticalCenter
                visible: chip.showLabel
                rotation: 90
                icon: "chevron"
                color: chip.tint
            }
        }
    }

    Rectangle {
        id: divider
        visible: chip.showLabel
        anchors.left: chip.right
        anchors.verticalCenter: parent.verticalCenter
        width: 1
        height: parent.height - 12
        color: chip.tint
        opacity: 0.4
    }

    TextField {
        id: field
        objectName: "searchField"
        anchors.left: chip.showLabel ? divider.right : chip.right
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        leftPadding: 6
        rightPadding: 8
        background: null
        font.pixelSize: 13
        color: activeFocus ? Theme.text : Theme.titleText
        // The key for the scope shown; phones have no keyboard to press it on.
        placeholderText: Qt.platform.os === "android" ? qsTr("Search")
                                                      : box.onPage ? qsTr("Search (Ctrl+F)") : qsTr("Search (Ctrl+K)")
        placeholderTextColor: activeFocus ? Theme.textMuted : Theme.titleTextMuted
        selectByMouse: true
        onTextEdited: debounce.restart()
        onActiveFocusChanged: if (activeFocus) popup.open()
        Accessible.name: qsTr("Search in: %1").arg(box.current.label)
        Keys.onDownPressed: {
            box.catchUp()
            list.currentIndex = Math.min(list.currentIndex + 1, box.results.length - 1)
        }
        Keys.onUpPressed: {
            box.catchUp()
            list.currentIndex = Math.max(list.currentIndex - 1, 0)
        }
        Keys.onReturnPressed: {
            box.catchUp()
            box.openResult(list.currentIndex, true)
        }
        Keys.onEnterPressed: {
            box.catchUp()
            box.openResult(list.currentIndex, true)
        }
        Keys.onTabPressed: (event) => {
            if (popup.opened)
                scopeButtons.first.forceActiveFocus(Qt.TabFocusReason)
            else
                event.accepted = false
        }
        function leave() {
            popup.close()
            field.focus = false
        }
        Keys.onEscapePressed: leave()
        // A text field would take Ctrl+K as "delete to the end of the line".
        Keys.onPressed: event => {
            if (event.key === Qt.Key_K && event.modifiers === Qt.ControlModifier) {
                box.focusSearch(false)
                event.accepted = true
            }
        }
    }

    Popup {
        id: popup
        objectName: "searchResults"
        y: box.height + 6
        // Right-aligned with the field, but never off the window's left edge.
        x: Math.max(8 - box.x, Math.min(0, box.width - width))
        width: Math.min(480, (Overlay.overlay ? Overlay.overlay.width : 496) - 16)
        height: Math.min(480, column.implicitHeight + 16)
        padding: 8
        closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutsideParent
        background: PopupFrame {}

        contentItem: ColumnLayout {
            id: column
            spacing: 4
            // Through the field, which gets the keyboard back when the list closes.
            Keys.onEscapePressed: {
                field.forceActiveFocus()
                field.leave()
            }

            // Wraps on a phone.
            Flow {
                Layout.fillWidth: true
                spacing: 4
                Repeater {
                    id: scopeButtons
                    model: box.scopes
                    /// The first one Tab gets to.
                    readonly property Item first: itemAt(AppController.currentPage.length === 0
                                                         && box.scopes[0].key === "page" ? 1 : 0)
                    RibbonButton {
                        id: scopeButton
                        required property var modelData
                        objectName: "searchScope_" + modelData.key
                        iconName: modelData.icon
                        text: modelData.label
                        tip: modelData.tip
                        checked: box.scope === modelData.key
                        enabled: modelData.key !== "page" || AppController.currentPage.length > 0
                        implicitHeight: 30
                        icon.width: 16
                        icon.height: 16
                        onClicked: box.setScope(modelData.key)
                        // A popup keeps Tab to itself: the field is in the round too.
                        Keys.onBacktabPressed: (event) => {
                            event.accepted = scopeButton === scopeButtons.first
                            if (event.accepted)
                                field.forceActiveFocus(Qt.BacktabFocusReason)
                        }
                    }
                }
                HelpButton {
                    topic: "search"
                    implicitHeight: 30
                    Keys.onTabPressed: field.forceActiveFocus(Qt.TabFocusReason)
                }
            }

            Rectangle {
                Layout.fillWidth: true
                implicitHeight: 1
                color: Theme.separator
                visible: box.results.length > 0
            }

            AppListView {
                id: list
                objectName: "searchList"
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(contentHeight, 380)
                model: box.results
                delegate: AbstractButton {
                    id: result
                    required property var modelData
                    required property int index
                    objectName: "searchResult" + index
                    text: modelData.title
                    /// The first of the suggestions, which come after everything that matches.
                    readonly property bool startsSimilar: modelData.similar === true
                                                          && (index === 0 || !box.results[index - 1].similar)
                    Accessible.description: modelData.similar === true ? similarTitle.text : ""
                    width: ListView.view.width
                    height: content.implicitHeight + topPadding + bottomPadding
                    topPadding: 6 + (startsSimilar ? similarTitle.implicitHeight + 10 : 0)
                    bottomPadding: 6
                    focusPolicy: Qt.NoFocus
                    onClicked: box.openResult(index, false)
                    background: Item {
                        Label {
                            id: similarTitle
                            objectName: "searchSimilar" + result.index
                            visible: result.startsSimilar
                            x: 6
                            y: 6
                            text: qsTr("Similar handwriting, maybe misread")
                            color: Theme.textMuted
                            font.pixelSize: 11
                            font.weight: Font.DemiBold
                        }
                        Rectangle {
                            anchors.fill: parent
                            anchors.topMargin: result.topPadding - 6
                            radius: 6
                            color: result.ListView.isCurrentItem || result.hovered ? Theme.hover : "transparent"
                        }
                    }
                    contentItem: RowLayout {
                        id: content
                        spacing: 10
                        Icon {
                            Layout.alignment: Qt.AlignTop
                            Layout.leftMargin: 6
                            size: 18
                            icon: ({ title: AppController.isPdf(result.modelData.path) ? "pdf" : "page",
                                     text: "text", math: "math", ink: "pen", pdf: "pdf", tag: "tag", todo: "checklist" })[result.modelData.kind]
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 1
                            // On this page its name and place would only repeat.
                            RowLayout {
                                Layout.fillWidth: true
                                readonly property bool isTag: result.modelData.kind === "tag"
                                visible: !box.onPage || isTag || result.modelData.page >= 0
                                Label {
                                    visible: !box.onPage || parent.isTag
                                    text: result.modelData.title
                                    textFormat: Text.PlainText
                                    color: Theme.text
                                    font.pixelSize: 13
                                    font.weight: Font.DemiBold
                                    elide: Text.ElideRight
                                    Layout.maximumWidth: 240
                                }
                                Label {
                                    Layout.fillWidth: true
                                    text: parent.isTag ? (box.onPage ? "" : result.modelData.pages)
                                          : [box.onPage ? "" : result.modelData.location,
                                           result.modelData.page >= 0
                                           ? qsTr("page %1").arg(result.modelData.page + 1) : ""]
                                          .filter(t => t.length > 0).join("  ·  ")
                                    textFormat: Text.PlainText
                                    color: Theme.textMuted
                                    font.pixelSize: 11
                                    elide: Text.ElideMiddle
                                }
                            }
                            Label {
                                Layout.fillWidth: true
                                visible: result.modelData.kind !== "title" && result.modelData.kind !== "tag"
                                text: result.modelData.snippet || ""
                                textFormat: Text.StyledText
                                color: box.onPage ? Theme.text : Theme.textMuted
                                font.pixelSize: box.onPage ? 13 : 12
                                wrapMode: Text.WordWrap
                                maximumLineCount: 2
                                elide: Text.ElideRight
                            }
                        }
                    }
                }
            }

            Note {
                objectName: "searchStatus"
                Layout.fillWidth: true
                Layout.leftMargin: 6
                visible: text.length > 0
                text: field.text.trim().length === 0 && box.scope !== "todos" ? box.current.tip
                      : AppController.indexStatus.length > 0 ? AppController.indexStatus
                      : AppController.recognitionStatus.length > 0 ? AppController.recognitionStatus
                      : box.results.length > 0 ? ""
                      : field.text.trim().length === 0 ? qsTr("No open to-dos.") : qsTr("Nothing found.")
            }
        }
    }
}

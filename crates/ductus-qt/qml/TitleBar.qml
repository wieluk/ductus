import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

Rectangle {
    id: bar

    required property ApplicationWindow window
    required property InkCanvas canvas
    property string currentTab: "draw"
    /// A narrow window, such as a phone: less text, more scrolling.
    property bool compact: false
    readonly property bool mobile: Qt.platform.os === "android" || Qt.platform.os === "ios"

    /// The commands Main offers here, in the ribbon and on the keyboard.
    required property var commands

    signal sidebarToggled()
    signal updateRequested()

    implicitHeight: Theme.titleHeight
    color: Theme.titleBar

    /// Asked for with a key: full screen shows the bar for as long as it takes.
    property bool searching: false
    readonly property bool searchOpen: searchBox.active
    function focusSearch(page) {
        searching = true
        searchBox.focusSearch(page)
    }
    function searchFor(text) {
        // A tapped tag would list other pages in front of the audience.
        if (window.presenting)
            return
        searching = true
        searchBox.searchFor(text)
    }

    function toggleMaximized() {
        if (window.visibility === Window.Maximized)
            window.showNormal()
        else
            window.showMaximized()
    }

    Item {
        anchors.fill: parent
        DragHandler {
            target: null
            grabPermissions: PointerHandler.CanTakeOverFromAnything
            onActiveChanged: if (active) bar.window.startSystemMove()
        }
        TapHandler {
            onDoubleTapped: bar.toggleMaximized()
        }
    }

    component TitleButton: RibbonButton {
        onTitleBar: true
        implicitHeight: Theme.titleHeight - 4
    }

    RowLayout {
        id: head
        x: 4
        height: parent.height
        spacing: 2

        TitleButton {
            objectName: "appMenuButton"
            iconName: "menu"
            tip: qsTr("Menu")
            onClicked: appMenu.popup(this, 0, height)

            AppMenu {
                id: appMenu
                objectName: "appMenu"
                AppMenuItem {
                    objectName: "menuSettings"
                    text: qsTr("Settings…")
                    onTriggered: bar.commands.settings()
                }
                AppMenuItem {
                    objectName: "menuHelp"
                    text: qsTr("Help")
                    onTriggered: bar.commands.help()
                }
                AppMenuSeparator {}
                AppMenuItem {
                    objectName: "menuClearPage"
                    text: qsTr("Clear page")
                    enabled: bar.commands.pageOpen
                    onTriggered: bar.commands.clearPage()
                }
                AppMenuSeparator {}
                AppMenuItem { text: qsTr("Quit"); onTriggered: bar.commands.quit() }
            }
        }

        TitleButton {
            objectName: "sidebarToggle"
            iconName: "sidebar"
            tip: qsTr("Show or hide notebooks (%1)").arg("Ctrl+\\")
            onClicked: bar.sidebarToggled()
        }
    }

    // Too narrow for everything: the search shrinks to its icon, then the tabs scroll sideways.
    // The menu, the notebooks, undo and the window buttons always stay.
    ScrollArrows {
        id: arrows
        anchors.left: head.right
        anchors.leftMargin: 2
        anchors.right: searchBox.left
        anchors.rightMargin: 4
        height: parent.height
        target: scroller
        needed: row.implicitWidth
        onTitleBar: true
    }

    Flickable {
        id: scroller
        anchors.fill: arrows
        anchors.leftMargin: arrows.endSpace
        anchors.rightMargin: arrows.endSpace
        clip: true
        contentWidth: Math.max(width, row.implicitWidth)
        contentHeight: height
        flickableDirection: Flickable.HorizontalFlick
        boundsBehavior: Flickable.StopAtBounds
        interactive: arrows.more

        RowLayout {
            id: row
            width: scroller.contentWidth
            height: scroller.height
            spacing: 2

            Label {
                visible: !bar.compact
                text: "Ductus"
                color: Theme.titleText
                font.pixelSize: 13
                font.bold: true
                leftPadding: 4
                rightPadding: 10
            }

            Repeater {
                model: [
                    { key: "file", label: qsTr("File") },
                    { key: "draw", label: qsTr("Draw") },
                    { key: "insert", label: qsTr("Insert") },
                    { key: "page", label: qsTr("Page") },
                    { key: "view", label: qsTr("View") }
                ]
                delegate: AbstractButton {
                    id: tab
                    required property var modelData
                    readonly property bool active: bar.currentTab === modelData.key
                    objectName: "tab_" + modelData.key
                    Accessible.name: modelData.label
                    Accessible.role: Accessible.PageTab
                    Layout.alignment: Qt.AlignBottom
                    implicitHeight: Theme.titleHeight - 6
                    implicitWidth: tabLabel.implicitWidth + (bar.compact ? 14 : 28)
                    // With Tab only, as the ribbon's buttons.
                    focusPolicy: Qt.TabFocus
                    Keys.onReturnPressed: click()
                    Keys.onEnterPressed: click()
                    onVisualFocusChanged: if (visualFocus) arrows.reveal(this)
                    onClicked: {
                        bar.currentTab = modelData.key
                        arrows.reveal(this)
                    }

                    readonly property bool onTitleBar: !active
                    FocusRing {}

                    contentItem: Label {
                        id: tabLabel
                        text: tab.modelData.label
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        font.pixelSize: 13
                        font.weight: tab.active ? Font.DemiBold : Font.Normal
                        color: tab.active ? Theme.accent : Theme.titleText
                    }
                    background: Rectangle {
                        color: tab.active ? Theme.titleTabActive : (tab.hovered ? Theme.titleHover : "transparent")
                        radius: Theme.radius
                        Rectangle {
                            anchors { left: parent.left; right: parent.right; bottom: parent.bottom }
                            height: Theme.radius
                            color: parent.color
                            visible: tab.active
                        }
                    }
                }
            }

            Item { Layout.fillWidth: true }
        }
    }

    SearchBox {
        id: searchBox
        objectName: "searchBox"
        readonly property real room: bar.width - head.width - row.implicitWidth - tail.width - 18
        readonly property real idle: room >= 150 ? Math.min(300, room, Math.max(150, bar.width / 4)) : 32
        // Over the tabs, but never off the window's edge.
        width: active ? Math.min(Math.max(230, idle), bar.width - tail.width - 16) : idle
        onActiveChanged: if (!active) bar.searching = false
        anchors.right: tail.left
        anchors.rightMargin: 8
        anchors.verticalCenter: parent.verticalCenter
    }

    RowLayout {
        id: tail
        anchors.right: parent.right
        height: parent.height
        spacing: 2

        // Stays until the page is written: the message about it is soon gone.
        RibbonButton {
            objectName: "saveFailedButton"
            visible: AppController.saveFailed
            iconName: "warning"
            text: bar.width >= 600 ? qsTr("Not saved") : ""
            tip: qsTr("A page couldn't be saved: try again or see why")
            onTitleBar: true
            implicitHeight: Theme.titleHeight - 8
            Layout.rightMargin: 6
            onClicked: AppController.showSaveProblem()
            background: Rectangle {
                radius: Theme.radius
                color: Theme.dangerFill
            }
        }

        RibbonButton {
            objectName: "updateButton"
            visible: Updater.available
            iconName: "update"
            text: Updater.restartNeeded ? qsTr("Restart to update")
                : Updater.downloading && Updater.progress >= 0
                  ? qsTr("Updating %1%").arg(Math.floor(Updater.progress * 100)) : qsTr("Update")
            tip: qsTr("Ductus %1 is available").arg(Updater.latestVersion)
            onTitleBar: true
            checked: true
            implicitHeight: Theme.titleHeight - 8
            Layout.rightMargin: 6
            onClicked: bar.updateRequested()
        }

        TitleButton {
            objectName: "undoButton"
            visible: bar.width >= 480 || bar.mobile
            iconName: "undo"
            tip: qsTr("Undo (Ctrl+Z)")
            enabled: bar.canvas.canUndo
            onClicked: bar.canvas.undo()
        }
        TitleButton {
            objectName: "redoButton"
            visible: bar.width >= 480 || bar.mobile
            iconName: "redo"
            tip: qsTr("Redo (Ctrl+Shift+Z)")
            enabled: bar.canvas.canRedo
            onClicked: bar.canvas.redo()
        }

        Item { implicitWidth: 12 }

        Repeater {
            model: [
                { icon: "minimize", tip: qsTr("Minimize"), action: "min" },
                { icon: bar.window.visibility === Window.Maximized ? "restore" : "maximize",
                  tip: qsTr("Maximize"), action: "max" },
                { icon: "close", tip: qsTr("Close"), action: "close" }
            ]
            delegate: ToolButton {
                id: winButton
                required property var modelData
                objectName: "window_" + modelData.action
                Accessible.name: modelData.tip
                // A phone's apps fill the screen and close through the system.
                visible: !bar.mobile
                implicitWidth: 46
                implicitHeight: Theme.titleHeight
                focusPolicy: Qt.NoFocus
                display: AbstractButton.IconOnly
                icon.source: Qt.resolvedUrl("icons/" + modelData.icon + ".svg")
                icon.width: 16
                icon.height: 16
                icon.color: Theme.titleText
                onClicked: {
                    if (modelData.action === "min") bar.window.showMinimized()
                    else if (modelData.action === "max") bar.toggleMaximized()
                    else bar.window.close()
                }
                background: Rectangle {
                    color: winButton.hovered
                           ? (winButton.modelData.action === "close" ? "#d9363e" : Theme.titleHover)
                           : "transparent"
                }
            }
        }
    }
}

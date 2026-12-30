import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import Ductus

ApplicationWindow {
    id: window

    /// "system", "light" or "dark".
    property string themeMode: "system"
    property bool darkMode: false
    /// Pages turn dark with the app.
    property bool darkPages: true
    property color appColor: Theme.colors[0]
    property bool sidebarVisible: true
    property int sidebarWidth: Theme.sidebarWidth
    property bool penBarVisible: true
    /// Only the page and the pen bar.
    readonly property bool fullScreen: visibility === Window.FullScreen
    property bool penBarRight: false
    property bool pagesPanelVisible: false
    property bool sidebarRight: false
    property alias currentTab: titleBar.currentTab
    /// A phone or a narrow window: the notebooks open as a drawer over the page.
    readonly property bool compact: width < 720
    property bool drawerOpen: false
    /// The canvas of the half the ribbon, pen bar and keys act on.
    readonly property InkCanvas canvas: AppController.canvas === canvasB ? canvasB : canvasA
    readonly property InkCanvas idleCanvas: canvas === canvasA ? canvasB : canvasA
    readonly property PagePane pane: paneA.active ? paneA : paneB
    readonly property bool split: paneA.visible && paneB.visible

    function toggleSidebar() {
        if (compact)
            drawerOpen = !drawerOpen
        else
            sidebarVisible = !sidebarVisible
    }

    function showInSidebar(path, view) {
        if (compact)
            drawerOpen = true
        else
            sidebarVisible = true
        if (view === "notebooks")
            AppController.showInNotebooks(path)
        else if (view === "folders")
            AppController.reveal(path)
        else
            AppController.locate(path)
    }

    // Smaller than the screen, so restoring from maximized visibly does something; Android always fills it.
    readonly property bool mobile: ["android", "ios"].includes(Qt.platform.os)
    width: mobile ? Screen.desktopAvailableWidth : Math.min(1280, Math.round(Screen.desktopAvailableWidth * 0.9))
    height: mobile ? Screen.desktopAvailableHeight : Math.min(820, Math.round(Screen.desktopAvailableHeight * 0.9))
    /// Saved: a window maximized when Ductus closed opens maximized again.
    property bool maximized: false
    /// The left half's share of a split.
    property real splitRatio: 0.5
    // Showing the window reports "windowed" before the saved value is applied.
    property bool shown: false
    onVisibilityChanged: (state) => {
        if (shown && (state === Window.Maximized || state === Window.Windowed))
            maximized = state === Window.Maximized
    }
    onClosing: (close) => close.accepted = AppController.prepareClose()
    minimumWidth: 480
    minimumHeight: 320
    visible: true
    // Only without autosave or when it fails: otherwise it would flash after every stroke.
    readonly property string pageTitle: (AppController.unsaved && (AppController.autosaveDelay === 0 || AppController.saveFailed) ? "* " : "")
                                        + AppController.currentTitle
    title: pageTitle.length > 0 ? pageTitle + " - Ductus" : "Ductus"
    // Our own title bar holds the ribbon tabs.
    flags: Qt.Window | Qt.FramelessWindowHint
    color: Theme.ribbon
    // Standard controls follow the theme.
    palette.window: Theme.popup
    palette.windowText: Theme.text
    palette.base: Theme.field
    palette.alternateBase: Theme.hover
    palette.text: Theme.text
    palette.placeholderText: Theme.textMuted
    palette.button: Theme.hover
    palette.buttonText: Theme.text
    palette.highlight: Theme.accent
    palette.highlightedText: Theme.dark ? Theme.titleBar : "#ffffff"
    palette.light: Theme.popup
    palette.midlight: Theme.hover
    palette.mid: Theme.separator
    palette.dark: Theme.textMuted
    palette.toolTipBase: Theme.popup
    palette.toolTipText: Theme.text

    function updateTheme() {
        darkMode = themeMode === "dark"
            || (themeMode === "system" && Qt.styleHints.colorScheme === Qt.ColorScheme.Dark)
    }

    onThemeModeChanged: updateTheme()
    onDarkModeChanged: Theme.dark = darkMode
    onAppColorChanged: Theme.base = appColor
    Component.onCompleted: {
        updateTheme()
        Theme.dark = darkMode
        Theme.base = appColor
        AppController.otherCanvas = canvasB
        AppController.canvas = canvasA
        // After the settings are read.
        Qt.callLater(() => {
            if (maximized)
                showMaximized()
            shown = true
        })
        if (AppController.storageQuestionPending())
            storageDialog.open()
    }

    Connections {
        target: Qt.styleHints
        function onColorSchemeChanged() { window.updateTheme() }
    }

    property int visibilityBeforeScreenshot: Window.Windowed

    /// A PDF asks how to write on it first.
    function openFile(fileOrUrl) {
        if (AppController.openFile(fileOrUrl) === "pdf")
            askPdfMode(fileOrUrl)
    }

    /// PDFs still to be asked about: a file manager can open several at once.
    property var waitingPdfs: []

    function askPdfMode(fileOrUrl) {
        if (pdfModeDialog.visible) {
            waitingPdfs.push(fileOrUrl)
            return
        }
        pdfModeDialog.file = fileOrUrl
        pdfModeDialog.open()
    }

    function takeScreenshot() {
        visibilityBeforeScreenshot = visibility
        showMinimized()
        // Give the window manager time to hide us before the capture starts.
        screenshotDelay.start()
    }

    function restoreAfterScreenshot() {
        if (visibility === Window.Minimized)
            AppController.setFullScreen(window, visibilityBeforeScreenshot === Window.FullScreen, maximized)
        raise()
        requestActivate()
    }

    Timer {
        id: screenshotDelay
        interval: 400
        onTriggered: AppController.takeScreenshot()
    }

    /// What touch does when it isn't ignored: "Pen only" goes back to it.
    property int touchBefore: 0
    Connections {
        target: window.canvas
        function onInputSettingsChanged() {
            if (window.canvas.touchMode !== 2)
                window.touchBefore = window.canvas.touchMode
        }
    }
    function togglePenOnly() { canvas.touchMode = canvas.touchMode === 2 ? touchBefore : 2 }

    function toggleFullScreen() {
        AppController.setFullScreen(window, visibility !== Window.FullScreen, maximized)
    }

    /// Only the page, in full screen and with the laser; what was before, or null.
    property var beforePresenting: null
    readonly property bool presenting: beforePresenting !== null
    /// An import read in the meantime: asks where to put it afterwards.
    property var importWaiting: null
    /// Whether the notebook list can come up: full screen has it only as the drawer.
    readonly property bool sidebarShows: !presenting && (compact || !fullScreen)

    function present() {
        if (presenting || !canvas.enabled)
            return
        // What it names, or its button opens, isn't for the audience.
        toast.hide()
        beforePresenting = { canvas: canvas, tool: canvas.tool, fit: canvas.fit, zoom: canvas.zoom, fullScreen: fullScreen }
        drawerOpen = false
        canvas.clearSelection()
        canvas.tool = InkCanvas.Laser
        if (canvas.sheetCount > 0)
            canvas.fit = 2
        if (!fullScreen)
            toggleFullScreen()
    }

    function stopPresenting() {
        const before = beforePresenting
        if (!before)
            return
        beforePresenting = null
        const sheet = before.canvas.currentSheet
        before.canvas.tool = before.tool
        before.canvas.fit = before.fit
        if (before.fit === 0)
            before.canvas.zoomBy(before.zoom / before.canvas.zoom)
        before.canvas.focusSheet(sheet)
        if (fullScreen && !before.fullScreen)
            toggleFullScreen()
        if (importWaiting)
            importWaiting()
        importWaiting = null
    }

    // The window manager, or F11, may end full screen as well.
    onFullScreenChanged: if (!fullScreen) stopPresenting()

    Settings {
        category: "ui"
        property alias themeMode: window.themeMode
        property alias darkPages: window.darkPages
        property alias appColor: window.appColor
        property alias maximized: window.maximized
        property alias splitRatio: window.splitRatio
        property alias sidebarVisible: window.sidebarVisible
        property alias sidebarWidth: window.sidebarWidth
        property alias penBarRight: window.penBarRight
        property alias pagesPanelVisible: window.pagesPanelVisible
        property alias pageFit: canvasA.fit
        property alias touchBefore: window.touchBefore
        property alias touchMode: canvasA.touchMode
        property alias sidebarRight: window.sidebarRight
        property alias holdDelay: canvasA.holdDelay
        property alias palmRejection: canvasA.palmRejection
        property alias penButtonTool: canvasA.penButtonTool
        property alias penButton2Tool: canvasA.penButton2Tool
        property alias eraserEndTool: canvasA.eraserEndTool
        property alias penButtonsSwitch: canvasA.penButtonsSwitch
        property alias penTipVisible: canvasA.penTipVisible
        property alias penTipSize: canvasA.penTipSize
        property alias fingerDrawing: canvasA.fingerDrawing
        property alias penColor: canvasA.penColor
        property alias penWidth: canvasA.penWidth
        property alias penPattern: canvasA.penPattern
        property alias highlighterColor: canvasA.highlighterColor
        property alias highlighterWidth: canvasA.highlighterWidth
        property alias eraserWholeStrokes: canvasA.eraserWholeStrokes
        property alias eraserSize: canvasA.eraserSize
        property alias shapeAssist: canvasA.shapeAssist
        property alias penBarVisible: window.penBarVisible
        property alias penPresets: penBar.presetsJson
        property alias penBarUndoRedo: penBar.undoRedoShown
        property alias currentTab: titleBar.currentTab
        property alias mathSyntax: paneA.mathSyntax
        property alias mathFavorites: paneA.mathFavorites
        property alias mathCategory: paneA.mathCategory
        property alias pressureResponse: canvasA.pressureResponse
        property alias smoothing: canvasA.smoothing
    }

    function toggleBookmark() {
        const added = canvas.toggleBookmark()
        if (added < 0) {
            toast.show(qsTr("Bookmark removed."), false)
            return
        }
        const half = pane
        if (presenting) {
            toast.show(qsTr("Bookmark added."), false)
            return
        }
        nameBookmark = () => {
            half.showPages(true)
            Qt.callLater(() => half.nameBookmark(added))
        }
        offeredOn = canvas
        toast.show(qsTr("Bookmark added."), false, qsTr("Name it"), nameBookmark)
    }

    /// The half a toast's action is for, which needn't be the active one any more.
    property InkCanvas offeredOn: null
    property var nameBookmark: null
    /// Only offered until something else happens on the page.
    readonly property var undoPages: () => offeredOn.undo()
    Connections {
        target: window.offeredOn
        function onHistoryChanged() { toast.expire(window.undoPages) }
        function onDocumentOpened() { toast.expire(window.nameBookmark) }
        function onBookmarksChanged() { toast.expire(window.nameBookmark) }
    }

    Connections {
        target: AppController
        function onErrorOccurred(message) { toast.show(message, true) }
        function onOpenRequested(file) {
            // Not in front of the audience.
            window.stopPresenting()
            window.openFile(file)
        }
        function onNotice(message) { toast.show(message, false) }
        function onSaveBlocked(page, reason) {
            saveBlockedDialog.page = page
            saveBlockedDialog.reason = reason
            saveBlockedDialog.open()
        }
        function onOpenProgramRequested(path, name) {
            openProgramDialog.path = path
            openProgramDialog.name = name
            openProgramDialog.open()
        }
        function onWebLinkRequested(url) {
            webLinkDialog.url = url
            webLinkDialog.open()
        }
        function onLinkInTrash(name, trashId) { toast.offerRestore(name, trashId, qsTr("Restore")) }
        function onImportReady(kind, name, pages, sections, location) {
            // "Importing…" is over: the dialog says what was read.
            toast.hide()
            const ask = () => importDialog.show(kind, name, pages, sections, location)
            if (window.presenting)
                window.importWaiting = ask
            else
                ask()
        }
        function onTrashGone(id) { toast.forgetTrash(id) }
        function onTrashed(name, trashId) { toast.offerRestore(name, trashId, qsTr("Undo")) }
        function onPagesDeleted(from, count) {
            window.offeredOn = from
            toast.show(count > 1 ? qsTr("%n page(s) deleted.", "", count) : qsTr("Page deleted."), false,
                       qsTr("Undo"), window.undoPages)
        }
        // The drawer makes way for the page that was picked in it.
        function onCurrentPageChanged() {
            if (window.compact && AppController.currentPage.length > 0)
                window.drawerOpen = false
        }
        // Settings opens scrolled to the download, which sits below a long list of languages.
        function onModelsNeeded(id) {
            settingsDialog.showModels()
            const model = Models.entries.find(e => e.id === id)
            toast.show(model ? qsTr("Download \u201c%1\u201d first, then try again.").arg(model.title)
                             : qsTr("Download the recognizer for this first."), false)
        }
        function onScreenshotTaken(file) {
            window.restoreAfterScreenshot()
            canvas.insertImageFile(file)
        }
        function onScreenshotCancelled() { window.restoreAfterScreenshot() }
        function onScreenshotFailed(message) {
            window.restoreAfterScreenshot()
            toast.show(message, true)
        }
    }
    // The idle half follows the active one's pens, tools and input settings.
    Instantiator {
        model: ["tool", "penColor", "penWidth", "penPattern", "highlighterColor", "highlighterWidth",
                "eraserWholeStrokes", "eraserSize", "shapeAssist", "fingerDrawing", "holdDelay",
                "palmRejection", "touchMode", "penTipVisible", "penTipSize", "pressureResponse", "smoothing",
                "penButtonTool", "penButton2Tool", "eraserEndTool", "penButtonsSwitch"]
        delegate: Binding {
            required property string modelData
            target: window.idleCanvas
            property: modelData
            value: window.canvas[modelData]
            restoreMode: Binding.RestoreNone
        }
    }
    Instantiator {
        model: ["mathSyntax", "mathFavorites", "mathCategory"]
        delegate: Binding {
            required property string modelData
            target: paneA.active ? paneB : paneA
            property: modelData
            value: window.pane[modelData]
            restoreMode: Binding.RestoreNone
        }
    }
    Connections {
        target: Updater
        // One question at a time: the update waits for the storage question.
        function onUpdateFound() {
            if (storageDialog.visible)
                storageDialog.updateWaiting = true
            else
                updateDialog.open()
        }
    }

    UpdateDialog {
        id: updateDialog
        parent: Overlay.overlay
    }

    // What the title bar menu, the ribbon and the keyboard offer alike, in one place.
    QtObject {
        id: commands
        readonly property bool pageOpen: AppController.currentPage.length > 0
        readonly property bool canExport: pageOpen && AppController.pdfProblem.length === 0
        readonly property bool canImport: !AppController.importing
        function newPage() { newPageDialog.show("") }
        function newNotebook() { newNotebookDialog.show(AppController.defaultNotebookLocation()) }
        function openFile() { openFileDialog.open() }
        function importFile() { importFileDialog.open() }
        function importFolder() { importFolderDialog.open() }
        function openLibrary() { folderDialog.open() }
        function save() { AppController.save() }
        function closePage() { AppController.closePage() }
        function history() { historyDialog.show(AppController.currentPage) }
        function trash() { trashDialog.show() }
        function exportPdf() { exportDialog.show() }
        function exportPicture(sheet) { exportDialog.show("", "", sheet) }
        function printPage() { AppController.print() }
        function settings() { settingsDialog.open() }
        function clearPage() {
            if (!canvas.clear())
                return
            window.offeredOn = canvas
            toast.show(qsTr("Page cleared."), false, qsTr("Undo"), window.undoPages)
        }
        function help() { AppController.openWebLink(Help.url("")) }
        function insertPicture() { imageFileDialog.open() }
        function writeOnPdf() { pdfFileDialog.open() }
        function quit() { if (AppController.prepareClose()) Qt.quit() }
    }

    // A key two shortcuts list is reported as ambiguous.
    component Key: Shortcut { onActivatedAmbiguously: activated() }

    Shortcut { sequences: [StandardKey.Undo]; onActivated: canvas.undo() }
    Key { sequences: [StandardKey.Redo, "Ctrl+Y"]; onActivated: canvas.redo() }
    Shortcut {
        sequence: "Ctrl+Shift+C"
        enabled: canvas.selectionCount > 0
        onActivated: canvas.copySelectionAsPicture()
    }
    Shortcut { sequence: "Ctrl+0"; onActivated: canvas.resetView() }
    Shortcut { sequence: "Ctrl+1"; onActivated: canvas.fit = 1 }
    Shortcut { sequence: "Ctrl+2"; onActivated: canvas.fit = 2 }
    Shortcut { sequence: "Alt+Left"; enabled: canvas.sheetBefore >= 0; onActivated: canvas.goBack() }
    Shortcut { sequence: "Ctrl+D"; enabled: canvas.enabled; onActivated: window.toggleBookmark() }
    Shortcut {
        sequence: "Ctrl+G"
        enabled: canvas.enabled && canvas.sheetCount > 0 && !window.presenting
        onActivated: {
            window.pane.showPages(true)
            Qt.callLater(() => window.pane.askPage())
        }
    }
    Key { sequences: [StandardKey.ZoomIn, "Ctrl+="]; onActivated: canvas.zoomBy(1.25) }
    Shortcut { sequences: [StandardKey.ZoomOut]; onActivated: canvas.zoomBy(0.8) }
    Shortcut { sequence: "F11"; onActivated: window.toggleFullScreen() }
    Shortcut {
        sequence: "F6"
        enabled: !window.presenting
        onActivated: {
            if (tree.rows.activeFocus)
                canvas.forceActiveFocus()
            else if (tree.visible)
                tree.rows.forceActiveFocus()
        }
    }
    Shortcut { sequence: "F5"; onActivated: window.presenting ? window.stopPresenting() : window.present() }
    // Remote controls send Page Up and Page Down.
    Shortcut {
        sequences: ["PgDown", "Right", "Down", "Space"]
        enabled: window.presenting
        onActivated: canvas.turnPage(1)
    }
    Shortcut {
        sequences: ["PgUp", "Left", "Up", "Backspace"]
        enabled: window.presenting && canvas.selectionCount === 0
        onActivated: canvas.turnPage(-1)
    }
    Shortcut { sequence: "F1"; onActivated: commands.help() }
    // While presenting, no key shows another page, the notebooks or a dialog to the audience.
    Shortcut { sequence: "Ctrl+N"; enabled: !window.presenting; onActivated: commands.newPage() }
    Shortcut { sequence: "Ctrl+\\"; enabled: window.sidebarShows; onActivated: window.toggleSidebar() }
    // Renames the open page where it is listed, like a file manager.
    Shortcut {
        sequence: "F2"
        enabled: AppController.currentPage.length > 0 && window.sidebarShows
        onActivated: {
            window.showInSidebar(AppController.currentPage, "")
            tree.renaming = AppController.currentPage
        }
    }
    Shortcut { sequences: [StandardKey.Open]; enabled: !window.presenting; onActivated: commands.openFile() }
    Key { sequences: [StandardKey.Find]; enabled: !window.presenting; onActivated: titleBar.focusSearch(true) }
    Key { sequence: "Ctrl+K"; enabled: !window.presenting; onActivated: titleBar.focusSearch(false) }
    Shortcut { sequences: [StandardKey.Save]; onActivated: commands.save() }
    Shortcut { sequence: "Ctrl+W"; enabled: !window.presenting; onActivated: commands.closePage() }
    Shortcut {
        sequences: [StandardKey.NextChild, "Ctrl+PgDown"]
        enabled: !window.presenting
        onActivated: AppController.switchTab(1)
    }
    Key {
        sequences: [StandardKey.PreviousChild, "Ctrl+Shift+Tab", "Ctrl+PgUp"]
        enabled: !window.presenting
        onActivated: AppController.switchTab(-1)
    }
    // Not StandardKey.Quit: on Linux that is Ctrl+Q as well.
    Shortcut { sequence: "Ctrl+Q"; onActivated: commands.quit() }
    Shortcut { sequences: [StandardKey.Print]; enabled: commands.canExport; onActivated: commands.printPage() }
    // Selection editing; text fields keep these keys while they have focus.
    Shortcut { sequences: [StandardKey.Copy]; onActivated: canvas.copySelection() }
    Shortcut { sequences: [StandardKey.Cut]; onActivated: canvas.cutSelection() }
    Shortcut { sequences: [StandardKey.Paste]; onActivated: canvas.paste() }
    Shortcut { sequences: [StandardKey.SelectAll]; onActivated: canvas.selectAll() }
    Key {
        sequences: [StandardKey.Delete, "Backspace"]
        enabled: canvas.selectionCount > 0
        onActivated: canvas.deleteSelection()
    }
    Shortcut {
        sequence: "Escape"
        enabled: (canvas.selectionCount > 0 || canvas.textSelected) && !titleBar.searchOpen
        onActivated: canvas.clearSelection()
    }
    Shortcut {
        sequence: "Escape"
        // While searching it closes the search.
        enabled: window.fullScreen && canvas.selectionCount === 0 && !canvas.textSelected && !titleBar.searchOpen
        onActivated: window.presenting ? window.stopPresenting() : window.toggleFullScreen()
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        // Android's Back goes up: from the page to the notebook list, from there out of the app.
        // Open dialogs and menus take it first. Focus here, so Back arrives when nothing else has it.
        focus: true
        Keys.onBackPressed: (event) => {
            if (!window.mobile)
                event.accepted = false
            else if (window.presenting)
                window.stopPresenting()
            else if (window.pane.pagesDrawer && window.pane.pagesShown)
                window.pane.showPages(false)
            else if (window.compact && !window.drawerOpen && AppController.currentPage.length > 0)
                window.drawerOpen = true
            else
                AppController.moveToBack()
        }

        TitleBar {
            id: titleBar
            Layout.fillWidth: true
            window: window
            canvas: window.canvas
            compact: window.compact
            visible: !window.fullScreen || searching
            // In full screen it lies over the page, which would else move under the pen when it goes.
            Layout.bottomMargin: window.fullScreen ? -height : 0
            z: 1
            MouseArea {
                anchors.fill: parent
                z: -1
                enabled: window.fullScreen
            }
            commands: commands
            onSidebarToggled: window.toggleSidebar()
            onUpdateRequested: updateDialog.open()
        }

        Ribbon {
            Layout.fillWidth: true
            visible: !window.fullScreen
            canvas: window.canvas
            window: window
            tab: titleBar.currentTab
            commands: commands
        }

        // Beside the page, or a drawer over it on narrow screens.
        Item {
            id: body
            Layout.fillWidth: true
            Layout.fillHeight: true
            readonly property bool besidePage: !window.compact && tree.visible

            Rectangle {
                objectName: "drawerScrim"
                anchors.fill: parent
                z: 1
                visible: window.compact && window.drawerOpen
                color: "#66000000"
                MouseArea {
                    anchors.fill: parent
                    onClicked: window.drawerOpen = false
                }
            }

            NotebookTree {
                id: tree
                objectName: "notebookTree"
                z: 2
                height: parent.height
                width: window.compact ? Math.min(340, parent.width - 48)
                                      : Math.min(window.sidebarWidth, window.width * 0.6,
                                                 window.split ? pageArea.mostBeside : window.width)
                x: window.sidebarRight ? parent.width - width : 0
                visible: window.compact ? window.drawerOpen
                                        : window.sidebarVisible && !window.fullScreen
                onRight: window.sidebarRight

                MouseArea {
                    objectName: "sidebarResize"
                    property real startX
                    property int startWidth
                    x: window.sidebarRight ? 0 : parent.width - width
                    height: parent.height
                    width: 6
                    cursorShape: Qt.SizeHorCursor
                    // Rows beneath can be dragged too.
                    preventStealing: true
                    onPressed: (mouse) => {
                        startX = mapToItem(null, mouse.x, 0).x
                        startWidth = tree.width
                    }
                    onPositionChanged: (mouse) => {
                        const moved = mapToItem(null, mouse.x, 0).x - startX
                        const grown = window.sidebarRight ? -moved : moved
                        window.sidebarWidth = Math.round(Math.max(200, Math.min(640, startWidth + grown)))
                    }
                }
                onDeleteRequested: (path, name, isFolder) => {
                    deleteDialog.path = path
                    deleteDialog.name = name
                    deleteDialog.isFolder = isFolder
                    deleteDialog.open()
                }
                onOpenFolderRequested: commands.openLibrary()
                onNewPageRequested: (folder) => newPageDialog.show(folder)
                onNewNotebookRequested: (location) => newNotebookDialog.show(location)
                onMakeNotebookRequested: (folder) => newNotebookDialog.showForFolder(folder)
                onMoveRequested: (path, name, isFolder) => moveDialog.show(path, name, isFolder)
                onHistoryRequested: (path) => historyDialog.show(path)
                onExportRequested: (folder, name) => exportDialog.show(folder, name)
            }

            Item {
                id: pageArea
                x: body.besidePage && !window.sidebarRight ? tree.width : 0
                width: parent.width - (body.besidePage ? tree.width : 0)
                height: parent.height

                // The half at the window's left edge, where the pen bar sits.
                readonly property PagePane leftPane: paneA.visible ? paneA : paneB
                readonly property PagePane rightPane: paneB.visible ? paneB : paneA

                /// Both halves of a split keep room for their bars, such as Pause and Stop.
                readonly property int leastHalf: 210
                readonly property real mostBeside: window.width - 2 * leastHalf - divider.width
                readonly property real shared: width - divider.width
                function leftShare(wanted) {
                    const least = Math.min(leastHalf, shared / 2)
                    return Math.round(Math.max(least, Math.min(shared - least, wanted)))
                }

                function paneAt(scenePosition) {
                    for (const pane of [paneA, paneB]) {
                        const p = pane.area.mapFromItem(null, scenePosition)
                        if (pane.visible && p.x >= 0 && p.x < pane.area.width && p.y >= 0 && p.y < pane.area.height)
                            return pane
                    }
                    return null
                }

                /// Room a half's floating bars leave at a side, for the pen bar where it is beside them.
                function inset(pane, right) {
                    if (!penBar.visible || right !== window.penBarRight || pane !== (right ? rightPane : leftPane))
                        return 8
                    return 8 + (right ? width - penBar.x : penBar.x + penBar.width)
                }

                // A tab dragged onto the other half moves there; onto the empty side of a lone half, it splits.
                function tabDragged(from, path, scenePosition, dropped) {
                    const target = paneAt(scenePosition)
                    let hint = ""
                    if (target && target !== from) {
                        hint = "pane"
                    } else if (target && !window.split && !window.compact && from.pages.length > 1) {
                        const p = target.area.mapFromItem(null, scenePosition)
                        const besideRight = target === paneA
                        if (besideRight ? p.x > target.area.width / 2 : p.x < target.area.width / 2)
                            hint = besideRight ? "right" : "left"
                    }
                    paneA.dropHint = dropped || target !== paneA ? "" : hint
                    paneB.dropHint = dropped || target !== paneB ? "" : hint
                    if (!dropped || hint.length === 0)
                        return
                    if (hint === "pane")
                        AppController.moveTab(path, target.canvas)
                    else
                        AppController.openBeside(path)
                }

                component PageCanvas: InkCanvas {
                    required property PagePane pane
                    objectName: pane.active ? "canvas" : "otherCanvas"
                    anchors.fill: parent
                    z: -1
                    deskColor: Theme.desk
                    darkPages: window.darkMode && window.darkPages
                    enabled: pane.page.length > 0
                    onNotice: (message, error) => toast.show(message, error)
                }

                RowLayout {
                    anchors.fill: parent
                    spacing: 0

                    PagePane {
                        id: paneA
                        canvas: canvasA
                        // In a split, the divider sets this half's share; the other half takes the rest.
                        Layout.fillWidth: !window.split
                        Layout.fillHeight: true
                        Layout.preferredWidth: window.split ? pageArea.leftShare(pageArea.shared * window.splitRatio) : -1
                        // An emptied half gives way; a phone shows only the active one.
                        visible: (pages.length > 0 || paneB.pages.length === 0)
                                 && (!(window.compact || window.presenting) || active || paneB.pages.length === 0)
                        window: window
                        leftInset: pageArea.inset(paneA, false)
                        rightInset: pageArea.inset(paneA, true)
                        onNewPageRequested: commands.newPage()
                        onSearchRequested: (text) => titleBar.searchFor(text)
                        onTabDragged: (path, scenePosition, dropped) => pageArea.tabDragged(paneA, path, scenePosition, dropped)

                        PageCanvas {
                            id: canvasA
                            pane: paneA
                        }
                    }

                    Item {
                        id: divider
                        objectName: "splitDivider"
                        Layout.fillHeight: true
                        Layout.preferredWidth: 7
                        visible: window.split
                        // Above the halves: its grip reaches into them, wide enough for a finger or pen.
                        z: 1
                        Rectangle {
                            anchors.horizontalCenter: parent.horizontalCenter
                            readonly property bool held: dividerDrag.containsMouse || dividerDrag.pressed
                            width: held ? 3 : 1
                            height: parent.height
                            color: held ? Theme.accent : Theme.ribbonBorder
                        }
                        MouseArea {
                            id: dividerDrag
                            anchors.fill: parent
                            anchors.leftMargin: -6
                            anchors.rightMargin: -6
                            hoverEnabled: true
                            cursorShape: Qt.SplitHCursor
                            onPositionChanged: (mouse) => {
                                if (!pressed)
                                    return
                                const x = mapToItem(pageArea, mouse.x, 0).x / pageArea.width * pageArea.shared
                                window.splitRatio = Math.max(0.2, Math.min(0.8, pageArea.leftShare(x) / pageArea.shared))
                            }
                            onDoubleClicked: window.splitRatio = 0.5
                            ToolTip.visible: containsMouse && !pressed
                            ToolTip.delay: 800
                            ToolTip.text: qsTr("Drag to resize the halves; double-click for equal halves")
                        }
                    }

                    PagePane {
                        id: paneB
                        canvas: canvasB
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        visible: pages.length > 0 && (!(window.compact || window.presenting) || active)
                        window: window
                        leftInset: pageArea.inset(paneB, false)
                        rightInset: pageArea.inset(paneB, true)
                        onNewPageRequested: commands.newPage()
                        onSearchRequested: (text) => titleBar.searchFor(text)
                        onTabDragged: (path, scenePosition, dropped) => pageArea.tabDragged(paneB, path, scenePosition, dropped)

                        PageCanvas {
                            id: canvasB
                            pane: paneB
                        }
                    }
                }

                PenBar {
                    id: penBar
                    objectName: "penBar"
                    canvas: window.canvas
                    onRight: window.penBarRight
                    onScreenshotRequested: window.takeScreenshot()
                    onPictureRequested: commands.insertPicture()
                    fullScreen: window.fullScreen
                    onFullScreenToggled: window.toggleFullScreen()
                    onPenOnlyToggled: window.togglePenOnly()
                    /// Only offered until the bar is changed again.
                    property var undoReset: null
                    onPresetsJsonChanged: toast.expire(undoReset)
                    onRestored: (before) => {
                        undoReset = () => penBar.presetsJson = before
                        toast.show(qsTr("The default bar is back."), false, qsTr("Undo"), undoReset)
                    }
                    // Full screen has no ribbon, so the bar is the way to the tools and back.
                    visible: (window.penBarVisible && window.canvas.enabled || window.fullScreen) && !window.presenting
                    x: window.penBarRight ? parent.width - width - 10 : 10
                    // Centred on the page, below the tabs.
                    readonly property Item area: pageArea.leftPane.area
                    // A recording's bar needs the whole width of a narrow half: this one ends above it.
                    readonly property real below: (onRight ? pageArea.rightPane : pageArea.leftPane).barsBelow
                    y: pageArea.leftPane.areaTop + (area.height - below - height) / 2
                    height: Math.min(implicitHeight, area.height - below - 20)
                    clip: true
                }

                PresentBar {
                    objectName: "presentBar"
                    visible: window.presenting
                    canvas: window.canvas
                    anchors.horizontalCenter: parent.horizontalCenter
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: 12
                    onClosed: window.stopPresenting()
                }

                Toast {
                    id: toast
                    function offerRestore(name, trashId, label) {
                        const message = qsTr("\u201c%1\u201d is in the trash.").arg(name)
                        // It would open another page in front of the audience.
                        if (window.presenting)
                            return show(message, false)
                        show(message, false, label, () => AppController.restoreFromTrash(trashId))
                        offered = trashId
                    }
                    /// What its button would restore; gone with the message.
                    property string offered
                    onActionChanged: offered = ""
                    /// `id` left the trash, or everything did for "".
                    function forgetTrash(id) {
                        if (offered.length > 0 && (id.length === 0 || id === offered))
                            hide()
                    }
                    // Above dialogs too, whose scrim would hide it; at the top there, away from their buttons.
                    parent: Overlay.overlay
                    room: pageArea.width
                    x: pageArea.x + (pageArea.width - width) / 2
                    readonly property bool dialogOpen: [
                        settingsDialog, trashDialog, historyDialog, moveDialog, saveBlockedDialog, deleteDialog,
                        newPageDialog, newNotebookDialog, importDialog, pdfModeDialog, exportDialog, openProgramDialog,
                        webLinkDialog, storageDialog, updateDialog
                    ].some(d => d.visible)
                    y: dialogOpen ? 12
                       : window.height - height - (window.presenting ? 68 : 24) - Math.max(paneA.barHeight, paneB.barHeight)
                }
            }
        }
    }

    ResizeHandles {
        anchors.fill: parent
        window: window
        visible: window.visibility === Window.Windowed
    }

    FolderDialog {
        id: folderDialog
        title: qsTr("Choose a library folder")
        // Three slashes before Windows' C:/ too.
        currentFolder: AppController.libraryPath.indexOf("://") >= 0 ? AppController.libraryPath
                       : "file:///" + AppController.libraryPath.replace(/^\/+/, "")
        onAccepted: AppController.openLibrary(selectedFolder.toString())
    }

    FileDialog {
        id: imageFileDialog
        title: qsTr("Add a picture")
        nameFilters: [qsTr("Pictures (*.png *.jpg *.jpeg *.webp *.gif *.bmp *.PNG *.JPG *.JPEG)"),
                      qsTr("All files (*)")]
        onAccepted: canvas.insertImageFile(selectedFile.toString())
    }

    FileDialog {
        id: openFileDialog
        title: qsTr("Open")
        nameFilters: [qsTr("Notes pages and PDFs (*.svg *.pdf *.PDF)"),
                      importFileDialog.notesFilter, qsTr("All files (*)")]
        onAccepted: window.openFile(selectedFile.toString())
    }

    FileDialog {
        id: importFileDialog
        readonly property string notesFilter:
            qsTr("Notes from other apps (*.xopp *.xoj *.rnote *.one *.onetoc2 *.onepkg)")
        title: qsTr("Import notes")
        nameFilters: [notesFilter, qsTr("Xournal++ (*.xopp *.xoj)"), qsTr("Rnote (*.rnote)"),
                      qsTr("OneNote (*.one *.onetoc2 *.onepkg)"), qsTr("All files (*)")]
        onAccepted: AppController.importNotes(selectedFile.toString())
    }

    // A OneNote notebook folder, or any folder of notes, becomes one notebook.
    FolderDialog {
        id: importFolderDialog
        title: qsTr("Import a notebook folder")
        onAccepted: AppController.importNotes(selectedFolder.toString())
    }

    FileDialog {
        id: pdfFileDialog
        title: qsTr("Choose a PDF")
        nameFilters: [qsTr("PDF documents (*.pdf)")]
        onAccepted: window.askPdfMode(selectedFile.toString())
    }

    FileDialog {
        id: insertPdfDialog
        property InkCanvas target: null
        property int after: 0
        title: qsTr("Insert pages of a PDF")
        nameFilters: [qsTr("PDF documents (*.pdf)")]
        onAccepted: AppController.insertPdfPages(target, selectedFile.toString(), after)
    }
    function askInsertedPdf(target, after) {
        insertPdfDialog.target = target
        insertPdfDialog.after = after
        insertPdfDialog.open()
    }

    // Asked on every import: write on the PDF itself, or on a page over it.
    AppDialog {
        id: pdfModeDialog
        objectName: "pdfModeDialog"
        acceptButton.objectName: "pdfModeConfirm"
        help: "pdf"

        property string file
        /// "annotate", "pages" or "printout".
        property string mode: "annotate"
        readonly property bool printout: mode === "printout"

        title: qsTr("How do you want to write on this PDF?")
        acceptText: printout ? qsTr("Insert") : qsTr("Import")
        onClosed: if (window.waitingPdfs.length > 0) window.askPdfMode(window.waitingPdfs.shift())
        onAboutToShow: {
            pdfPlace.location = AppController.defaultPageFolder()
            pdfPlace.browsing = false
            if (printout && !window.canvas.enabled)
                mode = "annotate"
        }
        onAccepted: {
            if (printout)
                window.canvas.insertPdfFile(file)
            else
                AppController.importPdf(file, mode === "annotate", pdfPlace.location)
        }

        body: Column {
            spacing: 8
            Repeater {
                model: [
                    { mode: "annotate", name: "pdfModeAnnotate", label: qsTr("Write on the PDF"),
                      hint: qsTr("A copy goes into the notebook; your ink is saved in that copy as annotations, so other PDF readers show it too.") },
                    { mode: "pages", name: "pdfModePages", label: qsTr("Import as note pages"),
                      hint: qsTr("The PDF becomes the background of a notes page.") },
                    { mode: "printout", name: "pdfModePrintout", label: qsTr("Insert into this page"),
                      hint: qsTr("Its pages become pictures on the open page, to move and resize like any picture.") }
                ]
                delegate: AbstractButton {
                    id: option
                    required property var modelData
                    readonly property bool chosen: pdfModeDialog.mode === modelData.mode
                    objectName: modelData.name
                    text: modelData.label
                    Accessible.description: modelData.hint
                    Accessible.role: Accessible.RadioButton
                    Accessible.checkable: true
                    Accessible.checked: chosen
                    visible: modelData.mode !== "printout" || window.canvas.enabled
                    width: pdfModeDialog.availableWidth
                    height: visible ? optionText.implicitHeight + 20 : 0
                    onClicked: pdfModeDialog.mode = modelData.mode
                    background: Rectangle {
                        radius: 8
                        color: option.chosen ? Theme.checked : (option.hovered ? Theme.hover : "transparent")
                        border.width: 1
                        border.color: option.chosen ? Theme.accent : Theme.separator
                    }
                    contentItem: Column {
                        id: optionText
                        padding: 10
                        spacing: 2
                        Label {
                            text: option.modelData.label
                            color: Theme.text
                            font.pixelSize: 13
                            font.weight: Font.DemiBold
                        }
                        Note {
                            width: option.width - 20
                            text: option.modelData.hint
                        }
                    }
                }
            }
            PlacePicker {
                id: pdfPlace
                visible: !pdfModeDialog.printout
                width: pdfModeDialog.availableWidth
            }
            Note {
                objectName: "pdfModeFile"
                width: pdfModeDialog.availableWidth
                text: qsTr("%1 is only read, never changed.").arg(AppController.fileName(pdfModeDialog.file))
                font.pixelSize: 11
            }
        }
    }

    // A new dialog per export: a reused portal dialog keeps its first name.
    QtObject {
        id: exportDialog

        property string exportFolder

        // Named after the page or notebook, in Documents or the last export folder.
        /// With `sheet`, that page of the open page as a picture; -1 for all of its pages.
        function show(folder, title, sheet) {
            const picture = sheet !== undefined
            const notebook = folder || ""
            const name = (notebook.length > 0 ? title : AppController.currentTitle)
                .replace(/[\\/:*?"<>|]/g, "_").trim() || qsTr("Page")
            const target = exportFolder.length > 0 ? exportFolder
                         : StandardPaths.writableLocation(StandardPaths.DocumentsLocation).toString()
            const dialog = exportDialogComponent.createObject(window, { notebook: notebook, picture: picture, sheet: sheet ?? 0 })
            // Set after creation: as creation properties the name is lost.
            dialog.currentFolder = target
            dialog.selectedFile = target + "/" + encodeURIComponent(name) + (picture ? ".png" : ".pdf")
            dialog.open()
        }
    }

    Component {
        id: exportDialogComponent
        FileDialog {
            id: dialog
            /// A notebook or folder to export whole; "" for the open page.
            property string notebook
            property bool picture: false
            property int sheet: 0

            title: picture ? qsTr("Export as a picture") : qsTr("Export as PDF")
            fileMode: FileDialog.SaveFile
            nameFilters: [picture ? qsTr("Pictures (*.png)") : qsTr("PDF documents (*.pdf)")]
            defaultSuffix: picture ? "png" : "pdf"
            onAccepted: {
                exportDialog.exportFolder = currentFolder.toString()
                if (picture)
                    AppController.exportPicture(selectedFile.toString(), sheet)
                else if (notebook.length > 0)
                    AppController.exportFolder(notebook, selectedFile.toString())
                else
                    AppController.exportPdf(selectedFile.toString())
                dialog.destroy()
            }
            onRejected: dialog.destroy()
        }
    }

    // Android, once: notes inside the app go with it and are out of reach of sync apps.
    AppDialog {
        id: storageDialog
        objectName: "storageDialog"
        help: "storage"
        enterButton: null
        property bool updateWaiting: false
        title: qsTr("Keep your notes in Documents?")
        message: qsTr("In Documents/Ductus your notebooks stay when the app is removed, and backups and sync apps such as Nextcloud or Syncthing find them. Ductus needs access to your files for that (\u201cAll files access\u201d).")
        acceptText: qsTr("Allow access")
        rejectText: qsTr("Keep them in the app")
        onAccepted: {
            AppController.storageQuestionAnswered()
            AppController.useSharedStorage()
        }
        onRejected: AppController.storageQuestionAnswered()
        onClosed: {
            if (updateWaiting) {
                updateWaiting = false
                updateDialog.open()
            }
        }
    }

    TrashDialog {
        id: trashDialog
    }

    HistoryDialog {
        id: historyDialog
    }

    MoveDialog {
        id: moveDialog
    }

    // The page stays open, with everything on it, until it is saved or given up.
    AppDialog {
        id: saveBlockedDialog
        objectName: "saveBlockedDialog"

        property string page
        property string reason

        preferredWidth: 520
        title: qsTr("“%1” couldn't be saved").arg(page)
        message: qsTr("%1\n\nYour changes are still on the open page. Check that the folder is there and can be written to, then try again.").arg(reason)
        acceptText: qsTr("Try again")
        rejectText: qsTr("Keep open")
        extraText: qsTr("Discard changes")
        onAccepted: AppController.save()
        onExtraChosen: AppController.discardChanges()
    }

    AppDialog {
        id: deleteDialog
        objectName: "deleteDialog"

        property string path
        property string name
        property bool isFolder

        title: isFolder ? qsTr("Delete \u201c%1\u201d and everything in it?").arg(name)
                        : qsTr("Delete \u201c%1\u201d?").arg(name)
        message: qsTr("It moves to the trash on this device. Undo it right away, or restore it later from File › Trash.")
        acceptText: qsTr("Delete")
        destructive: true
        acceptButton.objectName: "confirmDelete"
        onAccepted: AppController.remove(path)
    }

    AppDialog {
        id: openProgramDialog
        objectName: "openProgramDialog"

        property string path
        property string name

        title: qsTr("Open \u201c%1\u201d?").arg(name)
        message: qsTr("Ductus doesn't know this kind of file. It may be a program: open it only if you trust where it came from.")
        acceptText: qsTr("Open")
        destructive: true
        acceptButton.objectName: "confirmOpenProgram"
        onAccepted: AppController.openExternally(path, true)
    }

    AppDialog {
        id: webLinkDialog
        objectName: "webLinkDialog"

        property string url

        title: qsTr("Open this address in the browser?")
        message: url
        acceptText: qsTr("Open")
        onAccepted: AppController.openWebLink(url)
    }

    SettingsDialog {
        id: settingsDialog
        canvas: window.canvas
        window: window
        onOpenFolderRequested: commands.openLibrary()
        onUpdateRequested: {
            close()
            updateDialog.open()
        }
        onTrashRequested: {
            close()
            trashDialog.show()
        }
    }

    NewPageDialog { id: newPageDialog }
    ImportDialog { id: importDialog }
    NewNotebookDialog { id: newNotebookDialog }
}

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

Rectangle {
    id: ribbon

    required property InkCanvas canvas
    required property ApplicationWindow window
    /// The commands Main offers here, in the title bar menu and on the keyboard.
    required property var commands
    property string tab: "draw"

    implicitHeight: Theme.ribbonHeight
    color: Theme.ribbon

    Rectangle {
        anchors { left: parent.left; right: parent.right; bottom: parent.bottom }
        height: 1
        color: Theme.ribbonBorder
    }

    /// `change` holds a color, width or pattern.
    function changePen(pen, change, tool) {
        for (const what in change)
            canvas[pen + what[0].toUpperCase() + what.slice(1)] = change[what]
        canvas.tool = tool
    }

    function openBelow(popup, item) {
        const at = item.mapToItem(ribbon, 0, item.height)
        popup.x = at.x
        popup.y = at.y
        popup.open()
    }

    component Separator: Rectangle {
        Layout.preferredWidth: 1
        Layout.preferredHeight: 26
        Layout.leftMargin: 6
        Layout.rightMargin: 6
        color: Theme.separator
    }

    // The color a pen draws in, under its icon.
    component ColorMark: Rectangle {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 4
        width: 16
        height: 3
        radius: 1.5
    }

    component OptionsButton: RibbonButton {
        iconName: "chevron"
        implicitWidth: 18
        padding: 0
        icon.width: 12
        icon.height: 12
        rotation: 90
    }

    component ToolChoice: RibbonButton {
        required property int tool
        choice: true
        checked: ribbon.canvas.shownTool === tool
        onClicked: ribbon.canvas.tool = tool
    }

    component ToolButtons: RowLayout {
        spacing: 2
        ToolChoice {
            objectName: "toolLasso"
            iconName: "lasso"
            tip: qsTr("Lasso: circle ink to select it, then drag, copy or delete it")
            tool: InkCanvas.Lasso
        }
        ToolChoice {
            objectName: "toolHand"
            iconName: "hand"
            tip: qsTr("Hand: drag text, formulas and pictures to move them, their corners to resize; elsewhere it scrolls")
            tool: InkCanvas.Hand
        }
        ToolChoice {
            objectName: "toolPen"
            iconName: "pen"
            tip: qsTr("Pen")
            tool: InkCanvas.Pen
            ColorMark { color: ribbon.canvas.darkPages ? ribbon.canvas.pageColor(ribbon.canvas.penColor) : ribbon.canvas.penColor }
        }
        OptionsButton {
            objectName: "penOptions"
            tip: qsTr("Pen color, width and line")
            onClicked: ribbon.openBelow(penPopup, this)
        }
        ToolChoice {
            objectName: "toolHighlighter"
            iconName: "highlighter"
            tip: qsTr("Highlighter")
            tool: InkCanvas.Highlighter
            ColorMark { color: ribbon.canvas.highlighterColor }
        }
        OptionsButton {
            objectName: "highlighterOptions"
            tip: qsTr("Highlighter color and width")
            onClicked: ribbon.openBelow(highlighterPopup, this)
        }
        ToolChoice {
            objectName: "toolEraser"
            iconName: "eraser"
            tip: ribbon.canvas.eraserWholeStrokes
                 ? qsTr("Eraser: removes whole strokes (also: pen eraser end or barrel button)")
                 : qsTr("Eraser: removes the ink it touches (also: pen eraser end or barrel button)")
            tool: InkCanvas.Eraser
        }
        OptionsButton {
            objectName: "eraserOptions"
            tip: qsTr("Eraser options")
            onClicked: eraserMenu.popup(this, 0, height)
        }
        ToolChoice {
            objectName: "toolSpace"
            iconName: "space"
            tip: qsTr("Insert space: drag down to push everything below the pen further down, or up to close a gap")
            tool: InkCanvas.Space
        }
        ToolChoice {
            objectName: "toolLaser"
            iconName: "laser"
            tip: qsTr("Laser pointer: lines fade and are never saved")
            tool: InkCanvas.Laser
        }
        ToolChoice {
            objectName: "toolText"
            iconName: "text"
            tip: qsTr("Text: click on the page to type; click a text box to edit it")
            tool: InkCanvas.Text
        }
        ToolChoice {
            objectName: "toolSelectText"
            // Only a PDF has text to select.
            visible: ribbon.canvas.pageKind === "pdf" || checked
            iconName: "select-text"
            tip: qsTr("Select the PDF's text: drag over it to copy, highlight or search for it; double-click for a word")
            tool: InkCanvas.SelectText
        }
    }

    component PatternButton: RibbonButton {
        required property var modelData
        readonly property string key: modelData.key
        objectName: "pattern_" + key
        text: modelData.label
        iconName: "pattern-" + key
        tip: modelData.tip
        choice: true
        enabled: ribbon.canvas.pageKind !== "pdf"
        checked: enabled && ribbon.canvas.pagePattern === key
        onClicked: ribbon.canvas.setPageStyle("", ribbon.canvas.pageLandscape, key)
    }

    AppMenu {
        id: importMenu
        AppMenuItem {
            objectName: "importFile"
            text: qsTr("Notes file…")
            onTriggered: ribbon.commands.importFile()
        }
        AppMenuItem {
            objectName: "importFolder"
            text: qsTr("Notebook folder…")
            onTriggered: ribbon.commands.importFolder()
        }
    }

    AppMenu {
        id: exportMenu
        property int pages: 0
        onAboutToShow: pages = AppController.exportedPages()
        AppMenuItem {
            objectName: "exportPdf"
            text: qsTr("PDF…")
            onTriggered: ribbon.commands.exportPdf()
        }
        AppMenuItem {
            objectName: "exportPictureOne"
            text: qsTr("Picture of the page in view…")
            onTriggered: ribbon.commands.exportPicture(Math.max(0, ribbon.canvas.currentSheet))
        }
        AppMenuItem {
            // A phone or tablet's save dialog gives access to one file only.
            visible: exportMenu.pages > 1 && Qt.platform.os !== "android" && Qt.platform.os !== "ios"
            objectName: "exportPictureAll"
            text: qsTr("Pictures of all %n page(s)…", "", exportMenu.pages)
            onTriggered: ribbon.commands.exportPicture(-1)
        }
    }

    AppMenu {
        id: shareMenu
        AppMenuItem {
            objectName: "sharePdf"
            text: qsTr("As PDF")
            onTriggered: AppController.sharePage(true)
        }
        AppMenuItem {
            objectName: "sharePicture"
            text: qsTr("Page in view as a picture")
            onTriggered: AppController.sharePage(false)
        }
    }

    EraserMenu {
        id: eraserMenu
        canvas: ribbon.canvas
    }

    component OptionsPopup: Popup {
        padding: 12
        // The press that closes it shouldn't also draw on the page.
        modal: true
        dim: false
        focus: true
        closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
        background: PopupFrame {}
    }

    OptionsPopup {
        id: penPopup
        contentItem: PenOptions {
            namePrefix: "pen"
            color: ribbon.canvas.penColor
            strokeWidth: ribbon.canvas.penWidth
            pattern: ribbon.canvas.penPattern
            onPicked: (change) => ribbon.changePen("pen", change, InkCanvas.Pen)
        }
    }

    OptionsPopup {
        id: highlighterPopup
        contentItem: PenOptions {
            namePrefix: "highlighter"
            highlighter: true
            color: ribbon.canvas.highlighterColor
            strokeWidth: ribbon.canvas.highlighterWidth
            onPicked: (change) => ribbon.changePen("highlighter", change, InkCanvas.Highlighter)
        }
    }

    ScrollArrows {
        id: arrows
        anchors.fill: parent
        anchors.bottomMargin: 1
        target: scroller
        readonly property Item row: stack.children[stack.currentIndex] ?? null
        needed: (row ? row.implicitWidth : 0) + 20
    }

    // A narrow window (a phone) scrolls the buttons sideways instead of cutting them off.
    Flickable {
        id: scroller
        anchors.fill: arrows
        anchors.leftMargin: arrows.endSpace
        anchors.rightMargin: arrows.endSpace
        clip: true
        contentWidth: Math.max(width, arrows.needed)
        contentHeight: height
        flickableDirection: Flickable.HorizontalFlick
        boundsBehavior: Flickable.StopAtBounds
        interactive: arrows.more

        StackLayout {
            id: stack
            x: 10
            width: scroller.contentWidth - 20
            // The rows are as tall as their buttons: centred here.
            y: Math.round((scroller.height - height) / 2)
            height: Theme.buttonSize
            currentIndex: ["file", "draw", "insert", "page", "view"].indexOf(ribbon.tab)
            onCurrentIndexChanged: scroller.contentX = 0

            RowLayout {
                spacing: 2
                RibbonButton {
                    objectName: "fileNewPage"
                    iconName: "page-add"
                    text: qsTr("New page")
                    tip: qsTr("New page: choose its name and notebook (Ctrl+N)")
                    onClicked: ribbon.commands.newPage()
                }
                RibbonButton {
                    objectName: "fileNewNotebook"
                    iconName: "plus"
                    text: qsTr("New notebook")
                    tip: qsTr("New notebook: choose its name and where it is saved")
                    onClicked: ribbon.commands.newNotebook()
                }
                RibbonButton {
                    objectName: "fileClosePage"
                    iconName: "close"
                    text: qsTr("Close page")
                    tip: qsTr("Close page (Ctrl+W)")
                    enabled: ribbon.commands.pageOpen
                    onClicked: ribbon.commands.closePage()
                }
                Separator {}
                RibbonButton {
                    objectName: "fileOpen"
                    iconName: "file-open"
                    text: qsTr("Open…")
                    tip: qsTr("Open a notes page or PDF (Ctrl+O)")
                    onClicked: ribbon.commands.openFile()
                }
                RibbonButton {
                    objectName: "fileImport"
                    iconName: "import"
                    text: AppController.importing ? qsTr("Importing…") : qsTr("Import…")
                    tip: qsTr("Bring in notes from Xournal++, Rnote or OneNote: a file or a whole notebook folder")
                    enabled: ribbon.commands.canImport
                    onClicked: importMenu.popup(this, 0, height)
                }
                RibbonButton {
                    objectName: "fileOpenLibrary"
                    visible: AppController.canChooseLibrary
                    iconName: "folder-open"
                    text: qsTr("Library…")
                    tip: qsTr("Choose the folder your notebooks live in")
                    onClicked: ribbon.commands.openLibrary()
                }
                RibbonButton {
                    objectName: "fileSave"
                    iconName: "save"
                    text: qsTr("Save")
                    tip: qsTr("Pages save automatically; this saves right now (Ctrl+S)")
                    onClicked: {
                        ribbon.commands.save()
                        AppController.notice(qsTr("Saved."))
                    }
                }
                RibbonButton {
                    objectName: "fileHistory"
                    iconName: "history"
                    text: qsTr("Versions…")
                    tip: qsTr("Earlier versions of this page")
                    enabled: ribbon.commands.pageOpen
                    onClicked: ribbon.commands.history()
                }
                RibbonButton {
                    objectName: "fileTrash"
                    iconName: "delete"
                    text: qsTr("Trash…")
                    tip: qsTr("Deleted pages and notebooks, to restore them")
                    onClicked: ribbon.commands.trash()
                }
                Separator {}
                RibbonButton {
                    objectName: "fileExport"
                    iconName: "export"
                    text: qsTr("Export…")
                    tip: qsTr("Save the page as a PDF or as pictures")
                    enabled: ribbon.commands.canExport
                    onClicked: exportMenu.popup(this, 0, height)
                }
                RibbonButton {
                    objectName: "fileShare"
                    visible: AppController.canShare
                    iconName: "share"
                    text: qsTr("Share")
                    tip: qsTr("Send the page to another app")
                    enabled: ribbon.commands.canExport
                    onClicked: shareMenu.popup(this, 0, height)
                }
                RibbonButton {
                    objectName: "filePrint"
                    iconName: "print"
                    text: qsTr("Print…")
                    tip: qsTr("Print this page (Ctrl+P)")
                    enabled: ribbon.commands.canExport
                    onClicked: ribbon.commands.printPage()
                }
                Separator {}
                RibbonButton {
                    objectName: "fileSettings"
                    iconName: "settings"
                    text: qsTr("Settings")
                    onClicked: ribbon.commands.settings()
                }
                RibbonButton {
                    objectName: "fileHelp"
                    iconName: "info"
                    text: qsTr("Help")
                    tip: qsTr("Open the documentation (F1)")
                    onClicked: ribbon.commands.help()
                }
                Item { Layout.fillWidth: true }
            }

            RowLayout {
                // Without an open page there is nothing to draw on.
                enabled: ribbon.canvas.enabled
                spacing: 2
                ToolButtons {}
                Separator {}
                RibbonButton {
                    objectName: "selectAll"
                    iconName: "select-all"
                    tip: qsTr("Select everything on the page (Ctrl+A)")
                    onClicked: ribbon.canvas.selectAll()
                }
                RibbonButton {
                    objectName: "pageToText"
                    iconName: "ink-to-text"
                    text: qsTr("Page to text")
                    tip: qsTr("Replace all handwriting on the page with typed text")
                    enabled: !AppController.converting
                    onClicked: AppController.convertSelection("page")
                }
                RibbonButton {
                    objectName: "paste"
                    iconName: "paste"
                    tip: qsTr("Paste ink or a screenshot (Ctrl+V)")
                    onClicked: ribbon.canvas.paste()
                }
                Separator {}
                RibbonButton {
                    objectName: "shapeAssist"
                    iconName: "auto-shapes"
                    text: qsTr("Auto shapes")
                    tip: qsTr("Hold the pen still at the end of a stroke to turn it into a line, arrow, circle or polygon")
                    checkable: true
                    checked: ribbon.canvas.shapeAssist
                    onClicked: ribbon.canvas.shapeAssist = checked
                }
                RibbonButton {
                    objectName: "rulerToggle"
                    iconName: "ruler"
                    text: qsTr("Ruler")
                    tip: qsTr("A straightedge on the page: strokes begun at its edge are straight")
                    checkable: true
                    checked: ribbon.canvas.rulerVisible
                    onClicked: ribbon.canvas.rulerVisible = checked
                }
                Separator {}
                RibbonButton {
                    objectName: "touchLock"
                    iconName: "pen-only"
                    text: qsTr("Pen only")
                    tip: qsTr("Pen only: touch does nothing on the page, wherever the hand rests")
                    checkable: true
                    checked: ribbon.canvas.touchMode === 2
                    // Back to what it was, one finger or two.
                    property int before: 0
                    onClicked: {
                        if (checked) {
                            before = ribbon.canvas.touchMode
                            ribbon.canvas.touchMode = 2
                        } else {
                            ribbon.canvas.touchMode = before
                        }
                    }
                }
                RibbonButton {
                    objectName: "fingerDrawing"
                    enabled: ribbon.canvas.touchMode !== 2
                    iconName: "finger-draw"
                    text: qsTr("Finger draws")
                    tip: qsTr("Draw with a finger. When off, fingers only scroll and zoom.")
                    checkable: true
                    checked: ribbon.canvas.fingerDrawing
                    onClicked: ribbon.canvas.fingerDrawing = checked
                }
                Item { Layout.fillWidth: true }
            }

            RowLayout {
                spacing: 2
                RibbonButton {
                    objectName: "insertScreenshot"
                    iconName: "screenshot"
                    text: qsTr("Screenshot")
                    tip: qsTr("Take a screenshot of an area of the screen and put it on the page. Pictures already on the clipboard paste with Ctrl+V.")
                    enabled: ribbon.canvas.enabled
                    onClicked: ribbon.window.takeScreenshot()
                }
                RibbonButton {
                    objectName: "insertImage"
                    iconName: "image"
                    text: qsTr("Picture…")
                    tip: qsTr("Add a picture file; you can also drop pictures onto the page")
                    enabled: ribbon.canvas.enabled
                    onClicked: ribbon.commands.insertPicture()
                }
                RibbonButton {
                    objectName: "insertPdf"
                    iconName: "pdf"
                    text: qsTr("PDF…")
                    tip: AppController.pdfProblem.length > 0 ? AppController.pdfProblem
                                                             : qsTr("Write on a PDF, e.g. lecture slides")
                    enabled: AppController.pdfProblem.length === 0
                    onClicked: ribbon.commands.writeOnPdf()
                }
                Separator {}
                ToolChoice {
                    objectName: "insertText"
                    iconName: "text"
                    text: qsTr("Text")
                    tip: qsTr("Type on the page: click where the text should go")
                    tool: InkCanvas.Text
                    enabled: ribbon.canvas.enabled
                }
                ToolChoice {
                    objectName: "insertMath"
                    iconName: "math"
                    text: qsTr("Math")
                    tip: qsTr("Write a formula in LaTeX or Typst: click where it should go, or on a formula to change it")
                    tool: InkCanvas.Math
                    enabled: ribbon.canvas.enabled
                }
                Separator {}
                RibbonButton {
                    objectName: "insertRecording"
                    iconName: "microphone"
                    text: qsTr("Record")
                    tip: qsTr("Record the sound while you write, e.g. in a lecture. Played back, the ink appears as you wrote it.")
                    enabled: ribbon.canvas.enabled && !AppController.sound.recording
                    onClicked: AppController.sound.record()
                }
                RibbonButton {
                    objectName: "insertPlayRecording"
                    iconName: "play-recording"
                    text: qsTr("Play recording")
                    tip: qsTr("Hear this page's recording and watch the page being written. Tap ink to hear what was said then.")
                    visible: AppController.sound.available
                    enabled: !AppController.sound.recording
                    onClicked: AppController.sound.openPlayer()
                }
                Separator {}
                RibbonButton {
                    objectName: "insertBookmark"
                    readonly property bool set: ribbon.canvas.bookmarks.some(b => b.sheet >= 0 && b.sheet === ribbon.canvas.currentSheet)
                    iconName: set ? "bookmark-set" : "bookmark"
                    text: qsTr("Bookmark")
                    tip: qsTr("Mark this place, or remove its mark (Ctrl+D)")
                    checkable: true
                    // Clicking would otherwise replace the binding.
                    onToggled: checked = Qt.binding(() => set)
                    checked: set
                    enabled: ribbon.canvas.enabled
                    onClicked: ribbon.window.toggleBookmark()
                }
                Item { Layout.fillWidth: true }
            }

            RowLayout {
                // Without an open page there is nothing to draw on.
                enabled: ribbon.canvas.enabled
                spacing: 2
                Repeater {
                    model: Papers.sizes
                    delegate: RibbonButton {
                        required property var modelData
                        objectName: "page_" + modelData.key
                        text: modelData.label
                        tip: modelData.tip
                        choice: true
                        enabled: ribbon.canvas.pageKind !== "pdf"
                        checked: ribbon.canvas.pageKind === modelData.key
                        onClicked: ribbon.canvas.setPageStyle(modelData.key, ribbon.canvas.pageLandscape, "")
                    }
                }
                RibbonButton {
                    objectName: "pageLandscape"
                    iconName: "landscape"
                    text: qsTr("Landscape")
                    checkable: true
                    enabled: ribbon.canvas.pageKind !== "endless" && ribbon.canvas.pageKind !== "pdf"
                    checked: ribbon.canvas.pageLandscape
                    onClicked: ribbon.canvas.setPageStyle("", checked, "")
                }
                Separator {}
                Repeater {
                    model: Papers.patterns
                    delegate: PatternButton {}
                }
                Separator {}
                Repeater {
                    model: [{ level: 0, label: qsTr("Narrow", "line spacing") },
                            { level: 1, label: qsTr("Normal") },
                            { level: 2, label: qsTr("Wide", "line spacing") }]
                    delegate: RibbonButton {
                        required property var modelData
                        objectName: "spacing" + modelData.level
                        text: modelData.label
                        tip: ["lined", "cornell", "music"].includes(ribbon.canvas.pagePattern) ? qsTr("Space between the lines")
                                                                   : qsTr("Space between the grid lines or dots")
                        choice: true
                        enabled: ribbon.canvas.pageKind !== "pdf" && ribbon.canvas.pagePattern !== "blank"
                        checked: enabled && ribbon.canvas.pageSpacing === modelData.level
                        onClicked: ribbon.canvas.pageSpacing = modelData.level
                    }
                }
                Separator { visible: ribbon.canvas.pageKind === "pdf" }
                RibbonButton {
                    objectName: "insertBlankPage"
                    visible: ribbon.canvas.pageKind === "pdf"
                    iconName: "page-add"
                    text: qsTr("Add blank page")
                    tip: qsTr("A blank page for notes after the PDF page in view")
                    onClicked: AppController.insertBlankPage()
                }
                Item { Layout.fillWidth: true }
                Note {
                    visible: ribbon.canvas.pageKind === "pdf"
                    text: qsTr("The PDF sets the paper of this page.")
                }
            }

            RowLayout {
                spacing: 2
                RibbonButton {
                    objectName: "zoomOut"
                    iconName: "zoom-out"
                    tip: qsTr("Zoom out (Ctrl+−)")
                    onClicked: ribbon.canvas.zoomBy(0.8)
                }
                Label {
                    objectName: "zoomLabel"
                    Layout.preferredWidth: 52
                    horizontalAlignment: Text.AlignHCenter
                    text: Math.round(ribbon.canvas.zoom * 100) + "%"
                    color: Theme.text
                    font.pixelSize: 13
                }
                RibbonButton {
                    objectName: "zoomIn"
                    iconName: "zoom-in"
                    tip: qsTr("Zoom in (Ctrl++)")
                    onClicked: ribbon.canvas.zoomBy(1.25)
                }
                RibbonButton {
                    objectName: "zoomReset"
                    iconName: "zoom-reset"
                    tip: qsTr("Actual size (Ctrl+0)")
                    onClicked: ribbon.canvas.resetView()
                }
                RibbonButton {
                    objectName: "fitWidth"
                    iconName: "fit-width"
                    text: qsTr("Fit width")
                    tip: qsTr("Fit the page's width to the window, also when it changes size (Ctrl+1)")
                    checkable: true
                    checked: ribbon.canvas.fit === 1
                    onClicked: ribbon.canvas.fit = checked ? 1 : 0
                }
                RibbonButton {
                    objectName: "fitPage"
                    iconName: "fit-page"
                    text: qsTr("Fit page")
                    tip: qsTr("Show the whole page (Ctrl+2)")
                    checkable: true
                    checked: ribbon.canvas.fit === 2
                    onClicked: ribbon.canvas.fit = checked ? 2 : 0
                }
                Separator {}
                RibbonButton {
                    objectName: "pagesPanelToggle"
                    iconName: "pages"
                    text: qsTr("Pages")
                    tip: qsTr("Small pictures of the pages, a PDF's contents and your bookmarks (Ctrl+G goes to a page)")
                    checkable: true
                    enabled: ribbon.canvas.sheetCount > 0 || ribbon.canvas.bookmarks.length > 0
                    checked: enabled && ribbon.window.pagesPanelVisible
                    onClicked: ribbon.window.pagesPanelVisible = checked
                }
                RibbonButton {
                    objectName: "penBarToggle"
                    iconName: "pen-bar"
                    text: qsTr("Pen bar")
                    tip: qsTr("Your favorite pens at the side of the page")
                    checkable: true
                    checked: ribbon.window.penBarVisible
                    onClicked: ribbon.window.penBarVisible = checked
                }
                Separator {}
                RibbonButton {
                    objectName: "fullscreen"
                    iconName: "fullscreen"
                    tip: qsTr("Full screen (F11)")
                    checkable: true
                    checked: ribbon.window.visibility === Window.FullScreen
                    onClicked: ribbon.window.toggleFullScreen()
                }
                RibbonButton {
                    objectName: "present"
                    iconName: "present"
                    text: qsTr("Present")
                    tip: qsTr("Only the page, one at a time, with the laser pointer (F5)")
                    enabled: ribbon.canvas.enabled
                    onClicked: ribbon.window.present()
                }
                RibbonButton {
                    objectName: "darkMode"
                    iconName: "dark-mode"
                    text: qsTr("Dark mode")
                    checkable: true
                    checked: ribbon.window.darkMode
                    onClicked: ribbon.window.themeMode = checked ? "dark" : "light"
                }
                RibbonButton {
                    objectName: "darkPages"
                    iconName: "dark-page"
                    text: qsTr("Dark pages")
                    tip: qsTr("Dark paper and light ink in dark mode. Files, exports and prints keep their colors.")
                    checkable: true
                    enabled: ribbon.window.darkMode
                    checked: enabled && ribbon.window.darkPages
                    onClicked: ribbon.window.darkPages = checked
                }
                Item { Layout.fillWidth: true }
            }
        }
    }
}

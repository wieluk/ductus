import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import Ductus

Dialog {
    id: dialog

    required property InkCanvas canvas
    required property ApplicationWindow window
    property int section: 0

    /// Handwriting, scrolled down to the recognizers to download.
    function showModels() {
        section = 4
        open()
        Qt.callLater(() => {
            const flick = handwritingSection
            const y = modelsAnchor.mapToItem(flick.contentItem, 0, 0).y - 8
            flick.contentY = Math.max(0, Math.min(y, flick.contentHeight - flick.height))
        })
    }

    signal openFolderRequested()
    signal updateRequested()
    signal trashRequested()

    objectName: "settingsDialog"
    title: qsTr("Settings")
    anchors.centerIn: parent
    modal: true
    padding: 0
    /// Phones: sections in a strip on top, labels above their controls.
    readonly property bool narrow: window.width < 600
    readonly property bool mobile: ["android", "ios"].includes(Qt.platform.os)
    width: narrow ? window.width - 16 : Math.min(780, window.width - 40)
    height: narrow ? window.height - 24 : Math.min(580, window.height - 60)

    Overlay.modal: Rectangle { color: Theme.scrim }

    background: PopupFrame { radius: 12 }

    // Downloading it again takes a while: removing asks first.
    AppDialog {
        id: removeModelDialog
        objectName: "removeModelDialog"
        property string modelId
        property string modelTitle
        function ask(model) {
            modelId = model.id
            modelTitle = model.title
            open()
        }
        title: qsTr("Remove \u201c%1\u201d?").arg(modelTitle)
        message: qsTr("Handwriting can't be read with it until it is downloaded again.")
        acceptText: qsTr("Remove")
        destructive: true
        onAccepted: Models.remove(modelId)
    }

    // AppController reads these keys too (pages/, hwr/).
    Settings {
        id: hwr
        category: "hwr"
        property bool search: false
        /// Percent of the processor's cores the built-in recognizer may use.
        property int processor: 50
        /// The handwriting languages, as codes: "de,en"; "" follows the system.
        property string lang: ""

        // Settings are written a moment late, but AppController looks now.
        onSearchChanged: setValue("search", search)
        onProcessorChanged: setValue("processor", processor)
        onLangChanged: setValue("lang", lang)
    }
    onAboutToShow: langs.sortChosen()
    onClosed: AppController.readScans()
    Connections {
        target: Models
        function onChanged() {
            if (Models.busy === "" && !dialog.opened)
                AppController.readScans()
        }
    }

    Settings {
        id: pages
        category: "pages"
        property bool useDefault: false
        property string kind: "endless"
        property bool landscape: false
        property string pattern: "dotted"

        onUseDefaultChanged: setValue("useDefault", useDefault)
        onKindChanged: setValue("kind", kind)
        onLandscapeChanged: setValue("landscape", landscape)
        onPatternChanged: setValue("pattern", pattern)
    }

    header: RowLayout {
        spacing: 0
        Label {
            Layout.fillWidth: true
            Layout.margins: 20
            Layout.bottomMargin: 8
            text: dialog.title
            color: Theme.text
            font.pixelSize: 18
            font.weight: Font.DemiBold
        }
        RibbonButton {
            objectName: "settingsClose"
            Layout.rightMargin: 12
            iconName: "close"
            tip: qsTr("Close")
            onClicked: dialog.close()
        }
    }

    component Heading: RowLayout {
        property alias text: headingLabel.text
        /// The Help topic its button opens; no button when empty.
        property string help: ""
        Layout.fillWidth: true
        Layout.topMargin: 8
        spacing: 4
        Label {
            id: headingLabel
            color: Theme.accent
            font.pixelSize: 12
            font.weight: Font.DemiBold
            font.capitalization: Font.AllUppercase
        }
        HelpButton {
            visible: parent.help.length > 0
            topic: parent.help
            implicitWidth: 28
            implicitHeight: 28
            // As high as a heading without one, so the gaps between headings stay the same.
            Layout.topMargin: -7
            Layout.bottomMargin: -7
        }
        Item { Layout.fillWidth: true }
    }

    component Described: ColumnLayout {
        property string label
        property string hint
        Layout.fillWidth: true
        spacing: 1
        Label {
            Layout.fillWidth: true
            text: parent.label
            color: Theme.text
            font.pixelSize: 13
            font.weight: Font.DemiBold
            wrapMode: Text.WordWrap
        }
        Note {
            Layout.fillWidth: true
            visible: text.length > 0
            text: parent.hint
        }
    }

    /// A setting's name and hint, and beside or below them its control.
    component Setting: GridLayout {
        id: setting
        property string label
        property string hint
        /// What the control needs: it goes below where the words would be squeezed.
        property real controlWidth: 0
        readonly property bool stacked: dialog.narrow || width > 0 && controlWidth + columnSpacing + 220 > width
        Layout.fillWidth: true
        columns: stacked ? 1 : 2
        rowSpacing: 6
        columnSpacing: 12
        Described {
            label: setting.label
            hint: setting.hint
        }
    }

    /// Picks one of `values` for the property `key` of `on`.
    component Choice: Setting {
        id: picker
        property var options: []
        required property var on
        required property string key
        /// What each option stands for; its index when left out.
        property var values: options.map((_, index) => index)
        controlWidth: {
            let sum = 0
            for (let i = 0; i < buttons.count; ++i)
                sum += (buttons.itemAt(i)?.implicitWidth ?? 0) + (i > 0 ? 2 : 0)
            return Math.ceil(sum)
        }
        Flow {
            Layout.fillWidth: picker.stacked
            Layout.preferredWidth: picker.controlWidth
            spacing: 2
            Repeater {
                id: buttons
                model: picker.options
                delegate: RibbonButton {
                    required property string modelData
                    required property int index
                    objectName: picker.objectName + index
                    text: modelData
                    choice: true
                    Accessible.role: Accessible.RadioButton
                    Accessible.name: picker.label + ": " + modelData
                    checked: picker.on[picker.key] === picker.values[index]
                    onClicked: picker.on[picker.key] = picker.values[index]
                }
            }
        }
    }

    component ComboChoice: Setting {
        id: combo
        property string boxName
        property alias options: box.model
        property alias textRole: box.textRole
        property alias valueRole: box.valueRole
        property var value
        signal picked(var value)
        controlWidth: 240
        AppComboBox {
            id: box
            objectName: combo.boxName
            Accessible.name: combo.label
            Layout.preferredWidth: 240
            Layout.fillWidth: dialog.narrow
            currentIndex: Math.max(0, model.findIndex(o => o[valueRole] === combo.value))
            onActivated: combo.picked(currentValue)
        }
    }

    /// What a pen button stands for: one of the tools, or the chosen one.
    component PenButton: ComboChoice {
        required property string key
        boxName: objectName + "Tool"
        options: [{ tool: -1, name: qsTr("Current tool") }, { tool: InkCanvas.Pen, name: qsTr("Pen") },
                  { tool: InkCanvas.Highlighter, name: qsTr("Highlighter") },
                  { tool: InkCanvas.Eraser, name: qsTr("Eraser") }, { tool: InkCanvas.Lasso, name: qsTr("Lasso") },
                  { tool: InkCanvas.Hand, name: qsTr("Hand") },
                  { tool: InkCanvas.Space, name: qsTr("Insert space") },
                  { tool: InkCanvas.SelectText, name: qsTr("Select PDF text") },
                  { tool: InkCanvas.Laser, name: qsTr("Laser pointer") }]
        textRole: "name"
        valueRole: "tool"
        value: dialog.canvas[key]
        onPicked: (tool) => dialog.canvas[key] = tool
    }

    component Toggle: RowLayout {
        id: toggle
        property string label
        property string hint
        /// The property it switches, `key` of `on`.
        required property var on
        required property string key
        Layout.fillWidth: true
        spacing: 12
        Described {
            label: toggle.label
            hint: toggle.hint
        }
        AbstractButton {
            id: knob
            objectName: toggle.objectName + "Switch"
            // Larger to a finger than it looks.
            implicitWidth: 40
            implicitHeight: 36
            topInset: 7
            bottomInset: 7
            Layout.topMargin: -7
            Layout.bottomMargin: -7
            checkable: true
            checked: toggle.on[toggle.key]
            // With Tab only, as the other buttons.
            focusPolicy: Qt.TabFocus
            Keys.onReturnPressed: click()
            Keys.onEnterPressed: click()
            Accessible.role: Accessible.CheckBox
            Accessible.name: toggle.label
            Accessible.description: toggle.hint
            FocusRing {
                anchors.margins: -3
                anchors.topMargin: 4
                anchors.bottomMargin: 4
                radius: 14
            }
            onClicked: toggle.on[toggle.key] = checked
            background: Rectangle {
                radius: 11
                color: knob.checked ? Theme.accent : Theme.separator
                Rectangle {
                    width: 18
                    height: 18
                    radius: 9
                    y: 2
                    x: knob.checked ? parent.width - width - 2 : 2
                    color: knob.checked ? Theme.accentText : "white"
                    Behavior on x { NumberAnimation { duration: 120 } }
                }
            }
        }
    }

    // A Flickable, not a ScrollView: that one doesn't scroll for a mouse drag, and the pen
    // off the page is a mouse.
    component Section: Flickable {
        id: section
        default property alias content: column.data
        contentHeight: column.implicitHeight
        boundsBehavior: Flickable.StopAtBounds
        flickableDirection: Flickable.VerticalFlick
        clip: true
        ScrollBar.vertical: AppScrollBar {
            id: bar
            objectName: section.objectName + "Bar"
        }
        FocusReveal { flick: section }
        ColumnLayout {
            id: column
            // The scroll bar gets its own strip instead of covering the options.
            width: section.width - (bar.visible ? bar.width + 8 : 0)
            spacing: 18
        }
    }

    contentItem: GridLayout {
        columns: dialog.narrow ? 1 : 3
        rowSpacing: 0
        columnSpacing: 0

        ListView {
            id: sections
            objectName: "settingsSections"
            Layout.preferredWidth: dialog.narrow ? -1 : 190
            Layout.preferredHeight: dialog.narrow ? 40 : -1
            Layout.fillWidth: dialog.narrow
            Layout.fillHeight: !dialog.narrow
            Layout.leftMargin: 10
            Layout.rightMargin: dialog.narrow ? 10 : 0
            Layout.bottomMargin: dialog.narrow ? 4 : 12
            orientation: dialog.narrow ? ListView.Horizontal : ListView.Vertical
            interactive: dialog.narrow
            clip: dialog.narrow
            currentIndex: dialog.section
            // The strip shows the open section, also when the app opens one far along.
            onCurrentIndexChanged: positionViewAtIndex(currentIndex, ListView.Contain)
            onWidthChanged: positionViewAtIndex(currentIndex, ListView.Contain)
            spacing: 2
            model: [qsTr("Pen & input"), qsTr("New pages"), qsTr("Appearance"),
                    qsTr("Library"), qsTr("Handwriting"), qsTr("About")]
            delegate: AbstractButton {
                id: entry
                required property string modelData
                required property int index
                objectName: "settingsSection" + index
                text: modelData
                width: dialog.narrow ? implicitContentWidth : ListView.view.width
                height: 36
                focusPolicy: Qt.TabFocus
                Keys.onReturnPressed: click()
                Keys.onEnterPressed: click()
                Accessible.role: Accessible.PageTab
                onVisualFocusChanged: if (visualFocus) ListView.view.positionViewAtIndex(index, ListView.Contain)
                FocusRing {}
                onClicked: dialog.section = index
                contentItem: Label {
                    leftPadding: 12
                    rightPadding: dialog.narrow ? 12 : 0
                    text: entry.modelData
                    verticalAlignment: Text.AlignVCenter
                    color: dialog.section === entry.index ? Theme.accent : Theme.text
                    font.pixelSize: 13
                    font.weight: dialog.section === entry.index ? Font.DemiBold : Font.Normal
                }
                background: Rectangle {
                    radius: Theme.radius
                    color: dialog.section === entry.index ? Theme.checked
                                                          : (entry.hovered ? Theme.hover : "transparent")
                }
            }
        }

        Rectangle {
            Layout.preferredWidth: dialog.narrow ? -1 : 1
            Layout.preferredHeight: dialog.narrow ? 1 : -1
            Layout.fillWidth: dialog.narrow
            Layout.fillHeight: !dialog.narrow
            Layout.bottomMargin: 12
            color: Theme.separator
        }

        StackLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.leftMargin: dialog.narrow ? 16 : 20
            Layout.rightMargin: dialog.narrow ? 16 : 20
            Layout.bottomMargin: 16
            currentIndex: dialog.section

            Section {
                objectName: "penSettings"
                Heading { text: qsTr("Writing"); help: "pen" }
                Choice {
                    objectName: "pressure"
                    label: qsTr("Pressure")
                    hint: qsTr("How hard you press for a bold line. Off keeps every line the same width.")
                    options: [qsTr("Light", "pen pressure"), qsTr("Normal"), qsTr("Firm"), qsTr("Off")]
                    on: dialog.canvas; key: "pressureResponse"
                }
                Choice {
                    objectName: "smoothing"
                    label: qsTr("Smoothing")
                    hint: qsTr("Evens out shaky lines. Off draws exactly what the pen reports.")
                    options: [qsTr("Off"), qsTr("Low"), qsTr("Normal"), qsTr("High")]
                    on: dialog.canvas; key: "smoothing"
                }
                Toggle {
                    objectName: "penTip"
                    label: qsTr("Show the pen tip")
                    hint: qsTr("A small dot marks where the pen hovers. The mouse pointer stays hidden either way.")
                    on: dialog.canvas; key: "penTipVisible"
                }
                Choice {
                    objectName: "penTipSize"
                    enabled: dialog.canvas.penTipVisible
                    label: qsTr("Pen tip size")
                    options: [qsTr("Small"), qsTr("Medium"), qsTr("Large")]
                    on: dialog.canvas; key: "penTipSize"
                    values: [1.5, 2.5, 4]
                }

                Heading { text: qsTr("Shapes"); help: "shapes" }
                Toggle {
                    objectName: "shapes"
                    label: qsTr("Hold to make a shape")
                    hint: qsTr("Rest the pen at the end of a stroke and it becomes a straight line, arrow, circle or polygon.")
                    on: dialog.canvas; key: "shapeAssist"
                }
                Choice {
                    objectName: "holdDelay"
                    enabled: dialog.canvas.shapeAssist
                    label: qsTr("Hold for")
                    hint: qsTr("How long the pen has to rest before the shape appears.")
                    options: [qsTr("Short"), qsTr("Normal"), qsTr("Long")]
                    on: dialog.canvas; key: "holdDelay"
                    values: [350, 500, 800]
                }

                Heading { text: qsTr("Eraser") }
                Choice {
                    objectName: "eraserMode"
                    label: qsTr("The eraser removes")
                    hint: qsTr("Applies to the eraser tool and the pen's eraser end.")
                    options: [qsTr("What it touches"), qsTr("Whole strokes")]
                    on: dialog.canvas; key: "eraserWholeStrokes"
                    values: [false, true]
                }
                Choice {
                    objectName: "eraserSize"
                    label: qsTr("Eraser size")
                    hint: qsTr("Also in the eraser's menus. The pen shows a ring this large while erasing.")
                    options: ["S", "M", "L", "XL"]
                    on: dialog.canvas; key: "eraserSize"
                    values: [4, 8, 16, 30]
                }

                Heading { text: qsTr("Pen buttons"); help: "penButtons" }
                Choice {
                    objectName: "penButtonsMode"
                    label: qsTr("Side buttons work")
                    options: [qsTr("While held"), qsTr("On click")]
                    on: dialog.canvas; key: "penButtonsSwitch"
                    values: [false, true]
                }
                PenButton {
                    objectName: "penButton"
                    label: qsTr("Side button")
                    hint: dialog.canvas.penButtonsSwitch
                          ? qsTr("Click it to switch to this tool, and again to switch back.")
                          : qsTr("Hold it while the tip touches the page to use this instead.")
                    key: "penButtonTool"
                }
                PenButton {
                    objectName: "penButton2"
                    // Windows has one side button; pens with two mostly report the other as the eraser end.
                    visible: dialog.canvas.hasSecondPenButton
                    label: qsTr("Second side button")
                    hint: qsTr("On pens with two, the one farther from the tip.")
                    key: "penButton2Tool"
                }
                PenButton {
                    objectName: "eraserEnd"
                    label: qsTr("Eraser end")
                    hint: dialog.canvas.hasSecondPenButton ? "" : qsTr("Windows also reports the second side button of many pens as this.")
                    key: "eraserEndTool"
                }

                Heading { text: qsTr("Pen test") }
                Described {
                    label: qsTr("What the pen reports")
                    hint: qsTr("Press harder and softer, tilt the pen, and try its buttons and eraser end.")
                }
                PenTest {
                    objectName: "penTest"
                    Layout.fillWidth: true
                    canvas: dialog.canvas
                }

                Heading { text: qsTr("Touch"); help: "touch" }
                Choice {
                    objectName: "touchMode"
                    label: qsTr("Touch on the page")
                    hint: qsTr("Two fingers zoom and scroll either way. With \u201cIgnored\u201d only the pen and the mouse work on the page; menus and buttons still take touch.")
                    options: [qsTr("One finger scrolls"), qsTr("Two fingers scroll"), qsTr("Ignored")]
                    on: dialog.canvas; key: "touchMode"
                }
                Toggle {
                    objectName: "fingerDrawing"
                    enabled: dialog.canvas.touchMode !== 2
                    label: qsTr("Draw with a finger")
                    hint: qsTr("When off, fingers only scroll and zoom, and only the pen writes.")
                    on: dialog.canvas; key: "fingerDrawing"
                }
                Choice {
                    objectName: "palmRejection"
                    enabled: dialog.canvas.touchMode !== 2
                    label: qsTr("Ignore touch after writing")
                    hint: qsTr("A hand resting on the screen while you write doesn't move the page. Longer is safer, shorter lets you scroll sooner.")
                    options: [qsTr("0.3 s"), qsTr("0.6 s"), qsTr("1.2 s")]
                    on: dialog.canvas; key: "palmRejection"
                    values: [300, 600, 1200]
                }
            }

            Section {
                Heading { text: qsTr("New pages"); help: "newPage" }
                Choice {
                    objectName: "newPageStyle"
                    label: qsTr("Style of new pages")
                    hint: qsTr("Copy the paper and background of the page you're on, or always use the style below.")
                    options: [qsTr("Like the open page"), qsTr("Always the same")]
                    on: pages; key: "useDefault"
                    values: [false, true]
                }
                Choice {
                    objectName: "newPageKind"
                    enabled: pages.useDefault
                    label: qsTr("Paper")
                    options: Papers.sizes.map(s => s.label)
                    on: pages; key: "kind"
                    values: Papers.sizes.map(s => s.key)
                }
                Toggle {
                    objectName: "newPageLandscape"
                    enabled: pages.useDefault && pages.kind !== "endless"
                    label: qsTr("Landscape")
                    on: pages; key: "landscape"
                }
                ComboChoice {
                    boxName: "newPagePattern"
                    enabled: pages.useDefault
                    label: qsTr("Background")
                    options: Papers.patterns
                    textRole: "label"
                    valueRole: "key"
                    value: pages.pattern
                    onPicked: (pattern) => pages.pattern = pattern
                }
            }

            Section {
                Heading { text: qsTr("Language") }
                ComboChoice {
                    boxName: "appLanguage"
                    label: qsTr("App language")
                    hint: qsTr("The language of menus and messages. Handwriting languages are under Handwriting.")
                    options: Translations.languages
                    textRole: "name"
                    valueRole: "code"
                    value: Translations.language
                    onPicked: (code) => Translations.language = code
                }
                Heading { text: qsTr("Theme") }
                Choice {
                    objectName: "theme"
                    label: qsTr("Colors")
                    hint: qsTr("Follow the system switches with your desktop's dark mode.")
                    options: [qsTr("System"), qsTr("Light"), qsTr("Dark")]
                    on: dialog.window; key: "themeMode"
                    values: ["system", "light", "dark"]
                }
                Toggle {
                    objectName: "darkPagesSetting"
                    label: qsTr("Dark pages in dark mode")
                    hint: qsTr("Dark paper and light ink on the screen. Files, exports and prints keep their colors.")
                    on: dialog.window; key: "darkPages"
                }
                Setting {
                    label: qsTr("App color")
                    hint: qsTr("The title bar, buttons and highlights; the grays take on its tint.")
                    controlWidth: 280
                    Flow {
                        // The colors and More colors in one row.
                        Layout.preferredWidth: 280
                        Layout.fillWidth: dialog.narrow
                        spacing: 2
                        Repeater {
                            model: Theme.colors
                            delegate: ColorSwatch {
                                required property string modelData
                                required property int index
                                objectName: "appColor" + index
                                swatch: modelData
                                selected: Qt.colorEqual(dialog.window.appColor, modelData)
                                onClicked: dialog.window.appColor = modelData
                            }
                        }
                        RibbonButton {
                            objectName: "appColorMore"
                            iconName: "color"
                            tip: qsTr("More colors…")
                            implicitWidth: 28
                            implicitHeight: 28
                            padding: 3
                            onClicked: {
                                appColorDialog.selectedColor = dialog.window.appColor
                                appColorDialog.open()
                            }
                        }
                        ColorDialog {
                            id: appColorDialog
                            title: qsTr("Choose a color")
                            onAccepted: dialog.window.appColor = selectedColor
                        }
                    }
                }
                Heading { text: qsTr("Around the page") }
                Toggle {
                    objectName: "sidebar"
                    // A small window has it as a drawer, which is only ever open for a moment.
                    visible: !dialog.window.compact
                    label: qsTr("Notebook list")
                    hint: qsTr("The sidebar with folders and notebooks (%1).").arg("Ctrl+\\")
                    on: dialog.window; key: "sidebarVisible"
                }
                Choice {
                    objectName: "sidebarSide"
                    enabled: dialog.window.sidebarVisible || dialog.window.compact
                    label: qsTr("Notebook list side")
                    hint: qsTr("Next to the page on the left or the right.")
                    options: [qsTr("Left"), qsTr("Right")]
                    on: dialog.window; key: "sidebarRight"
                    values: [false, true]
                }
                Toggle {
                    objectName: "penBar"
                    label: qsTr("Pen bar")
                    hint: qsTr("Your favorite pens in a column at the side of the page.")
                    on: dialog.window; key: "penBarVisible"
                }
                Choice {
                    objectName: "penBarSide"
                    enabled: dialog.window.penBarVisible
                    label: qsTr("Pen bar side")
                    hint: qsTr("Put it on the side away from your writing hand, so your hand doesn't cover it.")
                    options: [qsTr("Left"), qsTr("Right")]
                    on: dialog.window; key: "penBarRight"
                    values: [false, true]
                }
                Heading {
                    visible: !dialog.mobile
                    text: qsTr("Drawing")
                    help: "graphics"
                }
                Toggle {
                    objectName: "softwareRendering"
                    visible: !dialog.mobile
                    label: qsTr("Draw without the graphics card")
                    hint: qsTr("Slower, but right where a graphics driver shows Ductus garbled. Takes effect when Ductus starts again.")
                    on: AppController; key: "softwareRendering"
                }
            }

            Section {
                Heading { text: qsTr("Library folder"); help: "library" }
                Described {
                    label: AppController.libraryDisplayPath
                    hint: qsTr("Your notebooks are ordinary folders and files here. Sync this folder with Nextcloud, Syncthing or similar to use it on several devices.")
                }
                Flow {
                    Layout.fillWidth: true
                    spacing: 6
                    RibbonButton {
                        objectName: "settingsChangeLibrary"
                        visible: AppController.canChooseLibrary
                        iconName: "folder-open"
                        text: qsTr("Choose another folder…")
                        onClicked: dialog.openFolderRequested()
                    }
                    RibbonButton {
                        objectName: "settingsShowLibrary"
                        visible: !dialog.mobile
                        iconName: "export"
                        text: qsTr("Show in file manager")
                        onClicked: AppController.showInFolder("")
                    }
                }
                // Android: inside the app the notes go with it when it is uninstalled.
                Described {
                    visible: AppController.notesInsideApp
                    label: qsTr("These notes are inside Ductus")
                    hint: qsTr("Uninstalling the app removes them, and backups and sync apps can't reach them. Documents/Ductus keeps them safe; Ductus needs access to your files for it.")
                }
                RibbonButton {
                    objectName: "settingsSharedStorage"
                    visible: AppController.notesInsideApp
                    iconName: "folder"
                    text: qsTr("Move them to Documents")
                    onClicked: AppController.useSharedStorage()
                }
                Heading { visible: defaultApps.visible; text: qsTr("PDFs"); help: "openPdfs" }
                Described {
                    visible: defaultApps.visible
                    label: qsTr("Open PDFs with Ductus")
                    hint: qsTr("Windows lets you choose Ductus for PDF files. Until then it is in their \u201cOpen with\u201d menu.")
                }
                RibbonButton {
                    id: defaultApps
                    objectName: "settingsDefaultApps"
                    visible: AppController.canChooseDefaultApp
                    iconName: "settings"
                    text: qsTr("Choose in Windows settings…")
                    onClicked: AppController.openDefaultApps()
                }
                Heading { text: qsTr("Saving"); help: "versions" }
                Choice {
                    objectName: "settingsAutosave"
                    label: qsTr("Save automatically")
                    hint: AppController.autosaveDelay > 0
                          ? qsTr("After you stop writing, and when you switch pages or quit.")
                          : dialog.mobile
                          ? qsTr("Only with Save, and when you switch pages or leave the app. The title shows * while changes aren't saved.")
                          : qsTr("Only with Ctrl+S, and when you switch pages or quit. The title shows * while changes aren't saved.")
                    options: [qsTr("1.5 s"), qsTr("10 s"), qsTr("1 min"), qsTr("Off")]
                    on: AppController; key: "autosaveDelay"
                    values: [1500, 10000, 60000, 0]
                }
                Described {
                    label: qsTr("Versions and trash")
                    hint: qsTr("Earlier versions of your pages and deleted items stay on this device, in Ductus' own data folder, so the library folder holds only your notes. Restore them with File › Versions and File › Trash.")
                }
                Flow {
                    Layout.fillWidth: true
                    spacing: 6
                    RibbonButton {
                        objectName: "settingsTrash"
                        iconName: "delete"
                        text: qsTr("Trash…")
                        onClicked: dialog.trashRequested()
                    }
                    RibbonButton {
                        objectName: "settingsShowData"
                        visible: !dialog.mobile
                        iconName: "folder-open"
                        text: qsTr("Show data folder")
                        onClicked: AppController.showLibraryData()
                    }
                }
            }

            Section {
                id: handwritingSection
                Heading { text: qsTr("Recognizer"); help: "handwriting" }
                Described {
                    label: qsTr("Turns handwriting into text or formulas.")
                    hint: qsTr("Select handwriting with the lasso and choose Text or Formula, or use Draw › Page to text.")
                }
                Choice {
                    objectName: "hwrProcessor"
                    label: qsTr("Processor use")
                    hint: qsTr("How much of the processor reading handwriting may take. Less keeps the device cool and quiet; more reads faster.")
                    options: values.map(n => qsTr("%1%").arg(n))
                    on: hwr; key: "processor"
                    values: [25, 50, 80, 100]
                }
                ColumnLayout {
                    id: langs
                    Layout.fillWidth: true
                    spacing: 6
                    readonly property var chosen: Models.chosenLanguages(hwr.lang).split(",")
                    readonly property string query: langSearch.text.trim().toLowerCase()
                    /// The languages on top: checking one leaves the list still under the finger.
                    property var listedFirst: []
                    function sortChosen() { listedFirst = chosen }
                    onQueryChanged: sortChosen()

                    function toggle(code) {
                        const next = chosen.includes(code) ? chosen.filter(c => c !== code) : chosen.concat([code])
                        if (next.length > 0)
                            hwr.lang = Models.languages.filter(l => next.includes(l.code)).map(l => l.code).join(",")
                    }

                    Described {
                        label: qsTr("Languages")
                        hint: qsTr("Check the languages you write in. Each line is read in all of them and the clearest reading is kept; fewer languages read faster.")
                    }
                    Label {
                        Layout.fillWidth: true
                        text: Models.languages.filter(l => langs.chosen.includes(l.code)).map(l => l.name).join(", ")
                        color: Theme.accent
                        font.pixelSize: 12
                        wrapMode: Text.WordWrap
                    }
                    AppTextField {
                        id: langSearch
                        objectName: "hwrLangSearch"
                        Layout.fillWidth: true
                        placeholderText: qsTr("Search languages")
                    }
                    Note {
                        objectName: "hwrLangNone"
                        Layout.fillWidth: true
                        visible: langList.count === 0
                        text: qsTr("Nothing found.")
                    }
                    AppListView {
                        id: langList
                        objectName: "hwrLangList"
                        Layout.fillWidth: true
                        Layout.preferredHeight: Math.min(contentHeight, 200)
                        FocusReveal { flick: langList }
                        // Chosen languages first; the search matches English and own names.
                        model: Models.languages
                            .filter(l => langs.query.length === 0 || l.name.toLowerCase().includes(langs.query)
                                         || l.code === langs.query)
                            .sort((a, b) => langs.listedFirst.includes(b.code) - langs.listedFirst.includes(a.code)
                                            || a.name.localeCompare(b.name))
                        delegate: AbstractButton {
                            id: langRow
                            required property var modelData
                            readonly property bool picked: langs.chosen.includes(modelData.code)
                            objectName: "hwrLang_" + modelData.code
                            width: ListView.view.width
                            height: 32
                            // One language at least stays.
                            enabled: !(picked && langs.chosen.length === 1)
                            focusPolicy: Qt.TabFocus
                            Keys.onReturnPressed: click()
                            Keys.onEnterPressed: click()
                            Accessible.role: Accessible.CheckBox
                            Accessible.name: modelData.name
                            Accessible.checkable: true
                            Accessible.checked: picked
                            FocusRing {}
                            onClicked: langs.toggle(modelData.code)
                            contentItem: RowLayout {
                                spacing: 10
                                Rectangle {
                                    Layout.leftMargin: 6
                                    implicitWidth: 16
                                    implicitHeight: 16
                                    radius: 4
                                    color: langRow.picked ? Theme.accent : "transparent"
                                    border.width: 1
                                    border.color: langRow.picked ? Theme.accent : Theme.separator
                                    opacity: langRow.enabled ? 1 : 0.6
                                    Label {
                                        anchors.centerIn: parent
                                        visible: langRow.picked
                                        text: "✓"
                                        color: Theme.accentText
                                        font.pixelSize: 11
                                    }
                                }
                                Label {
                                    Layout.fillWidth: true
                                    text: langRow.modelData.name
                                    color: Theme.text
                                    font.pixelSize: 13
                                    elide: Text.ElideRight
                                }
                            }
                            background: Rectangle {
                                radius: Theme.radius
                                color: langRow.hovered ? Theme.hover : "transparent"
                            }
                        }
                    }
                }
                Item {
                    id: modelsAnchor
                    Layout.fillWidth: true
                }
                Repeater {
                    model: Models.entries
                    delegate: RowLayout {
                        id: modelRow
                        required property var modelData
                        readonly property bool loading: Models.busy === modelData.id
                        // The readers for the chosen languages, formulas, and whatever is already here.
                        visible: modelData.id === "math" || modelData.installed
                                 || Models.textModels(langs.chosen.join(",")).includes(modelData.id)
                        Layout.fillWidth: true
                        spacing: 12
                        Described {
                            label: modelRow.modelData.title
                            hint: Math.round(modelRow.modelData.size / 1e6) + " MB"
                                  + (modelRow.modelData.installed ? " · " + qsTr("installed") : "")
                        }
                        // The bar below has Cancel while it downloads.
                        RibbonButton {
                            objectName: "model_" + modelRow.modelData.id
                            visible: !modelRow.loading
                            text: modelRow.modelData.installed ? qsTr("Remove") : qsTr("Download")
                            enabled: Models.busy === ""
                            onClicked: modelRow.modelData.installed ? removeModelDialog.ask(modelRow.modelData)
                                : Models.download(modelRow.modelData.id)
                        }
                    }
                }
                TransferProgress {
                    objectName: "modelProgress"
                    visible: Models.busy !== ""
                    Layout.fillWidth: true
                    label: {
                        const model = Models.entries.find(e => e.id === Models.busy)
                        return qsTr("Downloading “%1”…").arg(model ? model.title : Models.busy)
                    }
                    value: Models.progress
                    onCancelled: Models.cancel()
                }
                Label {
                    visible: Models.error.length > 0
                    Layout.fillWidth: true
                    text: Models.error
                    color: Theme.danger
                    font.pixelSize: 12
                    wrapMode: Text.WordWrap
                }

                Heading { text: qsTr("Search"); help: "handwritingSearch" }
                Toggle {
                    objectName: "hwrSearch"
                    label: qsTr("Read handwriting and scanned pages for search")
                    hint: qsTr("After a page is saved, the recognizer above reads its new lines of writing, so search finds them. The text is kept with the page and only read again when the ink changes. PDF pages without text, such as scans, are read while you are not writing.")
                    on: hwr; key: "search"
                }
                RowLayout {
                    visible: hwr.search
                    spacing: 12
                    RibbonButton {
                        objectName: "hwrNow"
                        iconName: "pen"
                        text: qsTr("Read this page now")
                        onClicked: AppController.recognizeNow()
                    }
                    Note {
                        Layout.fillWidth: true
                        text: AppController.recognitionStatus
                    }
                }
            }

            Section {
                Heading { text: qsTr("Ductus") }
                Described {
                    objectName: "aboutVersion"
                    label: qsTr("Version %1").arg(Qt.application.version)
                    hint: qsTr("Handwritten notebooks · GPL-3.0-or-later")
                }
                Heading { text: qsTr("Updates"); help: "updates" }
                Described {
                    objectName: "updateInfo"
                    label: Updater.channel === "none" ? qsTr("Development build: no updates")
                         : Updater.status.length > 0 ? Updater.status
                         : qsTr("Not checked yet")
                    hint: ({ flatpak: qsTr("Installed with Flatpak: updates come from the Ductus repository."),
                             installer: qsTr("Updates download and install themselves after you agree."),
                             android: qsTr("Updates download after you agree; Android asks before installing them."),
                             manual: qsTr("New versions are on the download page."),
                             none: "" })[Updater.channel]
                }
                TransferProgress {
                    objectName: "settingsUpdateProgress"
                    visible: Updater.downloading
                    Layout.fillWidth: true
                    value: Updater.progress
                    onCancelled: Updater.cancel()
                }
                Flow {
                    visible: Updater.channel !== "none"
                    Layout.fillWidth: true
                    spacing: 6
                    RibbonButton {
                        objectName: "settingsCheckUpdates"
                        iconName: "update"
                        text: qsTr("Check now")
                        enabled: !Updater.busy
                        onClicked: Updater.check()
                    }
                    RibbonButton {
                        objectName: "settingsInstallUpdate"
                        visible: Updater.available
                        text: qsTr("Update to %1…").arg(Updater.latestVersion)
                        onClicked: dialog.updateRequested()
                    }
                }
                Toggle {
                    objectName: "settingsAutoUpdate"
                    visible: Updater.channel !== "none"
                    label: qsTr("Look for updates automatically")
                    hint: qsTr("When Ductus starts and once a day, offering each new version once. Asks GitHub for the newest release; nothing else is sent.")
                    on: Updater; key: "autoCheck"
                }
            }
        }
    }
}

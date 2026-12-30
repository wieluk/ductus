import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

Item {
    id: maths

    required property InkCanvas canvas
    /// Room taken by the pen bar at the sides, which the editor keeps clear of.
    property real leftInset: 8
    property real rightInset: 8
    /// "latex" or "typst"; the last choice is kept for the next formula.
    property string syntax: "latex"
    property bool editing: false
    property string problem: ""
    property string category: "favorites"
    /// As JSON in the settings: [{ label, latex, typst }, …].
    property string favoritesJson: ""

    readonly property var favorites: {
        try {
            const list = JSON.parse(favoritesJson)
            if (Array.isArray(list))
                return list
        } catch (e) {}
        // Until the user picks their own: a starter set from the catalog.
        const all = MathSnippets.categories.reduce((items, c) => items.concat(c.items), [])
        return MathSnippets.defaultFavorites.map(l => all.find(i => i.label === l)).filter(i => i)
    }
    readonly property var shown: category === "favorites" ? favorites
        : MathSnippets.categories.find(c => c.name === category)?.items ?? []

    /// The categories as shown; the settings keep the English name.
    readonly property var names: ({ "Structures": qsTr("Structures"), "Calculus": qsTr("Calculus"), "Greek": qsTr("Greek"),
                                    "Operators": qsTr("Operators"), "Arrows": qsTr("Arrows"),
                                    "Sets & logic": qsTr("Sets & logic"), "Functions": qsTr("Functions") })

    function same(a, b) { return a.label === b.label && a.latex === b.latex && a.typst === b.typst }
    function isFavorite(item) { return favorites.some(f => same(f, item)) }

    function toggleFavorite(item) {
        favoritesJson = JSON.stringify(isFavorite(item)
            ? favorites.filter(f => !same(f, item))
            : favorites.concat({ label: item.label, latex: item.latex || "", typst: item.typst || "" }))
    }

    function saveFormula() {
        const source = sourceField.text.trim()
        if (source.length === 0)
            return
        const item = { label: source.length > 14 ? source.slice(0, 13) + "…" : source,
                       latex: syntax === "latex" ? source : "",
                       typst: syntax === "typst" ? source : "" }
        if (!isFavorite(item))
            toggleFavorite(item)
        category = "favorites"
    }

    function open(source, syntaxName) {
        maths.syntax = syntaxName
        sourceField.text = source
        maths.problem = ""
        maths.editing = true
        sourceField.forceActiveFocus()
        sourceField.cursorPosition = sourceField.length
    }

    function commit() {
        if (!editing)
            return
        // The word a phone keyboard (or an input method) is still composing belongs to the formula.
        if (sourceField.activeFocus)
            Qt.inputMethod.commit()
        finish()
        canvas.commitMath()
    }

    // Enter and Done wait for a formula that lays out; leaving another way keeps it, drawn as source.
    function done() {
        if (problem.length === 0)
            commit()
    }

    function cancel() {
        if (!editing)
            return
        finish()
        canvas.cancelMath()
    }

    // The hidden field must not keep the keyboard, or Ctrl+Z undoes its text.
    function finish() {
        editing = false
        if (sourceField.activeFocus)
            canvas.forceActiveFocus()
    }

    function update() {
        if (editing)
            problem = canvas.setMathDraft(sourceField.text, syntax)
    }

    function insert(snippet) {
        const text = syntax === "latex" ? snippet.latex : snippet.typst
        if (!text)
            return
        const at = sourceField.cursorPosition
        sourceField.insert(at, text)
        // Into the first empty slot, else after the inserted text.
        const slot = text.search(/\{\}|\(\)|, \)/)
        sourceField.cursorPosition = at + (slot >= 0 ? slot + (text[slot] === "," ? 2 : 1) : text.length)
        sourceField.forceActiveFocus()
    }

    // The window got smaller, or a tablet's keyboard came up.
    function keepShown() {
        if (editing)
            canvas.reveal(canvas.mathDraftRect)
    }
    onWidthChanged: Qt.callLater(keepShown)
    onHeightChanged: Qt.callLater(keepShown)

    Connections {
        target: maths.canvas
        function onMathRequested(position, id) {
            maths.commit()
            if (id > 0) {
                const found = maths.canvas.editMath(id)
                if (found.length === 2)
                    maths.open(found[0], found[1])
            } else {
                maths.canvas.beginMath(position, maths.syntax)
                maths.open("", maths.syntax)
            }
        }
        function onToolChanged() {
            if (maths.canvas.tool !== InkCanvas.Math)
                maths.commit()
        }
        function onTextCommitRequested() { maths.commit() }
        function onTextDraftRequested() { maths.commit() }
    }

    AppDialog {
        id: resetDialog
        objectName: "mathResetDialog"
        parent: Overlay.overlay
        title: qsTr("Reset the math favorites?")
        message: qsTr("Your own favorites and saved formulas are removed, and the starter set comes back.")
        acceptText: qsTr("Reset")
        destructive: true
        acceptButton.objectName: "mathResetConfirm"
        onAccepted: maths.favoritesJson = ""
        // Typing continues in the formula afterwards.
        onClosed: if (maths.editing) sourceField.forceActiveFocus()
    }

    PopupFrame {
        id: panel
        objectName: "mathEditor"
        readonly property rect target: maths.canvas.mathDraftRect
        visible: maths.editing
        width: Math.min(460, maths.width - maths.leftInset - maths.rightInset)
        // In a low window the presets give way; the formula, what is wrong with it and Done stay.
        height: Math.min(column.implicitHeight + 20, maths.height - 16)
        x: Math.max(maths.leftInset, Math.min(target.x, maths.width - width - maths.rightInset))
        readonly property real below: target.y + target.height + 12
        y: below + height <= maths.height - 8 ? below
           : target.y - height - 12 >= 8 ? target.y - height - 12 : maths.height - height - 8

        ColumnLayout {
            id: column
            anchors.fill: parent
            anchors.margins: 10
            spacing: 8

            RowLayout {
                spacing: 2
                Repeater {
                    model: [{ key: "latex", label: "LaTeX" }, { key: "typst", label: "Typst" }]
                    delegate: RibbonButton {
                        required property var modelData
                        objectName: "mathSyntax_" + modelData.key
                        text: modelData.label
                        choice: true
                        checked: maths.syntax === modelData.key
                        onClicked: {
                            maths.syntax = modelData.key
                            maths.update()
                        }
                    }
                }
                Label {
                    Layout.fillWidth: true
                    Layout.leftMargin: 8
                    horizontalAlignment: Text.AlignRight
                    elide: Text.ElideRight
                    text: qsTr("Enter: done · Shift+Enter: new line")
                    color: Theme.textMuted
                    font.pixelSize: 11
                }
                HelpButton { topic: "formulas" }
            }

            Flickable {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredHeight: presets.implicitHeight
                Layout.minimumHeight: 0
                // A sliver is no use.
                opacity: height < 24 ? 0 : 1
                enabled: opacity > 0
                contentHeight: presets.implicitHeight
                interactive: contentHeight > height
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                flickableDirection: Flickable.VerticalFlick
                ScrollBar.vertical: AppScrollBar {}

                ColumnLayout {
                    id: presets
                    width: parent.width
                    spacing: 8

                    Flow {
                        Layout.fillWidth: true
                        spacing: 2
                        Repeater {
                            model: [{ key: "favorites", label: "★ " + qsTr("Favorites") }].concat(
                                MathSnippets.categories.map(c => ({ key: c.name, label: maths.names[c.name] ?? c.name })))
                            delegate: AbstractButton {
                                id: chip
                                required property var modelData
                                required property int index
                                readonly property bool active: maths.category === modelData.key
                                objectName: "mathCategory" + index
                                text: modelData.label
                                implicitHeight: 24
                                implicitWidth: chipLabel.implicitWidth + 16
                                focusPolicy: Qt.NoFocus
                                onClicked: maths.category = modelData.key
                                contentItem: Label {
                                    id: chipLabel
                                    text: chip.modelData.label
                                    horizontalAlignment: Text.AlignHCenter
                                    verticalAlignment: Text.AlignVCenter
                                    font.pixelSize: 11
                                    font.weight: Font.DemiBold
                                    color: chip.active ? Theme.accent : Theme.textMuted
                                }
                                background: Rectangle {
                                    radius: 12
                                    color: chip.active ? Theme.checked : (chip.hovered ? Theme.hover : "transparent")
                                }
                            }
                        }
                    }

                    Flow {
                        Layout.fillWidth: true
                        Layout.maximumHeight: 140
                        clip: true
                        spacing: 2
                        Repeater {
                            model: maths.shown
                            delegate: RibbonButton {
                                id: snippet
                                required property var modelData
                                required property int index
                                readonly property string code: maths.syntax === "latex" ? modelData.latex
                                                                                         : modelData.typst
                                objectName: "mathSnippet" + index
                                text: modelData.label
                                implicitWidth: Math.max(38, implicitContentWidth + 12)
                                implicitHeight: 30
                                enabled: code.length > 0
                                tip: code + (maths.isFavorite(modelData) ? "  ★" : "")
                                     + "\n" + qsTr("Right-click or hold: favorite")
                                onClicked: maths.insert(modelData)
                                TapHandler {
                                    acceptedButtons: Qt.RightButton
                                    onTapped: maths.toggleFavorite(snippet.modelData)
                                }
                                TapHandler {
                                    acceptedDevices: PointerDevice.TouchScreen | PointerDevice.Mouse | PointerDevice.TouchPad
                                    onLongPressed: maths.toggleFavorite(snippet.modelData)
                                }
                            }
                        }
                        Note {
                            visible: maths.shown.length === 0
                            text: qsTr("No favorites yet: right-click a preset, or save the formula you typed.")
                        }
                    }

                    RowLayout {
                        visible: maths.category === "favorites" && maths.favoritesJson.length > 0
                        Layout.fillWidth: true
                        Item { Layout.fillWidth: true }
                        AbstractButton {
                            id: resetLink
                            objectName: "mathResetFavorites"
                            text: qsTr("Reset favorites…")
                            focusPolicy: Qt.NoFocus
                            onClicked: resetDialog.open()
                            contentItem: Label {
                                text: resetLink.text
                                color: resetLink.hovered ? Theme.accent : Theme.textMuted
                                font.pixelSize: 11
                                font.underline: resetLink.hovered
                            }
                            background: null
                        }
                    }
                }
            }

            Rectangle {
                Layout.fillWidth: true
                Layout.preferredHeight: Math.max(36, Math.min(sourceField.implicitHeight + 12, maths.height * 0.35))
                radius: 6
                color: Theme.field
                border.width: 1
                border.color: sourceField.activeFocus ? Theme.accent : Theme.separator

                Flickable {
                    id: sourceScroller
                    anchors.fill: parent
                    anchors.margins: 6
                    contentHeight: sourceField.implicitHeight
                    interactive: contentHeight > height
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds
                    function follow() {
                        const r = sourceField.cursorRectangle
                        contentY = Math.max(0, Math.max(r.y + r.height - height, Math.min(contentY, r.y)))
                    }
                    onHeightChanged: follow()

                    TextEdit {
                        id: sourceField
                        objectName: "mathSource"
                        Accessible.name: qsTr("Formula")
                        Accessible.description: maths.problem
                        width: sourceScroller.width
                        height: Math.max(implicitHeight, sourceScroller.height)
                        onCursorRectangleChanged: sourceScroller.follow()
                        wrapMode: TextEdit.Wrap
                        font.family: "monospace"
                        font.pixelSize: 14
                        color: Theme.text
                        selectByMouse: true
                        onTextChanged: maths.update()
                        Keys.onReturnPressed: (event) => {
                            if (event.modifiers & Qt.ShiftModifier)
                                event.accepted = false
                            else
                                maths.done()
                        }
                        Keys.onEnterPressed: maths.done()
                        // Tab jumps into the next empty {} or () left by a quick insert.
                        Keys.onTabPressed: {
                            const rest = sourceField.text.slice(sourceField.cursorPosition)
                            const next = rest.search(/\{\}|\(\)/)
                            sourceField.cursorPosition = next >= 0
                                ? sourceField.cursorPosition + next + 1
                                : sourceField.length
                        }
                        Keys.onEscapePressed: maths.cancel()

                        Label {
                            visible: sourceField.length === 0
                            text: maths.syntax === "latex" ? "\\frac{a}{b} + \\sqrt{x^2 + 1}"
                                                           : "a/b + sqrt(x^2 + 1)"
                            color: Theme.textDisabled
                            font: sourceField.font
                        }
                    }
                }
            }

            Label {
                objectName: "mathProblem"
                Layout.fillWidth: true
                visible: maths.problem.length > 0
                text: maths.problem
                color: Theme.danger
                font.pixelSize: 12
                wrapMode: Text.WordWrap
            }

            RowLayout {
                Layout.fillWidth: true
                RibbonButton {
                    objectName: "mathSaveFavorite"
                    text: panel.width < 400 ? "☆" : "☆ " + qsTr("Save as favorite")
                    Accessible.name: qsTr("Save as favorite")
                    tip: qsTr("Keep this formula under ★ Favorites")
                    enabled: sourceField.length > 0
                    onClicked: maths.saveFormula()
                }
                Item { Layout.fillWidth: true }
                RibbonButton {
                    objectName: "mathCancel"
                    text: qsTr("Cancel")
                    onClicked: maths.cancel()
                }
                RibbonButton {
                    objectName: "mathDone"
                    text: qsTr("Done")
                    checked: true
                    enabled: maths.problem.length === 0
                    onClicked: maths.done()
                }
            }
        }
    }
}

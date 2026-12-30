import QtQuick
import QtQuick.Controls
import Ductus

Dialog {
    id: dialog

    property string message
    property string acceptText: qsTr("OK")
    property string rejectText: qsTr("Cancel")
    property bool destructive: false
    /// The Help topic its button opens; no button when empty.
    property string help: ""
    /// A third choice, left of the others; none when empty.
    property string extraText: ""
    signal extraChosen()
    property alias acceptButton: acceptButton
    /// What Enter presses while no field has the keyboard. None in a dialog that opens by itself,
    /// which would take a key meant for the page.
    property Item enterButton: destructive || extraText.length > 0 ? rejectButton : acceptButton

    /// Between the title and the buttons; scrolls where the window is too low for all of it.
    property Item body: Note {
        text: dialog.message
        textFormat: Text.PlainText
        font.pixelSize: 13
    }

    anchors.centerIn: parent
    modal: true
    padding: 20
    topPadding: 8
    bottomPadding: 8
    property real preferredWidth: 440
    // Set by hand: bindings to the window's size loop through the implicit height.
    width: preferredWidth
    property real roomHeight: 10000
    function fit() {
        const room = Overlay.overlay
        if (!room || room.width <= 0)
            return
        width = Math.min(preferredWidth, room.width - 24)
        roomHeight = room.height - 16
    }
    height: Math.min(implicitHeight, roomHeight)
    onAboutToShow: fit()
    onOpened: {
        if (enterButton && !(contentItem.Window.activeFocusItem instanceof TextInput))
            enterButton.forceActiveFocus(Qt.PopupFocusReason)
    }
    // A window is resized and a tablet turned while it is open.
    Connections {
        target: dialog.visible ? dialog.parent : null
        function onWidthChanged() { dialog.fit() }
        function onHeightChanged() { dialog.fit() }
    }

    Overlay.modal: Rectangle { color: Theme.scrim }

    background: PopupFrame { radius: 12 }

    // The title wraps too, so it gets the same explicit width treatment.
    header: Label {
        width: dialog.width
        text: dialog.title
        // Titles and messages quote file names, which must never be read as markup.
        textFormat: Text.PlainText
        visible: text.length > 0
        padding: 20
        bottomPadding: 0
        rightPadding: dialog.help.length > 0 ? 54 : 20
        wrapMode: Text.WordWrap
        color: Theme.text
        font.pixelSize: 16
        font.weight: Font.DemiBold
        HelpButton {
            id: helpButton
            anchors.right: parent.right
            anchors.rightMargin: 12
            y: 12
            visible: dialog.help.length > 0
            topic: dialog.help
        }
    }

    // Width from the dialog, not the content item, to avoid a binding loop.
    readonly property real bodyWidth: width - leftPadding - rightPadding
    contentItem: Flickable {
        id: flick
        implicitHeight: dialog.body.implicitHeight
        contentHeight: dialog.body.implicitHeight
        readonly property bool scrolls: contentHeight > height + 1
        interactive: scrolls
        clip: scrolls
        boundsBehavior: Flickable.StopAtBounds
        flickableDirection: Flickable.VerticalFlick
        // In the margin, so the content keeps its width.
        ScrollBar.vertical: AppScrollBar {
            parent: dialog.contentItem.parent
            x: dialog.width - width - 3
            y: flick.y
            height: flick.height
        }
        FocusReveal { flick: flick }
    }
    Binding { target: dialog.body; property: "parent"; value: flick.contentItem }
    Binding { target: dialog.body; property: "width"; value: dialog.bodyWidth }

    component DialogButton: Button {
        id: button
        property color fill: "transparent"
        property color ink: Theme.text
        implicitHeight: 36
        leftPadding: 18
        rightPadding: 18
        // With Tab only: clicking a disabled or failing one leaves the field its keys.
        focusPolicy: Qt.TabFocus
        Keys.onReturnPressed: click()
        Keys.onEnterPressed: click()
        font.pixelSize: 13
        font.weight: Font.DemiBold
        // Disabled until the dialog can do it, e.g. while a name can't be used.
        opacity: enabled ? 1 : 0.45
        contentItem: Label {
            text: button.text
            font: button.font
            color: button.ink
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }
        background: Rectangle {
            radius: 8
            color: button.fill
            opacity: button.down ? 0.8 : 1
            border.width: button.fill === "transparent" ? 1 : 0
            border.color: Theme.separator
        }
        FocusRing {
            anchors.margins: -3
            radius: 11
        }
    }

    // Side by side, the extra one left; below each other where they don't fit, the extra one last.
    footer: Item {
        id: foot
        readonly property var shown: [rejectButton, acceptButton, extraButton].filter(b => b.visible)
        readonly property real needed: shown.reduce((sum, b) => sum + b.implicitWidth + 8, 32)
        readonly property bool stacked: needed > dialog.width
        readonly property real margin: dialog.roomHeight < 400 ? 10 : 20
        implicitHeight: stacked ? 2 * margin + shown.length * 44 - 8 : 2 * margin + 36

        component Placed: DialogButton {
            /// Its place in the stack.
            property int step: 0
            width: foot.stacked ? foot.width - 40 : implicitWidth
            y: foot.margin + (foot.stacked ? 44 * step : 0)
        }
        // In the order Tab goes through them.
        Placed {
            id: extraButton
            objectName: "dialogExtra"
            x: 20
            step: foot.shown.length - 1
            visible: dialog.extraText.length > 0
            text: dialog.extraText
            ink: Theme.danger
            onClicked: {
                dialog.close()
                dialog.extraChosen()
            }
        }
        Placed {
            id: rejectButton
            objectName: "dialogReject"
            x: foot.stacked ? 20 : (acceptButton.visible ? acceptButton.x - 8 : foot.width - 20) - width
            step: acceptButton.visible ? 1 : 0
            visible: dialog.rejectText.length > 0
            text: dialog.rejectText
            onClicked: dialog.reject()
        }
        Placed {
            id: acceptButton
            x: foot.stacked ? 20 : foot.width - 20 - width
            text: dialog.acceptText
            fill: dialog.destructive ? Theme.danger : Theme.accent
            ink: Theme.accentText
            onClicked: dialog.accept()
        }
    }
}

import QtQuick
import QtQuick.Controls
import Ductus

// A popup, so that its button also works above a dialog, which keeps every other press to itself.
Popup {
    id: toast

    /// `actionText` and `action` add a button, such as Undo, that stays a little longer.
    function show(message, isError, actionText, action) {
        label.text = message
        error = isError
        button.text = actionText || ""
        toast.action = action || null
        open()
        hideTimer.restart()
        box.Accessible.announce(message, isError ? Accessible.Assertive : Accessible.Polite)
    }

    function hide() {
        hideTimer.stop()
        action = null
        close()
    }

    /// Its action no longer fits what is open.
    function expire(action) {
        if (action && toast.action === action)
            hide()
    }

    /// The width it is centred in.
    property real room: 0
    property bool error: false
    property var action: null

    width: Math.min(row.implicitWidth + 32, room - 48)
    height: row.implicitHeight + 18
    padding: 0
    // Over every dialog and menu, taking nothing but the presses on it.
    z: 1000
    closePolicy: Popup.NoAutoClose
    enter: Transition { NumberAnimation { property: "opacity"; from: 0; to: 1; duration: 180 } }
    exit: Transition { NumberAnimation { property: "opacity"; to: 0; duration: 180 } }
    background: Rectangle {
        radius: 8
        color: toast.error ? Theme.danger : Theme.toast
    }

    contentItem: Item {
        id: box
        objectName: "toast"
        Accessible.role: Accessible.AlertMessage
        Accessible.name: label.text

        Row {
            id: row
            anchors.centerIn: parent
            spacing: 14
            Label {
                id: label
                objectName: "toastLabel"
                // Errors quote file names and servers' answers.
                textFormat: Text.PlainText
                anchors.verticalCenter: parent.verticalCenter
                width: Math.min(implicitWidth, toast.room - 80 - (button.visible ? button.width + row.spacing : 0))
                wrapMode: Text.WordWrap
                horizontalAlignment: Text.AlignHCenter
                color: toast.error ? "#ffffff" : Theme.toastText
                font.pixelSize: 13
            }
            AbstractButton {
                id: button
                objectName: "toastAction"
                anchors.verticalCenter: parent.verticalCenter
                visible: text.length > 0
                implicitWidth: actionLabel.implicitWidth + 16
                implicitHeight: actionLabel.implicitHeight + 8
                focusPolicy: Qt.NoFocus
                onClicked: {
                    const action = toast.action
                    toast.action = null
                    toast.close()
                    if (action)
                        action()
                }
                contentItem: Label {
                    id: actionLabel
                    text: button.text
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    color: toast.error ? "#ffffff" : Theme.toastAction
                    font.pixelSize: 13
                    font.weight: Font.DemiBold
                }
                background: Rectangle {
                    radius: 4
                    color: button.hovered ? Qt.rgba(1, 1, 1, 0.12) : "transparent"
                }
            }
        }
    }

    Timer {
        id: hideTimer
        interval: toast.action ? 8000 : toast.error ? 6000 : 3500
        onTriggered: toast.close()
    }
}

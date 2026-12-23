import QtQuick
import QtQuick.Controls
import Ductus

TipButton {
    id: control

    property string iconName
    property bool onTitleBar: false
    /// One of several: pressing the chosen one leaves it chosen.
    property bool choice: false

    implicitWidth: Math.max(Theme.buttonSize, implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Theme.buttonSize
    padding: 6
    checkable: choice
    onToggled: if (choice && !checked) toggle()
    display: text.length > 0 ? AbstractButton.TextBesideIcon : AbstractButton.IconOnly

    icon.source: iconName.length > 0 ? Qt.resolvedUrl("icons/" + iconName + ".svg") : ""
    icon.width: 20
    icon.height: 20
    icon.color: !enabled ? (onTitleBar ? Theme.titleTextMuted : Theme.textDisabled)
                         : (onTitleBar ? Theme.titleText : Theme.text)

    font.pixelSize: 13
    palette.buttonText: icon.color

    background: Rectangle {
        radius: Theme.radius
        color: {
            if (control.onTitleBar)
                return control.down || control.hovered ? Theme.titleHover : "transparent"
            if (control.checked)
                return control.enabled ? Theme.checked : Theme.hover
            return control.down || control.hovered ? Theme.hover : "transparent"
        }
        border.width: control.checked && !control.onTitleBar ? 1 : 0
        border.color: control.enabled ? Theme.accent : Theme.separator
    }
}

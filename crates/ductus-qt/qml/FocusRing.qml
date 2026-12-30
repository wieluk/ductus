import QtQuick
import Ductus

// Around the control it lies in while the keyboard is on it.
Rectangle {
    anchors.fill: parent
    z: 1
    visible: parent.visualFocus
    radius: Theme.radius
    color: "transparent"
    border.width: 2
    // The light title bar is the accent colour itself.
    border.color: parent.onTitleBar ? Theme.titleText : Theme.accent
}

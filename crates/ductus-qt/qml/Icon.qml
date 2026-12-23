import QtQuick
import QtQuick.Controls.impl
import Ductus

// One of the app's icons in a theme color.
IconImage {
    property string icon
    property int size: 16

    source: icon.length > 0 ? Qt.resolvedUrl("icons/" + icon + ".svg") : ""
    sourceSize: Qt.size(size, size)
    color: Theme.textMuted
}

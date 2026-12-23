import QtQuick
import QtQuick.Controls

// A button with a tip. Once pressed it hides until the pointer leaves, so it doesn't cover a menu it opened.
ToolButton {
    property string tip
    /// Keeps the tip away for now.
    property bool quiet: false
    property bool tipDismissed: false

    padding: 0
    focusPolicy: Qt.NoFocus
    onPressed: tipDismissed = true
    onHoveredChanged: if (!hovered) tipDismissed = false
    // Screen readers name icon-only buttons by their tip.
    Accessible.name: text.length > 0 ? text : tip
    ToolTip.visible: hovered && tip.length > 0 && !tipDismissed && !quiet
    ToolTip.delay: 600
    ToolTip.text: tip
}

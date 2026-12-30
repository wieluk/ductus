import QtQuick

// In a Flickable or list: Tab reaches what is scrolled away, and a field is typed in where it shows.
Item {
    id: reveal

    required property Flickable flick
    readonly property Item focused: Window.activeFocusItem

    function show() {
        if (!focused || !flick.visible || flick.contentHeight <= flick.height + 1)
            return
        let top = focused.mapToItem(flick.contentItem, 0, 0).y
        let size = focused.height
        for (let item = focused; item !== flick.contentItem; item = item.parent) {
            if (!item)
                return
            // A list inside brings its row into its own view.
            if (item !== focused && item instanceof Flickable) {
                const edge = item.mapToItem(flick.contentItem, 0, 0).y
                size = Math.min(size, item.height)
                top = Math.max(edge, Math.min(top, edge + item.height - size))
            }
        }
        const least = flick.originY
        const most = least + flick.contentHeight - flick.height
        const start = top - 8
        const end = top + size + 8 - flick.height
        flick.contentY = Math.max(least, Math.min(most, Math.min(start, Math.max(end, flick.contentY))))
    }

    // A button moving away from under the mouse would miss its click.
    onFocusedChanged: if (focused && (focused.focusReason !== Qt.MouseFocusReason || focused instanceof TextInput)) show()
    Connections {
        target: reveal.flick
        function onWidthChanged() { Qt.callLater(reveal.show) }
        function onHeightChanged() { Qt.callLater(reveal.show) }
    }
}

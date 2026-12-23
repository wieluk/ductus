import QtQuick
import QtQuick.Controls
import Ductus

// Around a row that scrolls sideways: arrows beside it show there is more, and scroll to it.
// The mouse wheel scrolls it sideways too. The row fills this item, less `endSpace` at both ends.
Item {
    id: arrows

    required property Flickable target
    /// The width of everything in the row.
    required property real needed
    property bool onTitleBar: false

    readonly property bool more: needed > width + 1
    readonly property real endSpace: more ? 24 : 0

    function scrollBy(delta) {
        const end = Math.max(0, target.contentWidth - target.width)
        slide.to = Math.max(0, Math.min(end, target.contentX + delta))
        slide.restart()
    }

    /// Scrolls just far enough that the item shows whole.
    function reveal(item) {
        const x = item.mapToItem(target.contentItem, 0, 0).x
        if (x < target.contentX)
            scrollBy(x - target.contentX)
        else if (x + item.width > target.contentX + target.width)
            scrollBy(x + item.width - target.contentX - target.width)
    }

    NumberAnimation {
        id: slide
        target: arrows.target
        property: "contentX"
        duration: 160
        easing.type: Easing.OutCubic
    }

    WheelHandler {
        target: null
        parent: arrows.target
        enabled: arrows.more
        acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
        onWheel: (event) => {
            const delta = Math.abs(event.angleDelta.x) > Math.abs(event.angleDelta.y) ? event.angleDelta.x
                                                                                      : event.angleDelta.y
            arrows.scrollBy(-delta)
        }
    }

    component End: RibbonButton {
        property bool atEnd: false
        objectName: atEnd ? "scrollRight" : "scrollLeft"
        visible: arrows.more && (atEnd ? arrows.target.contentX < arrows.target.contentWidth - arrows.target.width - 1
                                       : arrows.target.contentX > 1)
        anchors.verticalCenter: parent.verticalCenter
        x: atEnd ? arrows.width - width : 0
        implicitWidth: arrows.endSpace - 2
        implicitHeight: Math.min(36, arrows.height)
        padding: 0
        iconName: "chevron"
        onTitleBar: arrows.onTitleBar
        icon.width: 14
        icon.height: 14
        rotation: atEnd ? 0 : 180
        tip: atEnd ? qsTr("More") : qsTr("Back")
        onClicked: arrows.scrollBy((atEnd ? 1 : -1) * arrows.width * 0.7)
    }

    End {}
    End { atEnd: true }
}

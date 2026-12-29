import QtQuick
import QtQuick.Controls
import Ductus

// A straightedge over the page: a stroke begun at either edge follows it. It stays put while the
// page scrolls. Drag it to move it; two fingers, its knob or the wheel turn it.
Item {
    id: ruler

    required property InkCanvas canvas
    /// Degrees, clockwise.
    property real angle: 0
    property point center: Qt.point(width / 2, height / 2)
    property bool placed: false
    readonly property real thickness: 78
    readonly property real length: Math.max(260, Math.min(720, width * 0.8))
    /// This close to an edge the pen draws instead of moving the ruler.
    readonly property real edge: 14

    visible: canvas.rulerVisible && canvas.enabled

    function sync() {
        canvas.setRuler(center, angle, visible ? length : 0, thickness)
    }

    /// Settles on multiples of 15°.
    function turnTo(degrees) {
        const near = Math.round(degrees / 15) * 15
        angle = Math.abs(degrees - near) < 2 ? near : degrees
    }

    function place(p) {
        center = Qt.point(Math.max(0, Math.min(width, p.x)), Math.max(0, Math.min(height, p.y)))
    }

    onVisibleChanged: {
        if (visible && !placed) {
            placed = true
            place(Qt.point(width / 2, height / 2))
        }
        sync()
    }
    onCenterChanged: sync()
    onAngleChanged: sync()
    onLengthChanged: if (placed) place(center)
    onHeightChanged: if (placed) place(center)
    Component.onCompleted: sync()

    Item {
        id: body
        objectName: "ruler"
        width: ruler.length
        height: ruler.thickness
        x: ruler.center.x - width / 2
        y: ruler.center.y - height / 2
        rotation: ruler.angle

        Rectangle {
            anchors.fill: parent
            radius: 3
            color: Theme.dark ? "#c8d9d6e6" : "#d8f2f0fa"
            border.width: 1
            border.color: "#807a90"
        }

        // Millimetres of the page along both edges, or fractions of an inch where those are usual.
        Canvas {
            id: marks
            anchors.fill: parent
            readonly property bool inches: Qt.locale().measurementSystem === Locale.ImperialUSSystem
            /// The smallest mark: a millimetre or a sixteenth of an inch.
            readonly property real unit: ruler.canvas.zoom * 96 / (inches ? 16 : 25.4)
            onUnitChanged: requestPaint()
            onWidthChanged: requestPaint()
            onPaint: {
                const c = getContext("2d")
                c.reset()
                c.strokeStyle = "#4a4658"
                c.fillStyle = "#4a4658"
                c.font = "10px sans-serif"
                c.textAlign = "center"
                // Zoomed out, only the marks that keep some room between them.
                const step = (inches ? [1, 2, 4, 8, 16, 32, 64, 160] : [1, 5, 10, 50, 100]).find(s => s * unit >= 4) || 500
                const label = (inches ? [16, 32, 80, 160] : [10, 50, 100, 500]).find(s => s * unit >= 24) || (inches ? 320 : 1000)
                const whole = inches ? 16 : 10
                const half = whole / 2
                c.beginPath()
                for (let i = 0; 8 + i * unit < width - 8; i += step) {
                    const x = Math.round(8 + i * unit) + 0.5
                    const tick = i % whole === 0 ? 12 : i % half === 0 ? 9 : inches && i % 4 ? 4 : 6
                    c.moveTo(x, 1)
                    c.lineTo(x, 1 + tick)
                    c.moveTo(x, height - 1)
                    c.lineTo(x, height - 1 - tick)
                    if (i % label === 0)
                        c.fillText(String(i / whole), x, 24)
                }
                c.stroke()
            }
        }

        MouseArea {
            objectName: "rulerBody"
            property point grabbed
            anchors.fill: parent
            anchors.topMargin: ruler.edge
            anchors.bottomMargin: ruler.edge
            cursorShape: Qt.SizeAllCursor
            preventStealing: true
            onPressed: (mouse) => {
                const p = mapToItem(ruler, mouse.x, mouse.y)
                grabbed = Qt.point(p.x - ruler.center.x, p.y - ruler.center.y)
            }
            onPositionChanged: (mouse) => {
                const p = mapToItem(ruler, mouse.x, mouse.y)
                ruler.place(Qt.point(p.x - grabbed.x, p.y - grabbed.y))
            }
            // A click of the wheel is a degree, with Ctrl five.
            onWheel: (wheel) => ruler.angle = Math.round(ruler.angle)
                + (wheel.angleDelta.y > 0 ? -1 : 1) * (wheel.modifiers & Qt.ControlModifier ? 5 : 1)
        }

        // One finger moves it, two turn it around the point between them.
        MultiPointTouchArea {
            objectName: "rulerTouch"
            anchors.fill: parent
            anchors.topMargin: ruler.edge
            anchors.bottomMargin: ruler.edge
            mouseEnabled: false
            maximumTouchPoints: 2
            property int fingers: 0
            // Where the fingers and the ruler were when the last finger came or went.
            property point from
            property real fromBearing
            property point fromCenter
            property real fromAngle

            onTouchUpdated: (points) => {
                if (points.length === 0) {
                    fingers = 0
                    return
                }
                // The ruler moves under the fingers: only their place in the window stands still.
                const at = Array.from(points, p => ruler.mapFromItem(null, p.sceneX, p.sceneY))
                const a = at[0]
                const b = at[at.length - 1]
                const middle = Qt.point((a.x + b.x) / 2, (a.y + b.y) / 2)
                const bearing = Math.atan2(b.y - a.y, b.x - a.x)
                if (points.length !== fingers) {
                    fingers = points.length
                    from = middle
                    fromBearing = bearing
                    fromCenter = ruler.center
                    fromAngle = ruler.angle
                    return
                }
                const turned = bearing - fromBearing
                const dx = fromCenter.x - from.x
                const dy = fromCenter.y - from.y
                ruler.place(Qt.point(middle.x + dx * Math.cos(turned) - dy * Math.sin(turned),
                                     middle.y + dx * Math.sin(turned) + dy * Math.cos(turned)))
                if (fingers === 2)
                    ruler.turnTo(fromAngle + turned * 180 / Math.PI)
            }
        }

        Label {
            objectName: "rulerAngle"
            anchors.centerIn: parent
            // Upright for the reader, whichever way the ruler lies.
            rotation: -ruler.angle
            // As in geometry: counted from the horizontal, upwards.
            readonly property int shown: ((Math.round(-ruler.angle) % 180) + 180) % 180
            text: shown + "°"
            color: "#2b2838"
            font.pixelSize: 14
            font.weight: Font.DemiBold
        }

        component Knob: Rectangle {
            property string iconName
            property string tip
            width: 32
            height: 32
            radius: 16
            anchors.verticalCenter: parent.verticalCenter
            color: "#f7f6fb"
            border.width: 1
            border.color: "#807a90"
            Accessible.role: Accessible.Button
            Accessible.name: tip
            Image {
                anchors.centerIn: parent
                rotation: -ruler.angle
                width: 16
                height: 16
                sourceSize: Qt.size(32, 32)
                source: Qt.resolvedUrl("icons/" + parent.iconName + ".svg")
            }
        }

        Knob {
            objectName: "rulerTurn"
            anchors.right: parent.right
            anchors.rightMargin: 14
            iconName: "rotate-right"
            tip: qsTr("Drag to turn the ruler, or turn it with two fingers")
            MouseArea {
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                preventStealing: true
                onPositionChanged: (mouse) => {
                    if (!pressed)
                        return
                    const p = mapToItem(ruler, mouse.x, mouse.y)
                    ruler.turnTo(Math.atan2(p.y - ruler.center.y, p.x - ruler.center.x) * 180 / Math.PI)
                }
                ToolTip.visible: containsMouse && !pressed
                ToolTip.delay: 600
                ToolTip.text: parent.tip
            }
        }
        Knob {
            objectName: "rulerClose"
            anchors.left: parent.left
            anchors.leftMargin: 14
            iconName: "close"
            tip: qsTr("Put the ruler away")
            MouseArea {
                anchors.fill: parent
                onClicked: ruler.canvas.rulerVisible = false
            }
        }
    }
}

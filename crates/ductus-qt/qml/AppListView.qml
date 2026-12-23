import QtQuick
import QtQuick.Controls
import Ductus

ListView {
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    ScrollBar.vertical: AppScrollBar {}
}

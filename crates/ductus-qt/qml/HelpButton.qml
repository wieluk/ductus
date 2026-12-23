import QtQuick
import Ductus

/// Opens the documentation where it explains what the button sits beside.
RibbonButton {
    required property string topic
    readonly property string page: Help.url(topic)

    objectName: "help_" + topic
    iconName: "info"
    tip: qsTr("Open the documentation")
    icon.width: 18
    icon.height: 18
    onClicked: AppController.openWebLink(page)
}

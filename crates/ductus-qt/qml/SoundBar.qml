import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Ductus

// At the bottom of a page: the recording being made, or the one being played.
PopupFrame {
    id: bar

    required property InkCanvas canvas
    required property string page
    /// Its half of a split is the one the ribbon acts on.
    required property bool active
    readonly property var sound: AppController.sound
    /// Shown on whatever page is open: it goes on until it is stopped.
    readonly property bool recording: sound.recording && active
    readonly property bool player: sound.canvas !== null && sound.canvas === canvas
    /// Room the pen bar takes at the sides.
    property real leftInset: 8
    property real rightInset: 8
    /// Off while the page being recorded isn't to be shown.
    property bool pageOffered: true
    /// Too little is left between them for its buttons: it takes the whole width, below the pen bar.
    readonly property bool wholeWidth: parent.width - leftInset - rightInset < (recording ? 250 : 330)
    readonly property real space: wholeWidth ? parent.width - 16 : parent.width - leftInset - rightInset
    /// What gives way, so that Pause, Stop and the time never do.
    readonly property bool narrow: space < 520
    readonly property bool tight: space < 420
    readonly property bool tiny: space < 300
    readonly property bool pageFits: space >= 24 + time.implicitWidth + 3 * (Theme.buttonSize + recordingRow.spacing)

    signal pageRequested(string path)

    function clock(ms) {
        const seconds = Math.floor(ms / 1000)
        const two = n => String(n).padStart(2, "0")
        const hours = Math.floor(seconds / 3600)
        const minutes = Math.floor(seconds / 60) % 60
        return (hours > 0 ? hours + ":" + two(minutes) : minutes) + ":" + two(seconds % 60)
    }

    visible: recording || player
    width: Math.min(space, recording ? recordingRow.implicitWidth + 20 : 680)
    x: (wholeWidth ? 8 : leftInset) + (space - width) / 2
    height: 48

    component Time: Label {
        color: Theme.text
        font.pixelSize: 13
        // Digits of one width: the time doesn't push its neighbours about.
        font.features: { "tnum": 1 }
    }

    // A pen that misses a button shouldn't write on the page below.
    MouseArea { anchors.fill: parent }

    RowLayout {
        id: recordingRow
        anchors.fill: parent
        anchors.leftMargin: 14
        anchors.rightMargin: 6
        visible: bar.recording
        spacing: bar.tiny ? 4 : 8

        Rectangle {
            visible: bar.space >= 230
            implicitWidth: 10
            implicitHeight: 10
            radius: 5
            color: bar.sound.paused ? Theme.textDisabled : Theme.danger
        }
        Time {
            id: time
            objectName: "recordedTime"
            text: bar.clock(bar.sound.recorded)
            color: bar.space < 230 && !bar.sound.paused ? Theme.danger : Theme.text
            Accessible.name: bar.sound.paused ? qsTr("Recording paused, %1").arg(text) : qsTr("Recording, %1").arg(text)
        }
        // The level, so that a mute microphone is seen at once.
        Rectangle {
            visible: !bar.tight
            Layout.preferredWidth: 70
            Layout.preferredHeight: 5
            radius: 2.5
            color: Theme.separator
            Rectangle {
                // Speech is quiet in numbers: the root makes it show.
                width: parent.width * Math.sqrt(bar.sound.level)
                height: parent.height
                radius: parent.radius
                color: Theme.accent
            }
        }
        Icon {
            visible: bar.tight && bar.space >= 230 && silentLabel.applies
            size: 18
            icon: "warning"
            color: Theme.danger
        }
        Label {
            id: silentLabel
            objectName: "recordingSilent"
            readonly property bool applies: bar.sound.silent && !bar.sound.paused
            visible: applies && !bar.tight
            text: qsTr("The microphone is silent")
            color: Theme.danger
            font.pixelSize: 13
        }
        RibbonButton {
            objectName: "recordingPage"
            Layout.maximumWidth: 180
            readonly property string name: AppController.displayName(bar.sound.recordingPage)
            visible: bar.sound.recordingPage !== bar.page && bar.pageOffered && bar.pageFits
            iconName: bar.tight ? "page" : ""
            text: bar.tight ? "" : name
            tip: qsTr("Back to the page being recorded") + (bar.tight ? ": " + name : "")
            onClicked: bar.pageRequested(bar.sound.recordingPage)
        }
        RibbonButton {
            objectName: "recordingPause"
            iconName: bar.sound.paused ? "microphone" : "pause"
            tip: bar.sound.paused ? qsTr("Go on recording") : qsTr("Pause the recording")
            onClicked: bar.sound.pauseRecording(!bar.sound.paused)
        }
        RibbonButton {
            objectName: "recordingStop"
            iconName: "stop"
            text: bar.tiny ? "" : qsTr("Stop")
            tip: qsTr("End the recording and keep it with the page")
            onClicked: bar.sound.stopRecording()
        }
    }

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: 6
        anchors.rightMargin: 6
        visible: bar.player && !bar.recording
        spacing: 2

        RibbonButton {
            objectName: "playerPlay"
            iconName: bar.sound.playing ? "pause" : "play"
            tip: bar.sound.playing ? qsTr("Pause") : qsTr("Play")
            onClicked: bar.sound.playing ? bar.sound.pause() : bar.sound.play()
        }
        RibbonButton {
            objectName: "playerBack"
            visible: !bar.narrow
            iconName: "back-10"
            tip: qsTr("Back 10 seconds")
            onClicked: bar.sound.seek(bar.sound.position - 10000)
        }
        RibbonButton {
            objectName: "playerForward"
            visible: !bar.narrow
            iconName: "forward-10"
            tip: qsTr("Forward 10 seconds")
            onClicked: bar.sound.seek(bar.sound.position + 10000)
        }
        Slider {
            id: slider
            objectName: "playerSlider"
            Layout.fillWidth: true
            Layout.leftMargin: 6
            Layout.rightMargin: 6
            focusPolicy: Qt.NoFocus
            Accessible.name: qsTr("Position in the recording")
            from: 0
            to: Math.max(1, bar.sound.length)
            onMoved: bar.sound.scrub(value)
            onPressedChanged: if (!pressed) bar.sound.seek(value)
            // Dragging it would otherwise replace a plain binding.
            Binding {
                target: slider
                property: "value"
                value: bar.sound.position
                when: !slider.pressed
                restoreMode: Binding.RestoreNone
            }
            background: Rectangle {
                x: slider.leftPadding
                y: slider.topPadding + (slider.availableHeight - height) / 2
                width: slider.availableWidth
                height: 4
                radius: 2
                color: Theme.separator
                Rectangle {
                    width: slider.visualPosition * parent.width
                    height: parent.height
                    radius: 2
                    color: Theme.accent
                }
            }
            handle: Rectangle {
                x: slider.leftPadding + slider.visualPosition * (slider.availableWidth - width)
                y: slider.topPadding + (slider.availableHeight - height) / 2
                implicitWidth: 18
                implicitHeight: 18
                radius: 9
                color: Theme.accent
            }
        }
        Time {
            objectName: "playerTime"
            visible: bar.space >= 330
            text: bar.narrow ? bar.clock(bar.sound.position)
                             : bar.clock(bar.sound.position) + " / " + bar.clock(bar.sound.length)
        }
        RibbonButton {
            objectName: "playerSpeed"
            visible: bar.space >= 240
            text: Number(bar.sound.speed).toLocaleString(Qt.locale(), "f", bar.sound.speed === 1.25 ? 2 : bar.sound.speed % 1 ? 1 : 0) + "×"
            tip: qsTr("Speed")
            onClicked: speedMenu.open()
            AppMenu {
                id: speedMenu
                y: -height - 4
                margins: 8
                Repeater {
                    model: [0.75, 1, 1.25, 1.5, 2]
                    delegate: AppMenuItem {
                        required property var modelData
                        objectName: "speed_" + modelData
                        choice: true
                        checked: bar.sound.speed === modelData
                        text: Number(modelData).toLocaleString(Qt.locale(), "f", modelData % 0.5 ? 2 : modelData % 1 ? 1 : 0) + "×"
                        onTriggered: bar.sound.speed = modelData
                    }
                }
            }
        }
        RibbonButton {
            objectName: "playerImprove"
            visible: bar.space >= 330
            iconName: "speech"
            tip: qsTr("Clearer speech: less noise and even loudness. The recording itself stays as it is.")
            checkable: true
            checked: bar.sound.improved
            onClicked: bar.sound.improved = checked
        }
        RibbonButton {
            objectName: "playerMore"
            iconName: "more"
            tip: qsTr("Recordings of this page")
            onClicked: moreMenu.open()
            AppMenu {
                id: moreMenu
                y: -height - 4
                margins: 8
                // Not a Repeater: its items would come after the others.
                Instantiator {
                    model: bar.sound.recordings
                    delegate: AppMenuItem {
                        required property string modelData
                        required property int index
                        objectName: "recording_" + index
                        choice: true
                        checked: bar.sound.current === index
                        text: modelData
                        onTriggered: bar.sound.choose(index)
                    }
                    onObjectAdded: (index, item) => moreMenu.insertItem(index, item)
                    onObjectRemoved: (index, item) => moreMenu.removeItem(item)
                }
                AppMenuSeparator {}
                AppMenuItem {
                    objectName: "recordingDelete"
                    text: qsTr("Delete this recording…")
                    onTriggered: {
                        bar.sound.pause()
                        deleteDialog.open()
                    }
                }
            }
        }
        RibbonButton {
            objectName: "playerClose"
            iconName: "close"
            tip: qsTr("Close the recording and show the whole page")
            onClicked: bar.sound.closePlayer()
        }
    }

    AppDialog {
        id: deleteDialog
        objectName: "deleteRecordingDialog"
        help: "recordings"
        parent: Overlay.overlay
        title: qsTr("Delete this recording?")
        message: qsTr("What you wrote stays on the page. The recording can't be brought back.")
        acceptText: qsTr("Delete")
        destructive: true
        acceptButton.objectName: "confirmDeleteRecording"
        onAccepted: bar.sound.removeCurrent()
    }
}

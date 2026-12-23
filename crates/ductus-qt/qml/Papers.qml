pragma Singleton
import QtQuick

/// The papers a page can have, wherever one is chosen.
QtObject {
    readonly property var sizes: [
        { key: "endless", label: qsTr("Endless"), tip: qsTr("A page without edges") },
        { key: "a4", label: "A4", tip: qsTr("Paper sheets") },
        { key: "a5", label: "A5", tip: qsTr("Paper sheets") },
        { key: "letter", label: qsTr("Letter"), tip: qsTr("Paper sheets") }
    ]
    readonly property var patterns: [
        { key: "blank", label: qsTr("Blank"), tip: "" },
        { key: "lined", label: qsTr("Lined"), tip: "" },
        { key: "grid", label: qsTr("Grid"), tip: "" },
        { key: "dotted", label: qsTr("Dotted"), tip: "" },
        { key: "cornell", label: qsTr("Cornell"), tip: qsTr("Lines with a column for keywords and room for a summary") },
        { key: "music", label: qsTr("Music"), tip: qsTr("Staves of five lines") },
        { key: "isometric", label: qsTr("Isometric"), tip: qsTr("A grid of triangles") }
    ]
}

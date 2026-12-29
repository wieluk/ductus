pragma Singleton
import QtQuick

/// Where each help button leads. site/check-help.mjs checks that the headings exist.
QtObject {
    readonly property string docs: "https://wieluk.github.io/ductus/docs/"
    readonly property var topics: ({
        notebooks: "notebooks#notebooks",
        newPage: "notebooks#pages-and-paper",
        links: "notebooks#links",
        search: "notebooks#search",
        shapes: "writing#shapes",
        formulas: "writing#formulas",
        recordings: "writing#recordings",
        pen: "writing#pressure-and-smoothing",
        penButtons: "writing#pen-buttons",
        touch: "writing#touch",
        pdf: "pdf#ways-to-write-on-a-pdf",
        openPdfs: "pdf#open-pdfs-with-ductus",
        handwriting: "handwriting#recognizers",
        handwritingSearch: "handwriting#search",
        library: "files#library-folder",
        versions: "files#versions",
        trash: "files#trash",
        importing: "files#import",
        storage: "getting-started#where-android-keeps-notes",
        updates: "getting-started#updates",
        graphics: "getting-started#troubleshooting"
    })

    /// The start of the documentation without a topic.
    function url(topic) { return docs + (topics[topic] ?? "") }
}

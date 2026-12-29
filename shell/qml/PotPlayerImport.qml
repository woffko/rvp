// The import of PotPlayer's settings (M20), opened from the settings
// window's Import… and once at the first start: what would change, by
// group, what is left out and why. Nothing changes before Import; Undo
// Import puts the old values back (rvp_app::pot_settings).
import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs as Dialogs
import QtQuick.Layouts
import Rvp
import RvpNative

Window {
    id: importer
    required property Player player
    // The settings window, which shows the new values after an import.
    property var owner: null
    property var view: ({ groups: [], left_out: [], same: 0, undo: false, error: "" })
    property var chosen: ({})
    // The groups whose changes show, and the list of what is left out.
    property var open: ({})
    property string source: ""
    property string notice: ""
    readonly property bool found: player.potplayer_found()

    width: 720
    height: 600
    minimumWidth: 480
    minimumHeight: 360
    title: qsTr("Import PotPlayer's Settings")
    transientParent: owner
    flags: Qt.Dialog | (player.on_top || (player.general_look ? JSON.parse(player.general_look) : {}).dialogOnTop === true
                        ? Qt.WindowStaysOnTopHint : 0)
    color: palette.window

    readonly property var groupNames: ({
        "playback": qsTr("Playback"), "audio": qsTr("Audio"), "keys": qsTr("Keys"), "mouse": qsTr("Mouse"),
        "window": qsTr("Window and start"), "playlist": qsTr("Playlist"), "subtitles": qsTr("Subtitles"),
        "skins": qsTr("Skins"), "osd": qsTr("Messages and accessibility"), "video": qsTr("Video"),
        "defaults": qsTr("PotPlayer's own defaults where RVP's differ")
    })
    readonly property var reasons: ({
        "no-counterpart": qsTr("RVP has nothing that does the same"),
        "other-form": qsTr("RVP has it in another form: set it there"),
        "unexpected": qsTr("a value outside what RVP takes"),
        "missing": qsTr("the file is not on this computer")
    })
    readonly property var ownNames: ({
        "skin": qsTr("Skin"),
        "video-effects.levels.input": qsTr("Level control: input range"),
        "video-effects.levels.output": qsTr("Level control: output range")
    })

    function begin() {
        notice = ""
        if (found)
            read("")
        else
            take({ groups: [], left_out: [], same: 0, undo: JSON.parse(player.potplayer_import_view()).undo, error: "" }, "")
        show()
        raise()
        requestActivate()
    }
    // Reads PotPlayer's settings from the registry ("") or a file.
    function read(file) {
        const next = JSON.parse(player.open_potplayer_import(file))
        take(next, file === "" ? qsTr("From PotPlayer on this computer") : qsTr("From %1").arg(file))
        notice = next.error
    }
    function take(next, from) {
        // Every group but PotPlayer's defaults, which the user never chose.
        const all = {}
        for (const group of next.groups)
            all[group.group] = group.group !== "defaults"
        chosen = all
        open = {}
        source = next.error === "" ? from : ""
        view = next
    }
    function choose(group, on) {
        const next = Object.assign({}, chosen)
        next[group] = on
        chosen = next
    }
    function toggle(group) {
        const next = Object.assign({}, open)
        next[group] = !next[group]
        open = next
    }
    readonly property var chosenGroups: view.groups.map(g => g.group).filter(g => chosen[g] === true)

    function words(from, text) {
        if (from === "settings")
            return qsTranslate("Settings", text)
        if (from === "menu")
            return Tools.tr_menu(text)
        if (from === "own")
            return ownNames[text] || text.split("-").map(w => w.charAt(0).toUpperCase() + w.slice(1)).join(" ")
        return text
    }
    function valueText(value) {
        if (value.from !== "value")
            return value.text === "" ? qsTr("none") : words(value.from, value.text)
        const v = value.value
        if (v === null)
            return qsTr("not set")
        if (typeof v === "boolean")
            return v ? qsTr("on") : qsTr("off")
        if (Array.isArray(v))
            return v.join(" – ")
        return String(v)
    }
    // One list of rows: each group's heading, its changes while it is
    // open, and what is left out.
    readonly property var rows: {
        const rows = []
        for (const group of view.groups) {
            rows.push({ kind: "group", group: group.group, count: group.changes.length })
            if (open[group.group] === true)
                for (const change of group.changes)
                    rows.push({ kind: "change", heading: change.name.heading || "", name: words(change.name.from, change.name.text),
                                old: valueText(change.old), value: valueText(change.new) })
        }
        if (view.left_out.length > 0) {
            rows.push({ kind: "left", group: "left", count: view.left_out.length })
            if (open["left"] === true)
                for (const left of view.left_out)
                    rows.push({ kind: "out", heading: left.name.heading || "", name: words(left.name.from, left.name.text),
                                old: "", value: reasons[left.reason] })
        }
        return rows
    }

    function finish(result, done) {
        const r = JSON.parse(result)
        notice = r.error !== "" ? r.error : [done].concat(r.notes).join(" ")
        if (r.restart)
            notice += " " + qsTr("Some of them apply when RVP starts again.")
        if (owner && owner.reload)
            owner.reload()
        const next = JSON.parse(player.potplayer_import_view())
        const from = source
        const kept = open
        take(next, from)
        open = kept
    }
    function importChosen() {
        finish(player.import_potplayer(JSON.stringify(chosenGroups)),
               qsTr("Imported. The settings before it are the preset “Before PotPlayer import”."))
    }
    function undo() {
        finish(player.undo_potplayer_import(), qsTr("The settings are as they were before the import."))
    }

    Dialogs.FileDialog {
        id: chooser
        title: qsTr("PotPlayer's Settings File")
        nameFilters: [qsTr("PotPlayer's settings (*.reg *.ini)"), qsTr("All files (*)")]
        onAccepted: importer.read(Tools.local_file(selectedFile))
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 16
        spacing: 10

        Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: qsTr("RVP reads what you changed in PotPlayer's Preferences and shows it here before anything changes. PotPlayer is only read, never written to. Close it first: it saves its settings as it closes.")
        }
        RowLayout {
            Layout.fillWidth: true
            Button {
                visible: importer.found
                text: qsTr("This Computer's PotPlayer")
                onClicked: importer.read("")
            }
            Button {
                text: qsTr("Choose a File…")
                onClicked: chooser.open()
            }
            Label {
                Layout.fillWidth: true
                elide: Text.ElideMiddle
                opacity: 0.7
                textFormat: Text.PlainText
                text: importer.source
            }
        }
        Label {
            visible: !importer.found && importer.source === ""
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: qsTr("In PotPlayer, Preferences > Export Settings writes such a file (.reg); a PotPlayer that keeps its settings in a file has an .ini file.")
        }
        Label {
            visible: importer.source !== "" && importer.view.groups.length === 0
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            text: qsTr("Nothing to import: RVP has the same settings already.")
        }
        ScrollView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
            ListView {
                id: list
                model: importer.rows
                delegate: Loader {
                    required property var modelData
                    width: ListView.view.width
                    sourceComponent: modelData.kind === "group" || modelData.kind === "left" ? groupRow : changeRow
                    property var row: modelData
                }
            }
        }
        Label {
            visible: importer.view.same > 0
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            opacity: 0.7
            textFormat: Text.PlainText
            text: qsTr("%1 more are the same in RVP already.").arg(importer.view.same)
        }
        Label {
            visible: importer.notice !== ""
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: importer.notice
        }
        Flow {
            Layout.fillWidth: true
            layoutDirection: Qt.RightToLeft
            spacing: 6
            Button {
                text: qsTr("Close")
                onClicked: importer.close()
            }
            Button {
                text: qsTr("Import")
                enabled: importer.chosenGroups.length > 0
                highlighted: true
                onClicked: importer.importChosen()
            }
            Button {
                text: qsTr("Undo Import")
                enabled: importer.view.undo === true
                onClicked: importer.undo()
            }
        }
    }

    Component {
        id: groupRow
        RowLayout {
            CheckBox {
                id: groupCheck
                visible: row.kind === "group"
                // A long name wraps instead of pushing Show off the row.
                Layout.fillWidth: true
                contentItem: Label {
                    textFormat: Text.PlainText
                    text: groupCheck.text
                    wrapMode: Text.Wrap
                    leftPadding: groupCheck.indicator.width + groupCheck.spacing
                    verticalAlignment: Text.AlignVCenter
                }
                checked: importer.chosen[row.group] === true
                text: (importer.groupNames[row.group] || "") + " (" + row.count + ")"
                onToggled: importer.choose(row.group, checked)
            }
            Label {
                visible: row.kind === "left"
                Layout.leftMargin: 6
                Layout.fillWidth: true
                textFormat: Text.PlainText
                text: qsTr("Not imported") + " (" + row.count + ")"
            }
            Button {
                flat: true
                text: importer.open[row.group] === true ? qsTr("Hide") : qsTr("Show")
                onClicked: importer.toggle(row.group)
            }
        }
    }
    Component {
        id: changeRow
        RowLayout {
            spacing: 12
            Label {
                Layout.leftMargin: 32
                Layout.fillWidth: true
                Layout.preferredWidth: 1
                wrapMode: Text.Wrap
                textFormat: Text.PlainText
                text: row.heading === "" ? row.name : qsTranslate("Settings", row.heading) + " › " + row.name
            }
            Label {
                Layout.rightMargin: 12
                Layout.preferredWidth: list.width * 0.42
                wrapMode: Text.Wrap
                opacity: 0.8
                textFormat: Text.PlainText
                text: row.old === "" ? row.value : row.old + " → " + row.value
            }
        }
    }
}

// RVP's own update (crates/app/src/update.rs), loaded on first use: the
// newest release with what changed, its download and installation, read
// from the player twice a second while the window shows
// (Player.update_status). RVP opens it on its own when its check at the
// start found a newer version; Misc > Check for updates and the About box
// open it at any time. Closing the window leaves a download going on.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Rvp
import RvpNative

Window {
    id: update
    required property Player player
    required property Window owner
    property var status: ({})
    readonly property bool offered: status.state === "available"
    readonly property bool busy: ["downloading", "checking", "unpacking"].indexOf(status.state) >= 0
    readonly property bool shownRelease: !!status.version
                                         && ["available", "downloading", "checking", "unpacking", "ready", "installing"].indexOf(status.state) >= 0

    width: 640
    height: 460
    minimumWidth: 440
    minimumHeight: 260
    title: qsTr("RVP Update")
    transientParent: owner
    // Dialog Box: "Always keep modeless dialog boxes on top" (M14).
    flags: Qt.Dialog | (player.on_top || (player.general_look ? JSON.parse(player.general_look) : {}).dialogOnTop === true
                        ? Qt.WindowStaysOnTopHint : 0)
    color: palette.window

    // `asked`: the user opened it. Else the keyboard stays with the main
    // window: a Space meant for the film must not press a button here.
    function begin(asked) {
        refresh()
        if (visible && !asked)
            return
        show()
        raise()
        if (asked)
            requestActivate()
        else
            owner.requestActivate()
    }

    function refresh() {
        status = JSON.parse(player.update_status() || "{}")
    }

    function command(name) {
        player.update_command(name)
        refresh()
    }

    // The self-test presses a button by name.
    function press(name) {
        const buttons = { "download": downloadButton, "install": installButton, "close": closeButton }
        buttons[name].clicked()
    }

    function megabytes(bytes) {
        return Math.round((bytes || 0) / 1000000)
    }

    function stateText() {
        const version = status.version || ""
        switch (status.state) {
        case "asking":
            return qsTr("Looking for a new version…")
        case "newest":
            return qsTr("You have the newest version, RVP %1.").arg(status.current)
        case "available":
            return qsTr("RVP %1 is available. You have %2.").arg(version).arg(status.current)
        case "downloading":
            return qsTr("Downloading RVP %1: %2 of %3 MB").arg(version).arg(megabytes(status.done)).arg(megabytes(status.total))
        case "checking":
            return qsTr("Checking the download…")
        case "unpacking":
            return qsTr("Unpacking RVP %1…").arg(version)
        case "ready":
            return qsTr("RVP %1 is downloaded and ready to install.").arg(version)
        case "installing":
            return qsTr("Installing RVP %1…").arg(version)
        }
        return qsTr("You have RVP %1.").arg(status.current || "")
    }

    function hint() {
        if (!shownRelease)
            return ""
        if (!status.own)
            return qsTr("This copy of RVP was not installed from its releases: update it the way you installed it, or take the new version from its page.")
        if (status.password)
            return qsTr("RVP installs the new version and starts again. The system asks for your password.")
        return qsTr("RVP closes, installs the new version and starts again. Your settings and playlists stay.")
    }

    Timer {
        interval: 500
        repeat: true
        running: update.visible
        onTriggered: update.refresh()
    }

    Shortcut {
        sequence: "Escape"
        onActivated: update.close()
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 16
        spacing: 10

        Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            font.bold: true
            textFormat: Text.PlainText
            text: update.stateText()
        }
        ProgressBar {
            Layout.fillWidth: true
            visible: update.busy || update.status.state === "asking" || update.status.state === "installing"
            indeterminate: !update.busy
            from: 0
            to: 1
            value: (update.status.done || 0) / Math.max(1, update.status.total || 0)
        }
        Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            visible: !!update.status.error
            text: qsTr("That did not work: %1").arg(update.status.error || "")
        }
        Label {
            Layout.fillWidth: true
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            visible: text !== ""
            text: update.hint()
            opacity: 0.7
        }
        Label {
            visible: notes.visible
            text: qsTr("What is new:")
        }
        ScrollView {
            id: notes
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: update.shownRelease && !!update.status.notes
            clip: true
            contentWidth: availableWidth
            Label {
                width: notes.availableWidth
                wrapMode: Text.Wrap
                // The release's notes, their HTML, pictures and links taken
                // out (rvp_app::update::notes).
                textFormat: Text.MarkdownText
                text: update.status.notes || ""
                onLinkActivated: (link) => {
                    if (link.startsWith("https://"))
                        Tools.open_url(link)
                }
            }
        }
        Item {
            Layout.fillHeight: true
            visible: !notes.visible
        }
        CheckBox {
            Layout.fillWidth: true
            text: qsTr("Check for a new version at start (asks GitHub)")
            checked: update.status.checks === true
            onToggled: update.player.set_setting("general.check-updates", JSON.stringify(checked))
        }
        Flow {
            Layout.fillWidth: true
            layoutDirection: Qt.RightToLeft
            spacing: 8
            Button {
                id: closeButton
                text: update.busy ? qsTr("Hide") : update.offered || update.status.state === "ready" ? qsTr("Later") : qsTr("Close")
                onClicked: update.close()
            }
            Button {
                text: qsTr("Cancel")
                visible: update.busy
                onClicked: update.command("cancel")
            }
            Button {
                text: qsTr("Skip this version")
                visible: update.offered
                onClicked: {
                    update.command("skip")
                    update.close()
                }
            }
            Button {
                text: qsTr("Open the page")
                visible: update.shownRelease && !update.busy
                onClicked: Tools.open_url(update.status.page)
            }
            Button {
                text: qsTr("Check again")
                visible: update.status.state === "idle" || update.status.state === "newest"
                onClicked: update.command("check")
            }
            Button {
                id: downloadButton
                highlighted: true
                // RVP's own text and a number.
                text: qsTr("Download and install (%1 MB)").arg(update.megabytes(update.status.size))
                visible: update.offered && update.status.own === true
                onClicked: update.command("download")
            }
            Button {
                id: installButton
                highlighted: true
                text: qsTr("Install and restart")
                visible: update.status.state === "ready"
                onClicked: update.command("install")
            }
        }
    }
}

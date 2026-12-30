// The texts of the remote control page a phone's browser shows
// (rvp_app::phone, M21), in the interface's language: the page has none of
// its own. Handing them over starts the page's service, when the user
// turned the page on or looks at its settings.
import QtQuick
import Rvp

QtObject {
    required property Player player
    readonly property string language: Qt.uiLanguage || "en"
    // The names are those page.html and page.js use.
    readonly property var texts: ({
        "welcome": qsTr("RVP remote control"),
        "scan": qsTr("In RVP on the computer open Settings, Remote Control, and scan the QR code shown there with this phone."),
        "connecting": qsTr("Connecting…"),
        "confirm": qsTr("Allow this phone on the computer"),
        "confirm-note": qsTr("RVP asks there and shows the same four digits."),
        "refused": qsTr("RVP did not let this phone in"),
        "code-used": qsTr("This code is no longer valid"),
        "unpaired": qsTr("This phone is not paired with RVP"),
        "lost": qsTr("No connection to RVP"),
        // The button below it, after a while.
        "reload": qsTr("Load the page again"),
        "cannot": qsTr("RVP cannot do that now"),
        "nothing": qsTr("Nothing is playing"),
        "player": qsTr("Player"),
        "tracks": qsTr("Tracks"),
        "playlist": qsTr("Playlist"),
        "play": qsTr("Play"),
        "pause": qsTr("Pause"),
        "stop": qsTr("Stop"),
        "previous": qsTr("Previous"),
        "next": qsTr("Next"),
        "back": qsTr("10 seconds back"),
        "forward": qsTr("10 seconds forward"),
        "mute": qsTr("Mute"),
        "volume": qsTr("Volume"),
        "position": qsTr("Position"),
        "shuffle": qsTr("Shuffle"),
        "repeat": qsTr("Repeat"),
        "repeat-off": qsTr("Repeat: off"),
        "repeat-album": qsTr("Repeat: playlist"),
        "repeat-item": qsTr("Repeat: this item"),
        "fullscreen": qsTr("Fullscreen"),
        "audio": qsTr("Audio"),
        "subtitles": qsTr("Subtitles"),
        "show-subtitles": qsTr("Show subtitles"),
        "none": qsTr("None"),
        "no-tracks": qsTr("No tracks"),
        "audio-delay": qsTr("Audio delay"),
        "subtitle-delay": qsTr("Subtitle delay"),
        "speed": qsTr("Speed"),
        // Read aloud after the name: "Speed: Less".
        "less": qsTr("Less"),
        "more": qsTr("More"),
        "reset": qsTr("Reset"),
        "seconds": qsTr("%1 s"),
        "empty": qsTr("This playlist is empty"),
    })
    function hand() {
        player.phone_texts(JSON.stringify(Object.assign({ "language": language }, texts)))
    }
    onTextsChanged: hand()
    onLanguageChanged: hand()
    Component.onCompleted: hand()
}

// RVP's windows over fullscreen (`rvp --selftest=fullscreen FILE`), loaded
// by Main.qml's self-test: a drivers' matter, so it says something only on
// a real display (the host, with the owner's permission). It plays FILE in
// the window, then in fullscreen, opens the settings window, the control
// panel and the context menu over it three times each, and reports for
// every part the frames the output dropped, the window thread's longest
// pause and how bright the middle of the video is on the screen as the
// system hands it to screen sharing (0 to 255; -1 when it hands out none);
// a dark FILE leaves that check out. `--qt-fullscreen` takes Qt's own
// fullscreen for the comparison. (WSL sets its clock by seconds now and
// then, which counts as a pause here; the log's "longest pause" does not
// have that.)
import QtQuick
import Rvp
import RvpNative

Item {
    id: test
    required property Player player
    required property var t
    required property var host
    // The parts: a window's action, how often it is opened and closed.
    readonly property var parts: [
        { name: "window", action: "" },
        { name: "fullscreen", action: "" },
        { name: "settings", action: "preferences" },
        { name: "panel", action: "control-panel" },
        { name: "menu", action: "context-menu" },
        { name: "after", action: "" }
    ]
    property int part: 0
    property int turn: 0
    property bool open: false
    property real turned: 0
    property int dropsBefore: 0
    property real longest: 0
    property real lastBeat: 0
    property int darkest: 255
    property int windowLight: -1

    Timer {
        interval: 10
        repeat: true
        running: true
        onTriggered: {
            const now = Date.now()
            if (test.lastBeat > 0)
                test.longest = Math.max(test.longest, now - test.lastBeat)
            test.lastBeat = now
        }
    }

    function drops() { return t.status().frame_drop_count || 0 }
    function begin() {
        turn = 0
        open = false
        turned = Date.now()
        dropsBefore = drops()
        darkest = 255
        longest = 0
    }
    function look() {
        darkest = Math.min(darkest, Tools.screen_light(host, player.video_rect))
        // The look at the screen itself is no pause of RVP's; what the
        // part does next is.
        lastBeat = Date.now()
    }
    function toggle(action) {
        if (action === "context-menu" && open)
            host.closeMenu()
        else if (action === "preferences" && open)
            host.settingsWindow().close()
        else
            player.run_action(action)
        open = !open
    }

    function tick() {
        const s = t.status()
        switch (t.step) {
        case 0:
            host.coversOnWindows = !player.has_option("qt-fullscreen")
            t.next()
            break
        case 1:
            if (t.waitFor("fullscreen_file_plays", () => s.loaded && s.time > 1, 20000))
                begin()
            break
        // Each part: a second apart, three times open and closed; a part
        // without a window takes half as long.
        case 2: {
            if (Date.now() - turned < 1000)
                break
            const now = parts[part]
            look()
            turned = Date.now()
            if (turn < (now.action !== "" ? 6 : 3)) {
                if (now.action !== "")
                    toggle(now.action)
                turn += 1
                break
            }
            Tools.log("metric fullscreen_" + now.name + "_drops=" + (drops() - dropsBefore))
            Tools.log("metric fullscreen_" + now.name + "_longest_pause_ms=" + Math.round(longest))
            Tools.log("metric fullscreen_" + now.name + "_light=" + darkest)
            if (now.name === "window") {
                windowLight = darkest
                player.run_action("toggle-fullscreen")
            } else if (windowLight > 8) {
                t.check("screen_shows_" + now.name, darkest > 8, "light " + darkest + ", in the window " + windowLight)
            } else {
                t.check("screen_shows_" + now.name, true, "SKIPPED: a dark file, or no picture of this screen")
            }
            part += 1
            if (part < parts.length)
                begin()
            else
                t.next()
            break
        }
        case 3:
            t.check("fullscreen_all_the_time", host.isFullscreen && s.fullscreen,
                    "covering " + host.covering + ", " + host.width + "x" + host.height + ", native video "
                        + Tools.native_video)
            player.run_action("toggle-fullscreen")
            t.next()
            break
        case 4:
            t.waitFor("fullscreen_left", () => !host.isFullscreen && !s.fullscreen, 5000)
            break
        case 5:
            t.finish()
            break
        }
    }
}

// RVP's own update (`rvp --selftest=update`, crates/app/src/update.rs),
// loaded by Main.qml's self-test. The releases come from a folder
// (--update-feed=URL with RVP_TEST_HOOKS=1: releases.json and the packages)
// that offers --update-version=VERSION. The start opens the update window
// on its own, the menu's command asks again, and Download and install
// brings the package. While a file plays the installation waits for the
// button; RVP then closes, installs and starts again, which the script
// around the test checks (its files, `<state>/updates/state.json`).
// --update-page: a copy RVP does not update (a build folder) is told of the
// release alone.
//
// Files: testdata/media/fixture-60s.mkv.
import QtQuick
import Rvp
import RvpNative

Item {
    id: test
    required property Player player
    required property var t
    required property var host
    // The update window's Loader.
    required property var loader

    function status() { return JSON.parse(player.update_status()) }
    function shown() {
        const s = status()
        return s.state + " " + s.version + " (this is " + s.current + ") " + (s.error || "")
               + (loader.item && loader.item.visible ? ", window shown" : ", no window")
    }

    function tick() {
        const t = test.t
        const s = t.status()
        const page = player.has_option("update-page")
        switch (t.step) {
        case 0:
            t.next()
            break
        case 1:
            t.waitFor("update_file_plays", () => s.loaded && s.time > 0.5, 20000)
            break
        case 2:
            t.waitFor("update_offered_at_start", () => loader.item && loader.item.visible
                          && status().state === "available" && status().version === player.option("update-version")
                          && status().own !== page, 20000, shown)
            break
        case 3:
            Tools.grab(t.outDir, "update-offered")
            loader.item.close()
            player.run_action("check-updates")
            t.check("update_menu_command", loader.item.visible && status().state === "asking", shown())
            t.next()
            break
        case 4:
            if (t.waitFor("update_offered_again", () => status().state === "available", 20000, shown))
                loader.item.press(page ? "close" : "download")
            break
        case 5:
            if (page) {
                t.check("update_window_closed", !loader.item.visible, shown())
                t.finish()
                break
            }
            t.waitFor("update_ready", () => status().state === "ready" && loader.item.visible, 120000, shown)
            break
        case 6:
            Tools.grab(t.outDir, "update-ready")
            t.check("update_waits_for_the_film", t.status().loaded && !host.closing, shown())
            if (t.failures > 0) {
                t.finish()
                break
            }
            t.next()
            Tools.log("failures=0")
            loader.item.press("install")
            break
        }
    }
}

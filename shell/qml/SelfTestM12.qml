// M12's self-test (`rvp --selftest=m12`), loaded by Main.qml's self-test:
// the Window Size commands (sizes, the size dialogs, moves, fullscreen on
// another display, staying on top in fullscreen), capture (BMP through Qt,
// the screen frame through mpv, the clipboard, consecutive images, the
// thumbnail image) and the settings window's tree with its tabs. Input
// goes through Player's handlers, as in the functional check.
//
// Files: testdata/media/fixture-60s.mkv.
import QtQuick
import Rvp
import RvpNative

Item {
    id: m12
    required property Player player
    required property var t
    required property var host
    property var before: ({})
    property string images: ""
    property string lastSaved: ""
    property int filesBefore: 0
    // Capture Consecutive Images' dialog was answered (case 19).
    property bool consecutiveAnswered: false
    // --selftest=shaders: the HLSL shaders and where mpv's log was read to.
    property var hlsl: []
    property int shaderIndex: 0
    property int logOffset: 0
    property int shaderFailures: 0
    property int shaderSkips: 0
    // The OpenGL mpv renders with, from its log ("3.0 Mesa 11.2.2").
    property string glVersion: ""
    // When the window's geometry last changed: size checks wait until it
    // settles (the window takes the video's shape 300 ms after a resize,
    // later on a busy software renderer).
    property real geometryChanged: 0

    Connections {
        target: m12.host
        function onWidthChanged() { m12.geometryChanged = Date.now() }
        function onHeightChanged() { m12.geometryChanged = Date.now() }
        function onXChanged() { m12.geometryChanged = Date.now() }
        function onYChanged() { m12.geometryChanged = Date.now() }
    }

    function setSetting(path, value) {
        return JSON.parse(player.set_setting(path, JSON.stringify(value)))
    }
    function area() { return host.screenArea() }
    function near(value, wanted, tolerance) { return Math.abs(value - wanted) <= tolerance }
    function files() { return JSON.parse(Tools.list_files(images)) }
    function dialogs() { return host.videoDialogs() }
    function moves() { return Qt.platform.pluginName !== "wayland" }
    function steady() { return Date.now() - geometryChanged > 1200 }
    // At its minimum width or height (and nowhere below): a window that
    // keeps the video's shape can be held there by the other side.
    function atMinimum() {
        return host.width >= host.minimumWidth && host.height >= host.minimumHeight
            && (host.width === host.minimumWidth || host.height === host.minimumHeight)
    }
    function size() { return host.width + "x" + host.height }
    // A screen shows the window's title bar.
    function onAScreen() { return host.onScreen(host.x + host.width / 2, host.y + 10) }
    // The file the last "Saved NAME" notice named.
    function saved(s) {
        const osd = s.osd || ""
        return osd.startsWith("Saved ") && !osd.startsWith("Saved the thumbnail") ? osd.substring(6) : ""
    }

    // `rvp --selftest=shaders --mpv-log=FILE --mpv-options=log-file=FILE`:
    // every shader of the catalogue, one at a time: RVP's set in the list
    // of its stage, the HLSL ones (PotPlayer's PxShader folder, the
    // settings' folders) translated into the post-resize list; the errors
    // mpv logs meanwhile say whether it compiled.
    function shaderTick() {
        const t = m12.t
        const s = t.status()
        const log = player.option("mpv-log")
        switch (t.step) {
        case 0: {
            const view = JSON.parse(player.settings_view(false))
            hlsl = view.choices["shader-choices"] || []
            t.check("shader_catalogue", hlsl.length > 0 && log !== "",
                    hlsl.filter(c => c.stage === "any").length + " HLSL shaders of " + hlsl.length + ", log " + log)
            t.next()
            break
        }
        case 1:
            if (t.waitFor("shader_file_plays", () => s.loaded && s.time > 0.3, 20000)) {
                const found = /GL_VERSION='([^']*)'/.exec(Tools.read_file(log, 0))
                glVersion = found ? found[1] : ""
                // Linux asks for desktop OpenGL (rvp_setup_graphics): on
                // Wayland NVIDIA's EGL gave OpenGL ES 3.2, without the
                // rgba32f that NVScaler's passes use.
                if (Qt.platform.os === "linux")
                    t.check("opengl_desktop", glVersion !== "" && !glVersion.startsWith("OpenGL ES"),
                            "GL_VERSION " + glVersion)
            }
            break
        case 2:
            if (shaderIndex >= hlsl.length) {
                t.check("shaders_compile", shaderFailures === 0,
                        (hlsl.length - shaderFailures - shaderSkips) + " of " + hlsl.length + " compiled"
                        + (shaderSkips > 0 ? ", " + shaderSkips + " skipped (OpenGL " + glVersion + ")" : ""))
                t.finish()
                break
            }
            logOffset += Tools.read_file(log, logOffset).length
            if (hlsl[shaderIndex].stage === "pre") {
                setSetting("shaders.post-files", [])
                setSetting("shaders.files", [hlsl[shaderIndex].path])
                setSetting("shaders.enabled", true)
            } else {
                setSetting("shaders.files", [])
                setSetting("shaders.post-files", [hlsl[shaderIndex].path])
                setSetting("shaders.post-enabled", true)
            }
            t.next()
            break
        case 3: {
            if (Date.now() - t.stepStarted < 800)
                break
            const text = Tools.read_file(log, logOffset)
            logOffset += text.length
            const errors = text.split("\n").filter(line => line.indexOf("][e][") >= 0)
            const name = hlsl[shaderIndex].name
            // An OpenGL older than 3.3 (the VM's software Mesa, 3.0) can
            // neither create the textures mpv's hooks render into nor
            // compile their GLSL: its errors say nothing about the shader.
            if (/^([0-2]\.|3\.[0-2])/.test(glVersion) && errors.length > 0) {
                t.check("shader " + name, true, "SKIPPED OpenGL " + glVersion + " is older than 3.3 ("
                        + errors.length + " errors)")
                shaderSkips += 1
                shaderIndex += 1
                t.step = 2
                break
            }
            t.check("shader " + name, errors.length === 0, errors.slice(0, 3).join(" | "))
            // The picture with the shader, for a look (a grab costs frames).
            if (player.has_option("shader-grabs"))
                Tools.grab(t.outDir, "shader-" + shaderIndex)
            if (errors.length > 0)
                shaderFailures += 1
            shaderIndex += 1
            t.step = 2
            break
        }
        }
    }

    // `rvp --selftest=direct3d11` with `render.renderer` "direct3d11" in
    // the settings (Windows): D4's renderer; `=vulkan` with "vulkan"
    // (Windows, and Linux's X11 child window). mpv's gpu-next draws into the
    // native video window, which follows the video's place, stays disabled
    // (the pointer goes to RVP's window), gets holes for RVP's layers and
    // covers the screen in fullscreen. Windows reports the window in
    // physical pixels, Qt's X11 window in logical ones.
    property var videoWindow: ({})
    // mpv could not make its swapchain (Windows session 0, the VM): the
    // window is then placed but hidden, as without video.
    property bool noSwapchain: false
    function pixelRatio() {
        return Qt.platform.os === "windows" && host.screen ? host.screen.devicePixelRatio : 1
    }
    function windowMatches() {
        const r = player.video_rect
        const ratio = pixelRatio()
        videoWindow = JSON.parse(Tools.video_window_json())
        return videoWindow.exists && (videoWindow.visible || noSwapchain) && !videoWindow.enabled
            && near(videoWindow.x, r.x * ratio, 2) && near(videoWindow.y, r.y * ratio, 2)
            && near(videoWindow.width, r.width * ratio, 2) && near(videoWindow.height, r.height * ratio, 2)
    }
    function rendererTick() {
        const t = m12.t
        const s = t.status()
        switch (t.step) {
        case 0:
            if (Qt.platform.os !== "windows" && !Tools.native_video) {
                t.check("renderer_window", true,
                        "SKIPPED no native video window (Linux: the Vulkan renderer under X11)")
                t.finish()
                break
            }
            t.check("renderer_window", player.native_video && Tools.native_video,
                    "native " + player.native_video + " " + Tools.video_window_json())
            t.next()
            break
        case 1:
            t.waitFor("renderer_file_plays", () => s.loaded && s.time > 1, 20000,
                      () => "path " + s.path + " time " + s.time)
            break
        case 2: {
            const d = JSON.parse(player.diagnostics())
            const log = player.option("mpv-log")
            if (d.current_vo === null && Date.now() - t.stepStarted > 2000 && log !== ""
                    && Tools.read_file(log, 0).indexOf("Failed to create swapchain") >= 0) {
                noSwapchain = true
                t.check("renderer_mpv_window", windowMatches() && !videoWindow.visible,
                        "SKIPPED no Direct3D 11 swapchain in this session (Windows session 0); placed "
                        + JSON.stringify(videoWindow))
                t.check("renderer_gpu_next", true, "SKIPPED no swapchain")
                before = { time: s.time, at: Date.now() }
                t.next()
                break
            }
            // Windows names mpv's own window inside; Qt's X11 window says x11.
            if (t.waitFor("renderer_mpv_window", () => windowMatches()
                              && (videoWindow.child === "mpv" || videoWindow.child === "x11"), 5000,
                          () => JSON.stringify(videoWindow) + " video " + JSON.stringify(player.video_rect))) {
                t.check("renderer_gpu_next", d.current_vo === "gpu-next",
                        "vo " + d.current_vo + " hwdec " + d.hwdec_current + " display_fps " + d.display_fps)
                before = { time: s.time, at: Date.now() }
            }
            break
        }
        case 3:
            if (Date.now() - t.stepStarted < 2000)
                break
            t.check("renderer_plays_on", s.time > before.time + 1, before.time + " -> " + s.time)
            // RVP's playback information over the video: a hole.
            player.run_action("playback-info")
            t.next()
            break
        case 4:
            if (t.waitFor("renderer_hole", () => player.info_shown && windowMatches()
                              && videoWindow.region_pieces > 1, 3000,
                          () => "pieces " + videoWindow.region_pieces)) {
                player.run_action("playback-info")
            }
            break
        case 5:
            if (t.waitFor("renderer_hole_closes", () => !player.info_shown && windowMatches()
                              && videoWindow.region_pieces === 0, 3000,
                          () => "pieces " + videoWindow.region_pieces)) {
                player.run_action("volume-up")
            }
            break
        case 6:
            // Messages go to mpv's OSD there (Main.qml's osdText hides).
            if (t.waitFor("renderer_osd", () => s.osd !== "", 3000, () => "osd " + s.osd))
                setSetting("fit-window-to-video", false)
            break
        case 7:
            // GNOME maximizes a first window that covers most of the
            // screen, and a maximized window keeps its size.
            if (host.shownState !== Window.Windowed) {
                host.requestVisibility(Window.Windowed)
                break
            }
            if (!steady())
                break
            host.setGeometry(host.x, host.y, 900, 560)
            t.next()
            break
        case 8:
            t.waitFor("renderer_follows_resize", () => steady() && host.width === 900 && windowMatches(), 5000,
                      () => size() + " " + JSON.stringify(videoWindow))
            if (t.step === 9)
                player.run_action("toggle-fullscreen")
            break
        case 9: {
            const ratio = pixelRatio()
            if (t.waitFor("renderer_fullscreen", () => s.fullscreen && windowMatches()
                              && near(videoWindow.width, host.screen.width * ratio, 2), 5000,
                          () => JSON.stringify(videoWindow)))
                player.run_action("toggle-fullscreen")
            break
        }
        case 10:
            if (t.waitFor("renderer_fullscreen_back", () => !s.fullscreen && steady() && windowMatches(), 5000,
                          () => JSON.stringify(videoWindow))) {
                const d = JSON.parse(player.diagnostics())
                Tools.log("metric renderer_frame_drops=" + d.frame_drop_count + " vo_delayed="
                          + d.vo_delayed_frame_count + " hwdec=" + d.hwdec_current)
                t.finish()
            }
            break
        }
    }

    function tick() {
        const t = m12.t
        const s = t.status()
        switch (t.step) {
        case 0:
            setSetting("fit-window-to-video", false)
            images = t.outDir + "/m12-images"
            setSetting("image-folder", images)
            host.setGeometry(host.x, host.y, 1000, 700)
            t.next()
            break
        case 1:
            if (t.waitFor("m12_file_plays", () => s.loaded && s.video_width > 0 && s.time > 0.5, 20000,
                          () => "path " + s.path)) {
                player.run_action("window-custom")
            }
            break
        // The window's sizes (R1's Window Size menu).
        case 2:
            if (t.waitFor("window_custom_size", () => steady() && (near(host.width, 960, 2)
                                                                   || near(host.height, 600, 2)), 5000,
                          () => "size " + size()))
                player.run_action("window-minimum")
            break
        case 3:
            if (t.waitFor("window_minimum", () => steady() && atMinimum(), 5000,
                          () => size() + " minimum " + host.minimumWidth + "x" + host.minimumHeight))
                player.run_action("window-maximum")
            break
        case 4: {
            const a = area()
            // Wayland tells a program nothing of the desktop's panels: Qt's
            // area is the whole screen, and the compositor keeps the window
            // off GNOME's top bar.
            const panels = Qt.platform.pluginName === "wayland" ? 48 : 2
            if (t.waitFor("window_maximum_fills", () => steady() && (host.width >= a.width - panels
                                                                     || host.height >= a.height - panels),
                          5000, () => size() + " area " + a.width + "x" + a.height))
                player.run_action("window-desktop-1")
            break
        }
        case 5: {
            const a = area()
            const box = (v, whole) => v <= whole * 0.3 + 2
            // 30 % of the desktop, or the smallest window of the video's
            // shape when that box is smaller (a 1024x768 desktop with the
            // playlist docked).
            if (t.waitFor("window_desktop_size", () => steady() && (atMinimum()
                              || box(host.width, a.width) && box(host.height, a.height)
                                 && (host.width >= a.width * 0.3 - 2 || host.height >= a.height * 0.3 - 2)),
                          5000, () => size() + " area " + a.width + "x" + a.height)) {
                before = { width: host.width }
                player.run_action("window-larger")
            }
            break
        }
        case 6:
            if (t.waitFor("window_grows", () => steady() && host.width > before.width, 5000,
                          () => before.width + " -> " + host.width)) {
                before = { x: host.x }
                player.run_action("window-move-left")
            }
            break
        case 7:
            if (!moves()) {
                t.check("window_moves", true, "SKIPPED Wayland places windows itself")
                t.next()
                break
            }
            if (t.waitFor("window_moves", () => host.x === before.x - 20 || host.x === area().x, 3000,
                          () => before.x + " -> " + host.x))
                player.run_action("window-top-left")
            break
        case 8:
            // The size dialog opens once (this step on Wayland, which
            // skips the moves; step 9 polls until it is open).
            if (!moves()) {
                player.run_action("window-custom-dialog")
                t.next()
                break
            }
            if (t.waitFor("window_corner", () => host.x === area().x && host.y === area().y, 3000,
                          () => host.x + "," + host.y + " area " + area().x + "," + area().y))
                player.run_action("window-custom-dialog")
            break
        case 9:
            // 860x540: no earlier step leaves the window near it (on a
            // 2560x1440 screen "larger" gave 801x475, already "near"
            // 800x500, and step 10 passed before the answer applied).
            // Each request counts as a change, so steady() waits for it.
            if (t.waitFor("window_size_dialog_opens", () => dialogs() && dialogs().current
                              && dialogs().current.objectName === "inputDialog" && dialogs().current.opened,
                          3000)) {
                dialogs().current.close()
                dialogs().answer("860x540")
                m12.geometryChanged = Date.now()
            }
            break
        case 10:
            if (t.waitFor("window_size_dialog_applies", () => steady() && (near(host.width, 860, 2)
                                                                           || near(host.height, 540, 2)), 5000,
                          () => "size " + size()))
                player.run_action("window-control")
            break
        case 11:
            if (t.waitFor("window_control_dialog_opens", () => dialogs().current
                              && dialogs().current.objectName === "windowDialog" && dialogs().current.opened,
                          3000)) {
                dialogs().current.close()
                host.placeWindow(720, 480, area().x + 10, area().y + 10)
                m12.geometryChanged = Date.now()
            }
            break
        case 12:
            // The window then takes the video's shape: one side stays.
            if (t.waitFor("window_control_places", () => steady()
                              && (near(host.width, 720, 2) || near(host.height, 480, 2))
                              && (!moves() || host.x === area().x + 10), 5000,
                          () => size() + " at " + host.x)) {
                setSetting("on-top", "fullscreen-playing")
                before = { screen: host.screen.name }
                player.run_action("fullscreen-other-display")
            }
            break
        // Fullscreen on another display (the next one; the VM has one), and
        // staying on top while playing in fullscreen. Wayland gets the
        // display through the fullscreen request (the window's screen).
        case 13: {
            const screens = Qt.application.screens
            const apart = screens.length > 1 && screens.some(other => other.virtualX !== screens[0].virtualX
                                                                 || other.virtualY !== screens[0].virtualY)
            t.waitFor("fullscreen_other_display", () => host.shownState === Window.FullScreen
                          && s.fullscreen && s.on_top && (!apart || host.screen.name !== before.screen), 5000,
                      () => "visibility " + host.shownState + " on_top " + s.on_top + " screen " + before.screen
                            + " -> " + host.screen.name)
            break
        }
        case 14:
            if (host.settled("fullscreen_other"))
                player.run_action("fullscreen-other-display")
            break
        case 15:
            if (t.waitFor("fullscreen_other_display_back", () => host.shownState === Window.Windowed
                              && !s.fullscreen && !s.on_top, 5000,
                          () => "visibility " + host.shownState + " on_top " + s.on_top)) {
                setSetting("on-top", "never")
                setSetting("image-format", "bmp")
                player.run_action("save-frame")
            }
            break
        // Capture: BMP through Qt, the screen frame through mpv.
        case 16:
            if (t.waitFor("capture_bmp_saved", () => saved(s) !== "", 5000, () => "osd " + s.osd)) {
                const info = JSON.parse(Tools.image_info(images + "/" + saved(s)))
                t.check("capture_bmp", info.format === "bmp" && info.width === s.video_width,
                        saved(s) + " " + JSON.stringify(info))
                lastSaved = saved(s)
                setSetting("image-format", "png")
                player.run_action("save-screen")
            }
            break
        case 17:
            if (t.waitFor("capture_screen_saved", () => saved(s) !== "" && saved(s) !== lastSaved, 5000,
                          () => "osd " + s.osd)) {
                const info = JSON.parse(Tools.image_info(images + "/" + saved(s)))
                // The picture as shown: the video area's size.
                const rect = player.video_rect
                t.check("capture_screen_frame", info.format === "png" && info.width > s.video_width
                            && near(info.width, rect.width, 2),
                        saved(s) + " " + JSON.stringify(info) + " video area " + rect.width)
                player.run_action("copy-frame")
            }
            break
        case 18:
            if (t.waitFor("capture_clipboard_copied", () => s.osd === "Copied the frame to the clipboard",
                          5000, () => "osd " + s.osd)) {
                const info = JSON.parse(Tools.clipboard_image_info())
                t.check("capture_clipboard", info.width === s.video_width && info.height > 0,
                        JSON.stringify(info))
                filesBefore = files().length
                setSetting("capture.interval", 0.5)
                setSetting("capture.count", 3)
                player.run_action("consecutive-images")
            }
            break
        case 19: {
            // Capture Consecutive Images through its dialog: the slider
            // starts at the setting, and the stop picked is the interval
            // (a typed "0,5" once became 0 s, then 0.1 s).
            const d = dialogs()
            if (!consecutiveAnswered) {
                const opened = d !== null && d.current !== null
                    && d.current.objectName === "consecutiveDialog" && d.current.opened
                if (!opened && Date.now() - t.stepStarted < 5000)
                    break
                consecutiveAnswered = true
                t.check("consecutive_dialog_interval", opened && d.consecutiveInterval.seconds === 0.5,
                        opened ? "slider " + d.consecutiveInterval.seconds : "no dialog")
                if (opened) {
                    d.consecutiveInterval.pick(0.2)
                    d.current.accept()
                } else {
                    setSetting("capture.interval", 0.2)
                    player.run_action("consecutive-toggle")
                }
                break
            }
            // The images, not the notice: a later one may replace it.
            t.waitFor("capture_consecutive", () => files().length === filesBefore + 3
                          && JSON.parse(player.settings_view(false)).settings.capture.interval === 0.2, 8000,
                      () => (files().length - filesBefore) + " images, interval "
                          + JSON.parse(player.settings_view(false)).settings.capture.interval + ", osd " + s.osd)
            break
        }
        case 20:
            player.run_action("thumbnail-image")
            t.next()
            break
        case 21:
            if (t.waitFor("thumbnail_dialog_opens", () => dialogs().current
                              && dialogs().current.objectName === "sheetDialog" && dialogs().current.opened,
                          3000)) {
                dialogs().current.close()
                dialogs().answer(JSON.stringify({ columns: 3, rows: 2, width: 640, info: true,
                                                  times: true, exact: false }))
            }
            break
        case 22:
            if (t.waitFor("thumbnail_image_saved", () => (s.osd || "").startsWith("Saved the thumbnail image "),
                          20000, () => "osd " + s.osd)) {
                const name = s.osd.substring("Saved the thumbnail image ".length)
                const info = JSON.parse(Tools.image_info(images + "/" + name))
                // 640 wide: three or four lines of information (with the
                // audio's) over two rows of three 4:3 pictures 208 wide
                // (sheet_layout's geometry: gaps of 4, lines of 14).
                const rows = 4 + 2 * (Math.round(208 * 3 / 4) + 4)
                t.check("thumbnail_image", info.format === "png" && info.width === 640
                            && (info.height === 3 * 14 + 8 + rows || info.height === 4 * 14 + 8 + rows),
                        name + " " + JSON.stringify(info))
                player.key(Qt.Key_F5, 0)
            }
            break
        // The settings window: PotPlayer's tree, the group's pages as tabs.
        case 23: {
            const loader = host.settingsWindow()
            // At the width the owner's window had when its arrows went
            // missing (848 px, the Ubuntu boot run), or its least.
            const narrow = loader ? Math.max(848, loader.minimumWidth) : 848
            if (loader && loader.visible && loader.width !== narrow)
                loader.width = narrow
            if (!t.waitFor("settings_open_m12", () => loader && loader.visible && loader.width === narrow
                               && Date.now() - t.stepStarted > 500, 3000, () => "width " + (loader ? loader.width : 0)))
                break
            loader.showKey("capture")
            const keys = loader.tabKeys
            // By the group's page: its title is in the interface's language.
            t.check("settings_tree_tabs", loader.currentGroup.page === "video" && keys[0] === "video"
                        && keys.indexOf("capture") >= 0 && loader.rows.some(r => r.key === "capture"),
                    loader.currentGroup.title + ": " + keys.join(","))
            // Tabs that do not fit show two arrows, which move the row by a
            // tab each way; tabs that fit show none. The row goes back to
            // its start first (it follows the chosen page on its own).
            const shown = loader.tabScroll()
            if (shown.overflows) {
                for (let i = 0; i < keys.length && loader.tabScroll().x > 0; ++i)
                    loader.scrollTabs(-1)
                const start = loader.tabScroll().x
                loader.scrollTabs(1)
                const right = loader.tabScroll().x
                loader.scrollTabs(-1)
                const left = loader.tabScroll().x
                // The arrows show, inside the window (the owner saw none:
                // the row reached past the window's edge).
                // The tabs drawn inside their row only (they showed over the
                // search field and under the arrows); a picture for a look.
                t.check("settings_tab_arrows", start === 0 && right > start && left < right
                            && shown.arrows && shown.arrowsEnd <= shown.window + 1 && shown.clip,
                        "x " + shown.x + ", " + start + " -> " + right + " -> " + left
                        + " " + JSON.stringify(shown))
                loader.scrollTabs(1)
                Tools.grab(t.outDir, "settings-tabs")
            } else {
                t.check("settings_tab_arrows", true, "the tabs fit: no arrows")
            }
            loader.close()
            break
        }
        // A maximized window goes to fullscreen and back to maximized; on
        // Windows RVP itself does both (Tools.cover_screen), and restored,
        // the window has the place it had before it was maximized.
        case 24:
            if (Qt.platform.os !== "windows") {
                t.finish()
                break
            }
            before = { x: host.x, y: host.y, width: host.width, height: host.height }
            host.requestVisibility(Window.Maximized)
            t.next()
            break
        case 25:
            if (t.waitFor("window_maximized", () => host.shownState === Window.Maximized, 3000,
                          () => "visibility " + host.shownState))
                player.run_action("toggle-fullscreen")
            break
        case 26:
            if (t.waitFor("fullscreen_from_maximized", () => host.isFullscreen && s.fullscreen && host.covering
                              && host.height >= host.screen.height, 3000,
                          () => "visibility " + host.shownState + " " + size()))
                player.run_action("toggle-fullscreen")
            break
        case 27:
            if (t.waitFor("fullscreen_back_to_maximized", () => host.shownState === Window.Maximized
                              && !s.fullscreen && host.height <= host.screen.height, 3000,
                          () => "visibility " + host.shownState + " " + size()))
                host.requestVisibility(Window.Windowed)
            break
        case 28:
            t.waitFor("maximized_back_to_the_window", () => host.shownState === Window.Windowed
                          && host.x === before.x && host.y === before.y && host.width === before.width
                          && host.height === before.height, 3000,
                      () => size() + " at " + host.x + "," + host.y + " before " + JSON.stringify(before))
            break
        // Fullscreen left with no place to go back to: the window's screen
        // is gone (here: it stood where none is), or it was minimized. It
        // comes back onto a screen. In the test VM's session 0 Windows
        // does not really minimize it.
        case 29:
            host.setGeometry(-6000, before.y, before.width, before.height)
            t.next()
            break
        case 30:
            if (t.waitFor("window_on_no_screen", () => host.x === -6000, 3000, () => size() + " at " + host.x + "," + host.y))
                player.run_action("toggle-fullscreen")
            break
        case 31:
            if (t.waitFor("fullscreen_from_no_screen", () => host.isFullscreen && s.fullscreen && host.covering, 3000,
                          () => "visibility " + host.shownState + " " + size() + " at " + host.x + "," + host.y))
                player.run_action("toggle-fullscreen")
            break
        case 32:
            if (t.waitFor("back_onto_a_screen", () => host.shownState === Window.Windowed && !s.fullscreen
                              && onAScreen(), 3000,
                          () => size() + " at " + host.x + "," + host.y))
                host.setGeometry(before.x, before.y, before.width, before.height)
            break
        case 33:
            if (t.waitFor("window_put_back", () => host.x === before.x && host.width === before.width, 3000,
                          () => size() + " at " + host.x + "," + host.y))
                player.run_action("minimize")
            break
        case 34:
            if (t.waitFor("window_minimized", () => host.shownState === Window.Minimized, 3000,
                          () => "visibility " + host.shownState))
                player.run_action("toggle-fullscreen")
            break
        case 35:
            if (t.waitFor("fullscreen_from_minimized", () => host.isFullscreen && s.fullscreen && host.covering, 3000,
                          () => "visibility " + host.shownState + " " + size() + " at " + host.x + "," + host.y))
                player.run_action("toggle-fullscreen")
            break
        case 36:
            t.waitFor("minimized_back_to_the_window", () => host.shownState === Window.Windowed && !s.fullscreen
                          && onAScreen() && host.width === before.width && host.height === before.height, 3000,
                      () => size() + " at " + host.x + "," + host.y + " before " + JSON.stringify(before))
            break
        case 37:
            t.finish()
            break
        }
    }
}

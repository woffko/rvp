// The import of PotPlayer's settings (M20, `rvp --selftest=m20`), loaded by
// Main.qml's self-test: the window opened from the settings window, what it
// lists, Import and Undo Import. --potplayer-file=FILE takes the settings
// from a file (testdata/settings/potplayer.reg, whose values are checked);
// without it they are the registry's (the Windows test VM only: the values
// stay in the test's own settings folder either way).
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
    // The settings window's Loader.
    required property var settings

    property var importer: null
    property string before: ""
    // Which groups show their rows.
    property var open: ({})

    // Some ticks for a window to show what changed.
    property int ticks: 0
    function settled() {
        ticks = (ticks + 1) % 8
        return ticks === 0
    }
    // The settings in force; the presets apart, one of which the import adds.
    function now() {
        const s = JSON.parse(player.settings_view(false)).settings
        const presets = s.presets.list.map(p => p.name)
        delete s.presets
        return { settings: s, presets: presets, text: JSON.stringify(s) }
    }
    function kinds() {
        const count = {}
        for (const row of importer.rows)
            count[row.kind] = (count[row.kind] || 0) + 1
        return JSON.stringify(count)
    }

    function tick() {
        const t = test.t
        const s = t.status()
        const file = player.option("potplayer-file")
        switch (t.step) {
        case 0:
            t.waitFor("m20_file_plays", () => s.loaded && s.time > 0.5, 20000)
            break
        case 1:
            settings.active = true
            settings.item.begin("playback")
            importer = settings.item.openPotPlayerImport()
            before = now().text
            if (file !== "")
                importer.read(file)
            t.check("m20_window_opens", importer.visible, importer.title)
            t.next()
            break
        case 2:
            t.check("m20_settings_are_read", importer.source !== "" && importer.view.groups.length > 0,
                    importer.source + ": " + importer.view.groups.length + " groups, " + importer.view.left_out.length
                    + " left out, " + importer.view.same + " the same; " + importer.notice)
            t.check("m20_defaults_wait_for_the_user", importer.chosen["defaults"] !== true
                    && importer.chosenGroups.length > 0, importer.chosenGroups.join(" "))
            t.check("m20_nothing_changes_before_import", now().text === before, "")
            open = { left: true }
            for (const group of importer.view.groups)
                open[group.group] = true
            importer.open = open
            // Every row has a name and a value to show.
            const bare = importer.rows.filter(r => (r.kind === "change" || r.kind === "out") && (!r.name || !r.value))
            t.check("m20_rows_have_words", bare.length === 0, kinds() + " " + JSON.stringify(bare.slice(0, 3)))
            // What the user changed, to compare by eye with PotPlayer's pages.
            open.defaults = false
            importer.open = Object.assign({}, open)
            for (const r of importer.rows.filter(r => r.kind === "change" || r.kind === "out"))
                Tools.log("import " + (r.heading ? r.heading + " > " : "") + r.name + ": "
                          + (r.old ? r.old + " -> " : "") + r.value)
            importer.open = { defaults: true }
            t.next()
            break
        case 3:
            if (!settled())
                break
            // PotPlayer's defaults, then what the user changed.
            Tools.grab(t.outDir, "m20-defaults")
            importer.open = open
            t.next()
            break
        case 4:
            if (!settled())
                break
            Tools.grab(t.outDir, "m20-list")
            importer.importChosen()
            t.next()
            break
        case 5: {
            const after = now()
            t.check("m20_import_changes_settings", after.text !== before, importer.notice)
            t.check("m20_settings_before_are_a_preset", after.presets.indexOf("Before PotPlayer import") >= 0,
                    after.presets.join(", "))
            t.check("m20_nothing_left_to_import", importer.chosenGroups.length === 0, importer.chosenGroups.join(" "))
            if (file !== "") {
                const v = after.settings
                t.check("m20_values", v.repeat === "album" && v["seek-seconds"][0] === 10 && v.playback["speed-step"] === 0.2
                        && v.equalizer.enabled && v.equalizer.preset === "Club" && v.mouse["left-click"] === ""
                        && v.mouse["wheel-up"] === "seek-forward-short" && v.keys["Ctrl+H"] === "play-pause"
                        && v.window["open-scale"] === 1.5 && v.playlist["no-duplicates"] && v.osd["h-align"] === "right"
                        && v.color.brightness === -25 && v.deinterlace === "off" && v.effects.indexOf("levels") >= 0,
                        JSON.stringify([v.repeat, v["seek-seconds"], v.playback["speed-step"], v.equalizer.preset, v.mouse, v.keys,
                                        v.window["open-scale"], v.osd["h-align"], v.color, v.deinterlace, v.effects]))
                t.check("m20_what_has_no_counterpart_is_told", importer.view.left_out.length === 5,
                        JSON.stringify(importer.view.left_out.map(l => l.name.text + ": " + l.reason)))
            }
            t.next()
            break
        }
        case 6:
            if (!settled())
                break
            Tools.grab(t.outDir, "m20-imported")
            importer.undo()
            t.check("m20_undo_puts_everything_back", now().text === before, importer.notice)
            t.check("m20_one_undo", importer.view.undo !== true, "")
            importer.close()
            settings.item.close()
            if (file === "") {
                // The window the first start opens.
                const offered = host.offerImport()
                t.check("m20_first_start_offers_it", offered.visible && offered.view.groups.length > 0, offered.source)
                offered.close()
            }
            t.next()
            break
        default:
            t.check("m20_still_plays", t.status().loaded, "")
            t.finish()
        }
    }
}

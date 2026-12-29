// The menus, loaded on first use: PotPlayer's context menu, the playlist
// panel's menu and the skin's menus, built from Player.menu_json
// (rvp_app::menu) each time one opens, so the keys bound now and RVP's
// check marks show. Items run Player.run_menu_command. Only the top level
// is built at once; a submenu gets its items when it first opens, so a
// right click during playback stays short (building all of PotPlayer's
// tree at once held the GUI thread long enough to drop video frames).
// A menu is kept with its window for the next time and only brought up to
// date (`refresh`): a window made anew at each opening, with a graphics
// context of its own, held the GUI thread for 0.2 to 0.4 s after the menu
// showed (an Intel laptop, 2026-12-26).
// Skins > Context Menu Style (M14): the system's own menus, the skin's
// colours or dark ones, a transparency and a size (Player.menu_look_json).
// On Windows all menus are drawn in one window of theirs (`sheet`),
// transparent where none is: with a window and a graphics context for
// each, the context menu and its submenus took 230 MB, so 60 MB
// (2026-12-26). Elsewhere a menu is a window of
// its own: a Wayland program does not learn where its windows are, and
// without a compositor nothing is transparent. While the main window
// covers its screen (Main.qml's popupsInside) menus are drawn in the main
// window, and the system's menus give way to Qt's: a window over a
// fullscreen OpenGL window made the screen blink.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Rvp
import RvpNative

Item {
    id: holder
    required property Player player
    // --log-geometry: list the windows once the menu's window is mapped.
    property bool logWindows: false
    // The menu built last (self-test).
    property Menu current: null
    // The menus kept by kind, those drawn in the main window apart from
    // those in windows of their own, each { menu, styled }; only `drop` and
    // `build` destroy them.
    property var kept: ({})
    // When a menu last began to close (Date.now()).
    property real closedAt: 0
    // How the menus look, read as one opens.
    property var look: ({})
    // Whether the menu built last is drawn in the main window (set as it
    // is built, for all its submenus): the main window covers its screen
    // and is the one in use, not the control panel or a skin's window.
    property bool inside: false
    readonly property bool nativeMenus: look.native === true && !inside
    // Whether the menus share one window (`sheet`).
    readonly property bool oneWindow: Qt.platform.os === "windows"
    // The colours RVP draws with: the skin's style, or dark ones while the
    // system is dark; none keeps Qt's style.
    readonly property var colors: look.colors ? look.colors
        : look.dark === true && Qt.styleHints.colorScheme === Qt.ColorScheme.Dark
          ? { back: "#262628", border: "#3c3c40", text: "#ececf0", selectedText: "#ffffff",
              selectedBack: "#3a5f96", dimText: "#7c7c84", line: "#46464c" }
          : null
    // The colours of the menus made with them (`styled`): the last ones
    // set, so that a kept menu never finds none.
    property var drawnColors: null
    readonly property real basePoint: Qt.application.font.pointSize > 0 ? Qt.application.font.pointSize : 9
    // The height a menu may take: its screen's, less the taskbar's where
    // the desktop says so.
    readonly property real screenRoom: oneWindow && !inside && sheet.height >= 200 ? sheet.height
        : Math.max(200, Math.min(Screen.height, Screen.desktopAvailableHeight))

    // Whether a press now belongs to a menu: one is open (or fading out),
    // or one began to close a moment ago. Qt closes a menu on a press
    // outside it and lets the press go on to the window beneath, where a
    // click on the video paused; PotPlayer's menus keep that click, so the
    // windows ignore such a press and its release (owner, 2026-10-16).
    function swallowsPress() {
        return !warming && ((current !== null && current.visible) || Date.now() - closedAt < 250)
    }
    function closing() {
        if (!warming)
            closedAt = Date.now()
    }

    component MarkStroke: Rectangle {
        antialiasing: true
        transformOrigin: Item.Left
    }
    // An entry's check mark, drawn: the menu's font has no "✓", and Qt then
    // reads every font installed to find one, which held the GUI thread for
    // 0.7 to 1.2 s at the first marked entry (2026-12-26).
    component Mark: Item {
        id: markItem
        // As Entry's `mark`: a place without a mark for 0, none for -1.
        property int mark: -1
        property color color
        property real size: 12
        visible: mark >= 0
        implicitWidth: size
        implicitHeight: size
        Loader {
            active: markItem.mark === 1
            sourceComponent: Item {
                MarkStroke {
                    height: Math.max(1.5, markItem.size * 0.13)
                    color: markItem.color
                    x: markItem.size * 0.08
                    y: markItem.size * 0.52 - height / 2
                    width: markItem.size * 0.42
                    rotation: 45
                }
                MarkStroke {
                    height: Math.max(1.5, markItem.size * 0.13)
                    color: markItem.color
                    x: markItem.size * 0.34
                    y: markItem.size * 0.82 - height / 2
                    width: markItem.size * 0.82
                    rotation: -50
                }
            }
        }
    }

    component Entry: MenuItem {
        id: entry
        property string label
        property string commandId
        property string shortcut
        // -1: no check mark; 0 off; 1 on.
        property int mark: -1
        // "&" in PotPlayer's texts is a character, not a mnemonic. The
        // system's menus show the key after a tab and their own marks.
        text: label.replace(/&/g, "&&") + (holder.nativeMenus && shortcut !== "" ? "\t" + shortcut : "")
        checkable: holder.nativeMenus && mark >= 0
        checked: mark === 1
        enabled: commandId !== ""
        onTriggered: holder.player.run_menu_command(commandId)
        contentItem: RowLayout {
            spacing: 6
            Mark {
                mark: entry.mark
                color: entryLabel.color
                size: entryLabel.font.pixelSize
                opacity: entryLabel.opacity
            }
            Label {
                id: entryLabel
                textFormat: Text.PlainText
                text: entry.label
                opacity: entry.enabled ? 1 : 0.5
                elide: Text.ElideRight
                Layout.fillWidth: true
            }
            Label {
                textFormat: Text.PlainText
                text: entry.shortcut
                opacity: 0.7
                Layout.leftMargin: 18
            }
        }
    }

    // An item in the skin's or the dark colours.
    component StyledEntry: Entry {
        id: styled
        readonly property var c: holder.drawnColors
        background: Rectangle {
            color: styled.highlighted && styled.enabled ? styled.c.selectedBack : "transparent"
        }
        contentItem: RowLayout {
            spacing: 6
            Mark {
                mark: styled.mark
                color: styledLabel.color
                size: styledLabel.font.pixelSize
            }
            Label {
                id: styledLabel
                textFormat: Text.PlainText
                text: styled.label
                color: !styled.enabled ? styled.c.dimText : styled.highlighted ? styled.c.selectedText : styled.c.text
                elide: Text.ElideRight
                Layout.fillWidth: true
            }
            Label {
                textFormat: Text.PlainText
                text: styled.shortcut
                color: styled.highlighted ? styled.c.selectedText : styled.c.dimText
                Layout.leftMargin: 18
            }
        }
    }
    // A submenu's entry, which shows its title as written: `fill` doubles
    // a title's "&" for the system's menus and the item's mnemonic, and
    // Qt's own label would also take markup in a menu file's title.
    component SubEntry: MenuItem {
        id: subEntry
        contentItem: Label {
            textFormat: Text.PlainText
            text: subEntry.text.replace(/&&/g, "&")
            opacity: subEntry.enabled ? 1 : 0.5
            elide: Text.ElideRight
            rightPadding: subEntry.arrow ? subEntry.arrow.width + subEntry.spacing : 0
        }
    }
    // A submenu's entry in those colours.
    component StyledSubEntry: MenuItem {
        id: sub
        readonly property var c: holder.drawnColors
        background: Rectangle {
            color: sub.highlighted ? sub.c.selectedBack : "transparent"
        }
        contentItem: Label {
            textFormat: Text.PlainText
            text: sub.text.replace(/&&/g, "&")
            color: sub.highlighted ? sub.c.selectedText : sub.c.text
            elide: Text.ElideRight
        }
    }

    Component {
        id: menuComponent
        Menu {
            id: submenu
            // Whether it is drawn in a window that is there (the main one
            // or `sheet`), not in one of its own.
            property bool drawnInside: false
            popupType: holder.nativeMenus ? Popup.Native : drawnInside ? Popup.Item : Popup.Window
            opacity: holder.look.opacity > 0 ? holder.look.opacity : 1
            font.pointSize: holder.basePoint * (holder.look.scale > 0 ? holder.look.scale : 1)
            // Qt's Menu keeps its background's width (200 pixels) whatever
            // its items need, so long labels ran into their shortcuts with
            // Ubuntu's fonts: take the widest item's width.
            width: {
                let widest = 0
                for (let i = 0; i < count; ++i) {
                    const item = itemAt(i)
                    if (item)
                        widest = Math.max(widest, item.implicitWidth)
                }
                return Math.max(implicitBackgroundWidth, widest + leftPadding + rightPadding)
            }
            // A menu taller than the screen scrolls (Qt's Menu does once it
            // is shorter than its items): on the Windows VM's 768-pixel
            // screen the context menu's window grew past it and cut off its
            // last items. The window takes the implicit height (Qt's own
            // formula, capped), not `height`.
            implicitHeight: Math.min(Math.max(implicitBackgroundHeight + topInset + bottomInset,
                                              contentHeight + topPadding + bottomPadding),
                                     holder.screenRoom)
            // No opening animation: PotPlayer's menus have none.
            enter: Transition {}
            // The menu's window is the menu itself: no shadow outside it.
            // Windows' style draws one in negative insets (32 pixels at
            // each side), and Qt 6.10 makes a submenu's window as tall as
            // the menu without them while the menu sits 32 pixels down in
            // it, so a submenu's last items lay below its window: a file's
            // audio tracks under "Select Audio Stream" (the owner's log of
            // 2026-11-24: "Select Audio Stream" 214 pixels tall in a window
            // of 214, the top menu's 907 in one of 971).
            topInset: 0
            bottomInset: 0
            leftInset: 0
            rightInset: 0
            background: Rectangle {
                implicitWidth: 200
                implicitHeight: 30
                color: submenu.palette.window
                border.color: submenu.palette.mid
                radius: 4
            }
            delegate: SubEntry {}
            // What it is to show (JSON) once it opens; null: it does.
            property var pending: null
            onAboutToShow: holder.fillPending(submenu)
            onAboutToHide: holder.closing()
            onOpened: holder.logSize(submenu)
            onClosed: holder.closed(submenu)
        }
    }
    // The same menu in the skin's or the dark colours.
    Component {
        id: styledMenuComponent
        Menu {
            id: styledMenu
            property bool drawnInside: false
            popupType: drawnInside ? Popup.Item : Popup.Window
            opacity: holder.look.opacity > 0 ? holder.look.opacity : 1
            font.pointSize: holder.basePoint * (holder.look.scale > 0 ? holder.look.scale : 1)
            width: {
                let widest = 0
                for (let i = 0; i < count; ++i) {
                    const item = itemAt(i)
                    if (item)
                        widest = Math.max(widest, item.implicitWidth)
                }
                return Math.max(implicitBackgroundWidth, widest + leftPadding + rightPadding)
            }
            background: Rectangle {
                implicitWidth: 200
                color: holder.drawnColors.back
                border.color: holder.drawnColors.border
            }
            delegate: StyledSubEntry {}
            implicitHeight: Math.min(Math.max(implicitBackgroundHeight + topInset + bottomInset,
                                              contentHeight + topPadding + bottomPadding),
                                     holder.screenRoom)
            enter: Transition {}
            // As the plain menu's: no shadow insets.
            topInset: 0
            bottomInset: 0
            leftInset: 0
            rightInset: 0
            property var pending: null
            onAboutToShow: holder.fillPending(styledMenu)
            onAboutToHide: holder.closing()
            onOpened: holder.logSize(styledMenu)
            onClosed: holder.closed(styledMenu)
        }
    }
    Component {
        id: styledEntryComponent
        StyledEntry {}
    }
    Component {
        id: styledSeparatorComponent
        MenuSeparator {
            contentItem: Rectangle {
                implicitHeight: 1
                color: holder.drawnColors.line
            }
        }
    }
    Component {
        id: entryComponent
        Entry {}
    }
    Component {
        id: separatorComponent
        MenuSeparator {}
    }

    function fill(menu, items) {
        const styled = holder.colors !== null && !holder.nativeMenus
        let before = Date.now()
        for (const item of items) {
            const now = Date.now()
            if (now - before >= 20)
                holder.player.log_debug("menu: an item took " + (now - before) + " ms, before \"" + item.label + "\"")
            before = now
            if (item.separator) {
                // Items belong to the menu's list, which deletes them with it.
                menu.addItem((styled ? styledSeparatorComponent : separatorComponent).createObject(menu.contentItem))
            } else if (item.children.length > 0) {
                menu.addMenu((styled ? styledMenuComponent : menuComponent).createObject(menu, {
                    title: Tools.tr_menu(item.label).replace(/&/g, "&&"), pending: item.children,
                    drawnInside: menu.drawnInside
                }))
            } else {
                menu.addItem((styled ? styledEntryComponent : entryComponent).createObject(menu.contentItem, {
                    label: Tools.tr_menu(item.label), commandId: item.id, shortcut: item.shortcut, mark: item.checked
                }))
            }
        }
        stage("items")
        // The list lays its new items out now, so the menu's height (its
        // window's) counts them all before it shows.
        if (menu.contentItem && typeof menu.contentItem.forceLayout === "function")
            menu.contentItem.forceLayout()
    }

    // Whether `menu` holds the same kinds of items in the same places as
    // `items` (JSON).
    function sameShape(menu, items) {
        if (menu.count !== items.length)
            return false
        for (let i = 0; i < items.length; ++i) {
            const submenu = menu.menuAt(i) !== null
            const entry = !submenu && menu.itemAt(i).commandId !== undefined
            if (submenu !== (!items[i].separator && items[i].children.length > 0)
                || entry !== (!items[i].separator && items[i].children.length === 0))
                return false
        }
        return true
    }

    // Brings a menu up to date with `items` (JSON): its items' texts, keys
    // and marks where the same kinds of items stay, all of them anew where
    // not. Its submenus follow when they open.
    function refresh(menu, items) {
        if (!sameShape(menu, items)) {
            for (let i = menu.count - 1; i >= 0; --i) {
                const submenu = menu.menuAt(i)
                if (submenu !== null)
                    menu.removeMenu(submenu)
                else
                    menu.removeItem(menu.itemAt(i))
            }
            fill(menu, items)
            return
        }
        for (let i = 0; i < items.length; ++i) {
            const item = items[i]
            if (item.separator)
                continue
            if (item.children.length > 0) {
                const submenu = menu.menuAt(i)
                submenu.title = Tools.tr_menu(item.label).replace(/&/g, "&&")
                submenu.pending = item.children
            } else {
                const entry = menu.itemAt(i)
                entry.label = Tools.tr_menu(item.label)
                entry.commandId = item.id
                entry.shortcut = item.shortcut
                entry.mark = item.checked
            }
        }
        // A menu taller than the screen starts at its top again.
        if (menu.contentItem && typeof menu.contentItem.positionViewAtBeginning === "function")
            menu.contentItem.positionViewAtBeginning()
        stage("brought up to date")
    }

    // Lets the kept menus go, with their windows (the self-test too).
    function drop() {
        sheet.visible = false
        for (const kind in kept)
            kept[kind].menu.destroy()
        kept = ({})
        current = null
    }
    // When the menu that opens was asked for, and how long its parts took
    // so far (the log at Debug).
    property real askedAt: 0
    property real stageAt: 0
    property string stages: ""
    function startStages() {
        askedAt = stageAt = Date.now()
        stages = ""
    }
    function stage(name) {
        const now = Date.now()
        stages += name + " " + (now - stageAt) + ", "
        stageAt = now
    }
    // A menu's size as it opened, in the log at Debug: whether its window
    // holds all its items, and how long it took.
    function logSize(menu) {
        if (holder.player === null || holder.warming)
            return
        const list = menu.contentItem
        const shown = list ? list.Window.window : null
        holder.player.log_debug("menu \"" + menu.title + "\": " + menu.count + " items, height " + Math.round(menu.height)
                                + " (implicit " + Math.round(menu.implicitHeight) + "), list "
                                + (list ? Math.round(list.height) + " of " + Math.round(list.contentHeight) : "none")
                                + ", insets " + menu.topInset + "/" + menu.bottomInset
                                + (holder.inside ? ", in the main window" : "")
                                + ", window " + (shown ? Math.round(shown.x) + "," + Math.round(shown.y) + " "
                                                 + Math.round(shown.width) + "x" + Math.round(shown.height) : "none")
                                + ", menu at " + Math.round(menu.x) + "," + Math.round(menu.y)
                                + ", main window " + Math.round(holder.Window.height)
                                + ", screen room " + Math.round(holder.screenRoom)
                                + "; took " + (Date.now() - askedAt) + " ms (" + stages + "shown "
                                + (Date.now() - stageAt) + ")")
    }
    function fillPending(menu) {
        // The menu that opens itself has its items from `build`.
        if (menu.pending === null)
            return
        startStages()
        const items = menu.pending
        menu.pending = null
        refresh(menu, items)
        stage("laid out")
    }

    // Builds the menu of `kind` ("context", "playlist" or "skin"), in the
    // look the settings give, or in `look` (the self-test's colours).
    function build(kind, look) {
        startStages()
        if (holder.warming)
            warmEnd.end()
        if (holder.current)
            holder.current.close()
        const window = holder.Window.window
        const inside = window !== null && window.popupsInside === true && holder.Window.active
        const newLook = look !== undefined ? look : JSON.parse(holder.player.menu_look_json())
        // None is kept over a change to the system's menus or from them,
        // nor a system's one.
        if (holder.nativeMenus || (newLook.native === true && !inside))
            drop()
        holder.inside = inside
        holder.look = newLook
        const styled = holder.colors !== null && !holder.nativeMenus
        if (styled)
            holder.drawnColors = holder.colors
        stage("the last one's end and the look")
        const drawnInside = inside || (oneWindow && !nativeMenus)
        const key = kind + (inside && !oneWindow ? ", inside" : "")
        if (kept[key] !== undefined && kept[key].styled !== styled) {
            kept[key].menu.destroy()
            delete kept[key]
        }
        const old = kept[key]
        const menu = old !== undefined ? old.menu
            : (styled ? styledMenuComponent : menuComponent).createObject(holder, { drawnInside: drawnInside })
        menu.parent = drawnInside && !inside ? sheetRoom : holder
        kept[key] = { menu: menu, styled: styled }
        stage(old !== undefined ? "kept" : "made")
        const items = JSON.parse(holder.player.menu_json(kind))
        stage("listed")
        refresh(menu, items)
        stage("laid out")
        holder.current = menu
        return menu
    }

    // The window all menus are drawn in on Windows, but for those in the
    // main window; it shows while a menu is open.
    Window {
        id: sheet
        // Made ready, it takes neither keys nor presses.
        flags: (holder.warming ? Qt.ToolTip | Qt.WindowTransparentForInput : Qt.Popup)
            | Qt.FramelessWindowHint | Qt.NoDropShadowWindowHint
        color: "transparent"
        visible: false
        // Closed by the system: its menu goes with it.
        onVisibleChanged: {
            if (!visible && holder.current !== null && holder.current.visible && holder.current.parent === sheetRoom)
                holder.current.close()
        }
        Item {
            id: sheetRoom
            anchors.fill: parent
        }
    }
    Connections {
        target: Qt.application
        // Another program is in use now.
        function onStateChanged() {
            if (Qt.application.state !== Qt.ApplicationActive && sheet.visible && !holder.warming)
                sheet.visible = false
        }
    }
    function closed(menu) {
        if (menu.parent === sheetRoom)
            sheet.visible = false
    }
    // How far the submenus of `menu` may reach beside it: the widest row of
    // them. One not filled yet counts as `unseen`.
    readonly property real unseen: 24 * basePoint * (look.scale > 0 ? look.scale : 1) * 96 / 72
    function reach(menu) {
        const below = items => items.reduce((most, item) => item.children === undefined || item.children.length === 0
                                            ? most : Math.max(most, unseen + below(item.children)), 0)
        let most = 0
        for (let i = 0; i < menu.count; ++i) {
            const submenu = menu.menuAt(i)
            if (submenu !== null)
                most = Math.max(most, submenu.count > 0 ? submenu.width + reach(submenu)
                                                        : unseen + (submenu.pending !== null ? below(submenu.pending) : 0))
        }
        return most
    }
    // Opens a menu `build` gave, at a place in the main window or at the
    // pointer.
    function open(menu, x, y) {
        if (menu.parent !== sheetRoom) {
            if (x === undefined)
                menu.popup()
            else
                menu.popup(x, y)
            return
        }
        const at = x === undefined ? Tools.pointer_in(holder.Window.window) : Qt.point(x, y)
        const place = Tools.place_menu_window(sheet, holder.Window.window.contentItem.mapToGlobal(at), menu.width,
                                              reach(menu))
        sheet.visible = true
        menu.popup(place.x, place.y)
        // Qt gives a popup window its keys, but no item in it the focus.
        menu.forceActiveFocus(Qt.PopupFocusReason)
    }

    // Makes the context menu ready while nobody uses RVP (Main.qml's
    // warmTimer), a step at a call: its items, on Windows the menus' window,
    // shown to nobody (cloaked) until its first frame is drawn, and then
    // each submenu's items. So the first opening costs what the later ones
    // do: made as it opened, the first menu held the GUI thread for 0.5 to
    // 0.9 s (2026-12-26). Elsewhere the windows wait for their first
    // opening: a Wayland program can neither hide a window it shows nor
    // open a popup without a press. False once all is done.
    property bool warming: false
    property var warmSteps: null
    function warm() {
        if (warming || (current !== null && current.visible))
            return true
        if (warmSteps === null) {
            const menu = build("context")
            warmSteps = []
            if (nativeMenus)
                return false
            if (menu.parent === sheetRoom)
                warmSteps.push(() => warmSheet(menu))
            for (let i = 0; i < menu.count; ++i) {
                const submenu = menu.menuAt(i)
                if (submenu !== null)
                    warmSteps.push(() => fillPending(submenu))
            }
            return true
        }
        // A menu made anew since leaves nothing to go on with.
        if (warmSteps.length > 0 && kept["context"] !== undefined && kept["context"].menu === current)
            warmSteps.shift()()
        else
            warmSteps = []
        return warmSteps.length > 0 || warming
    }
    // Whether the context menu is ready: all its submenus have their items.
    function ready() {
        const menu = kept["context"] !== undefined ? kept["context"].menu : null
        if (menu === null || warming || menu.visible)
            return false
        for (let i = 0; i < menu.count; ++i)
            if (menu.menuAt(i) !== null && menu.menuAt(i).pending !== null)
                return false
        return true
    }
    function warmSheet(menu) {
        warming = true
        // Before it first shows, or it would flash up.
        if (Tools.cloak_window(sheet, true)) {
            open(menu, 0, 0)
            warmEnd.restart()
        } else {
            warmEnd.end()
        }
    }
    // A new window draws as soon as the GUI thread is free for its events,
    // and holds that thread until it has.
    Timer {
        id: warmEnd
        interval: 60
        onTriggered: end()
        function end() {
            stop()
            if (holder.current !== null)
                holder.current.close()
            sheet.visible = false
            Tools.cloak_window(sheet, false)
            holder.warming = false
        }
    }

    // Shows it at the pointer.
    function show(kind) {
        open(build(kind))
        if (holder.logWindows)
            windowsLog.restart()
    }

    // The menu's window maps after it opens; list the windows a little later.
    Timer {
        id: windowsLog
        interval: 400
        onTriggered: Tools.log("menu_windows=" + Tools.windows_json())
    }
}

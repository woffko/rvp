// M21's self-test (`rvp --selftest=m21`), loaded by Main.qml's self-test:
// the remote control page for a phone's browser, turned on on the Remote
// Control page of the settings window with this computer's own network
// (--phone-network=ADDRESS names it where there are several; with
// --phone-public RVP takes it for one Windows calls public, and the page
// asks whether it is the user's own). Phones of other subnets are let in,
// which moves the page and the firewall's rule. The page's
// files are served, an unsigned command is refused, the page goes over to
// HTTPS and back, a QR code shows and is taken back, and turning the page
// off closes its port.
//
// With --phone-serve=SECONDS the test shows a code, writes its address
// (`m21_code url=...`, a one-time secret of this test alone) and waits for
// a browser (tools/phone/rvp.mjs) to open it and control RVP; it allows the
// first phone that asks and removes it once the phone has taken the sound
// away and given it back. With --phone-https the page stays on HTTPS.
//
// File: testdata/media/fixture-60s.mkv.
import QtQuick
import Rvp
import RvpNative

Item {
    id: m21
    required property Player player
    required property var t
    required property var host
    required property var settings
    property var info: ({})
    property string base: ""
    property var answer: null
    property real until: 0
    property int commandsBefore: 0
    property string asked: ""
    property bool firewallAsked: false
    property bool ownAsked: false
    property bool wideAsked: false
    property bool muted: false
    property real typed: 0

    function call(method, path, body) {
        answer = null
        const request = new XMLHttpRequest()
        request.onreadystatechange = function() {
            if (request.readyState === XMLHttpRequest.DONE)
                m21.answer = { status: request.status, body: request.responseText }
        }
        request.open(method, base + path)
        if (body !== undefined)
            request.setRequestHeader("Content-Type", "application/json")
        request.send(body)
    }
    function shown() {
        return "answer " + JSON.stringify(answer).slice(0, 200) + " info " + JSON.stringify(Object.assign({}, info, { rows: undefined }))
    }
    // The settings page's control of this name.
    function item(name) {
        const search = parent => {
            for (const child of parent.children) {
                if (child.objectName === name)
                    return child
                const inside = search(child)
                if (inside)
                    return inside
            }
            return null
        }
        return search(settings.item.contentItem)
    }

    function tick() {
        const t = m21.t
        const s = t.status()
        info = JSON.parse(player.phone_info())
        switch (t.step) {
        case 0:
            t.next()
            break
        case 1:
            if (t.waitFor("m21_file_plays", () => s.loaded && String(s.path).endsWith("fixture-60s.mkv"), 20000,
                          () => String(s.path))) {
                t.check("m21_off_at_first", !player.phone_wanted() && info.config === undefined, shown())
                settings.active = true
                settings.item.begin("remote")
            }
            break
        case 2:
            // The settings page's texts start the service.
            if (t.waitFor("m21_service_runs", () => info.config !== undefined && info.idle === "off"
                              && info.networks.length > 0, 10000, shown)) {
                player.phone_order("port", String(Number(player.option("phone-port")) || 48934))
                const wanted = player.option("phone-network")
                const network = wanted === "" ? info.networks[0] : info.networks.find(one => one.address === wanted)
                t.check("m21_network_found", network !== undefined, wanted)
                if (network)
                    player.phone_order("network", network.id)
                item("phone-enabled").checked = true
                item("phone-enabled").toggled()
            }
            break
        case 3:
            // A network Windows calls public waits for the user's word.
            // (The settings page reads the state four times a second.)
            if (info.idle === "unconfirmed" && !ownAsked && item("phone-own").visible) {
                ownAsked = true
                const own = item("phone-own")
                t.check("m21_own_network_asked", !own.checked && !info.url, shown())
                own.checked = true
                own.toggled()
                break
            }
            if (!wideAsked && info.idle !== "unconfirmed" && item("phone-wide").visible) {
                wideAsked = true
                const wide = item("phone-wide")
                t.check("m21_other_subnets_offered", !wide.checked, shown())
                wide.checked = true
                wide.toggled()
                break
            }
            // Windows' firewall lets nobody in at first: the page says so
            // and its button asks for the rule (without a prompt only where
            // RVP runs as an administrator, as in the test VM's sessions).
            if (info.idle === "firewall-closed" && player.option("phone-firewall") !== "" && !firewallAsked) {
                firewallAsked = true
                t.check("m21_firewall_button", item("phone-firewall").visible, "")
                item("phone-firewall").clicked()
            }
            if (t.waitFor("m21_page_listens", () => String(info.url || "").startsWith("http://")
                              && info.config.network.wide && !info.subnet, 30000, shown)) {
                const isPublic = player.has_option("phone-public")
                t.check("m21_own_network", info.ask_own === isPublic && ownAsked === isPublic
                            && info.config.network.own === isPublic, shown())
                base = String(info.url).replace(/\/$/, "")
                call("GET", "/")
            }
            break
        case 4:
            if (t.waitFor("m21_page_served", () => answer !== null && answer.status === 200
                              && answer.body.startsWith("<!DOCTYPE html>")
                              && item("phone-port").port === info.config.port, 5000, shown)) {
                call("GET", "/texts.json")
                // As typed: neither ends the field's binding.
                const port = item("phone-port")
                port.clear()
                port.insert(0, "5")
                typed = Date.now()
            }
            break
        case 5:
            if (t.waitFor("m21_texts_served", () => answer !== null && answer.status === 200
                              && JSON.parse(answer.body).playlist !== undefined
                              && Date.now() > typed + 800, 5000, shown)) {
                const port = item("phone-port")
                t.check("m21_typed_port_stays", port.text === "5", port.text)
                port.clear()
                port.insert(0, String(port.port))
                call("GET", "/api/status")
            }
            break
        case 6:
            if (t.waitFor("m21_unsigned_refused", () => answer !== null && answer.status === 401, 5000, shown)) {
                const https = item("phone-https")
                t.check("m21_http_at_first", !https.checked && !item("phone-fingerprint").visible, shown())
                https.checked = true
                https.toggled()
            }
            break
        case 7:
            if (t.waitFor("m21_https_listens", () => String(info.url || "").startsWith("https://")
                              && /^([0-9A-F]{2} ){31}[0-9A-F]{2}$/.test(info.fingerprint)
                              && item("phone-fingerprint").visible
                              && item("phone-fingerprint").text === info.fingerprint, 10000, shown)) {
                Tools.log("m21_fingerprint " + info.fingerprint)
                Tools.grab(t.outDir, "m21-https")
                // Without encryption. (The window's own requests know no
                // certificate of RVP's: rvp.mjs opens the page over HTTPS.)
                call("GET", "/api/nonce")
            }
            break
        case 8:
            if (t.waitFor("m21_plain_request_gets_nothing", () => answer !== null && answer.status === 401
                              && JSON.parse(answer.body).error === "https", 5000, shown)
                    && !player.has_option("phone-https")) {
                const https = item("phone-https")
                https.checked = false
                https.toggled()
            }
            break
        case 9:
            if (t.waitFor("m21_connection_chosen", () => String(info.url || "")
                              .startsWith(player.has_option("phone-https") ? "https://" : "http://"), 10000, shown)) {
                t.check("m21_code_hidden", player.phone_code() === "" && !info.rows, "")
                item("phone-pair").clicked()
            }
            break
        case 10:
            if (t.waitFor("m21_code_shows", () => info.pairing.step === "shown" && info.rows.length >= 25
                              && item("phone-code").modules === info.rows.length
                              && item("phone-code").visible, 5000, shown)) {
                Tools.grab(t.outDir, "m21-code")
                const serve = Number(player.option("phone-serve")) || 0
                if (serve > 0) {
                    until = Date.now() + serve * 1000
                    commandsBefore = JSON.parse(player.control_info()).commands
                    Tools.log("m21_code url=" + player.phone_code())
                } else {
                    t.step = 13
                }
            }
            break
        case 11:
            // The settings page reads the state four times a second.
            if (info.pairing.step === "asked" && asked === "" && item("phone-question").visible) {
                asked = info.pairing.code
                Tools.log("m21_asked code=" + asked + " name=" + info.pairing.name)
                t.check("m21_question_shows", /^[0-9]{4}$/.test(asked), asked)
                Tools.grab(t.outDir, "m21-question")
                item("phone-allow").clicked()
            }
            if (s.mute)
                muted = true
            if (muted && !s.mute || Date.now() > until) {
                const commands = JSON.parse(player.control_info()).commands - commandsBefore
                t.check("m21_phone_commands", muted && !s.mute && commands >= 5 && info.signed >= commands,
                        commands + " commands; " + shown())
                Tools.grab(t.outDir, "m21-paired")
                t.check("m21_phone_listed", (info.phones || []).length === 1, shown())
                if ((info.phones || []).length)
                    player.phone_order("remove", info.phones[0][0])
                t.next()
            }
            break
        case 12:
            t.waitFor("m21_phone_removed", () => info.phones.length === 0, 5000, shown)
            break
        case 13:
            player.phone_order("code", "")
            settings.item.close()
            t.next()
            break
        case 14:
            // A code nobody sees serves no phone.
            if (t.waitFor("m21_closing_takes_the_code_back", () => info.pairing.step === "none" && !info.rows, 5000, shown)) {
                t.check("m21_wanted", player.phone_wanted(), "")
                player.phone_order("enable", "0")
            }
            break
        case 15:
            if (t.waitFor("m21_off", () => info.idle === "off" && !info.url && !player.phone_wanted(), 5000, shown))
                call("GET", "/")
            break
        case 16:
            t.waitFor("m21_port_closed", () => answer !== null && answer.status === 0, 5000, shown)
            break
        default:
            t.finish()
        }
    }
}

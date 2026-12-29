// The tooltip of skin controls (section 4), loaded on first use.
import QtQuick
import QtQuick.Controls

Item {
    id: holder
    readonly property alias tip: toolTip
    // Whether the tooltip is drawn in its window (self-test).
    readonly property bool inside: toolTip.popupType === Popup.Item

    ToolTip {
        id: toolTip
        // In the main window while it covers its screen (Main.qml's
        // popupsInside), else a window of its own.
        popupType: holder.Window.window !== null && holder.Window.window.popupsInside === true
            ? Popup.Item : Popup.Window
        delay: 0
        timeout: 5000
        // Whole pixels, or the window cuts the last one and the text wraps.
        implicitWidth: Math.ceil(Math.max(implicitBackgroundWidth,
                                          implicitContentWidth + leftPadding + rightPadding))
        // The style's own content item, as plain text: a skin's tooltip,
        // or a title in it, shows as written.
        contentItem: Text {
            text: toolTip.text
            font: toolTip.font
            wrapMode: Text.Wrap
            color: toolTip.palette.toolTipText
            textFormat: Text.PlainText
        }
    }
}

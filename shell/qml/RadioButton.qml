// Qt's radio button with the window's own background in its circle, in
// place of Qt's RadioButton in RVP's QML files (see CheckBox.qml).
import QtQuick
import QtQuick.Controls as Controls

Controls.RadioButton {
    palette.base: own.base
    SystemPalette { id: own }
}

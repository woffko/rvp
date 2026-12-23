// Qt's check box with the window's own background in its box. It takes the
// place of Qt's CheckBox in every QML file of RVP's (as FolderDialog.qml
// does for its name): with Windows' dark app theme Qt gives check boxes and
// radio buttons a palette whose base is the accent colour, which its own
// Windows 11 style draws only when they are checked, while Fusion filled the
// empty box with it, so an option that was off looked on.
import QtQuick
import QtQuick.Controls as Controls

Controls.CheckBox {
    palette.base: own.base
    SystemPalette { id: own }
}

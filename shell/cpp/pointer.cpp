// What the system says of the mouse pointer and of the displays, for the
// log's Debug level (rvp_app::diagnostic): the pointer can be there for
// Windows, and in every capture, and still not reach the display (issue
// #1). Everything here only reads, and every text is made of numbers, of
// words of this file and of the names of graphics cards, drivers' versions
// and the system itself: no window titles, no programs, no display names,
// no paths but the file name of a pointer that comes with Windows.

#include "shell.h"

#include <QtCore/QSysInfo>
#include <QtGui/QCursor>
#include <QtGui/QGuiApplication>
#include <QtGui/QOpenGLContext>
#include <QtGui/QOpenGLFunctions>
#include <QtGui/QScreen>

#include <cstdio>
#include <string>

#ifdef Q_OS_WIN
#include <windows.h>
#include <dwmapi.h>
#include <dxgi1_6.h>
#include <iterator>
#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "dwmapi.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "user32.lib")
#endif

namespace {

#ifdef Q_OS_WIN
const char *shapeName(HCURSOR cursor)
{
    if (cursor == nullptr)
        return "none";
    struct Shape {
        LPCTSTR id;
        const char *name;
    };
    static const Shape shapes[] = {
        { IDC_ARROW, "arrow" },          { IDC_HAND, "hand" },
        { IDC_IBEAM, "text" },           { IDC_WAIT, "wait" },
        { IDC_APPSTARTING, "starting" }, { IDC_CROSS, "cross" },
        { IDC_SIZEALL, "move" },         { IDC_SIZENS, "resize up-down" },
        { IDC_SIZEWE, "resize left-right" }, { IDC_SIZENWSE, "resize diagonal" },
        { IDC_SIZENESW, "resize diagonal" }, { IDC_NO, "forbidden" },
    };
    for (const Shape &shape : shapes)
        if (LoadCursor(nullptr, shape.id) == cursor)
            return shape.name;
    // RVP hides the pointer with an empty one of Qt's.
    return "a program's own";
}

// "RVP's window" and the like: what lies under the pointer.
std::string underPointer(POINT place)
{
    const HWND window = WindowFromPoint(place);
    if (window == nullptr)
        return "over nothing";
    DWORD process = 0;
    GetWindowThreadProcessId(window, &process);
    const HWND root = GetAncestor(window, GA_ROOT);
    if (process == GetCurrentProcessId())
        return root == reinterpret_cast<HWND>(rvp_main_window_id()) ? "over RVP's main window"
                                                                    : "over another window of RVP's";
    const LONG_PTR style = GetWindowLongPtrW(root, GWL_EXSTYLE);
    std::string text = "over another program's window";
    if ((style & WS_EX_TOPMOST) != 0)
        text += " that stays on top";
    if ((style & WS_EX_LAYERED) != 0)
        text += " (layered)";
    return text;
}

DWORD registryNumber(HKEY root, const wchar_t *key, const wchar_t *name, bool *found)
{
    DWORD value = 0;
    DWORD size = sizeof value;
    *found = RegGetValueW(root, key, name, RRF_RT_REG_DWORD, nullptr, &value, &size) == ERROR_SUCCESS;
    return value;
}

std::string number(HKEY root, const wchar_t *key, const wchar_t *name)
{
    bool found = false;
    const DWORD value = registryNumber(root, key, name, &found);
    return found ? std::to_string(value) : "not set";
}

// The arrow's file, when it is one that comes with Windows or that
// Windows' accessibility settings make.
std::string arrowFile()
{
    wchar_t text[MAX_PATH] = {};
    DWORD size = sizeof text;
    if (RegGetValueW(HKEY_CURRENT_USER, L"Control Panel\\Cursors", L"Arrow", RRF_RT_REG_SZ, nullptr, text,
                     &size)
            != ERROR_SUCCESS
        || text[0] == L'\0')
        return "Windows' built-in";
    const QString path = QString::fromWCharArray(text).replace(QLatin1Char('\\'), QLatin1Char('/')).toLower();
    wchar_t windows[MAX_PATH] = {};
    GetWindowsDirectoryW(windows, MAX_PATH);
    const QString folder = QString::fromWCharArray(windows).replace(QLatin1Char('\\'), QLatin1Char('/')).toLower()
        + QLatin1String("/cursors/");
    if (path.startsWith(folder) && !path.mid(folder.size()).contains(QLatin1Char('/')))
        return path.mid(folder.size()).toStdString();
    if (path.endsWith(QLatin1String("/microsoft/windows/cursors/arrow_eoa.cur")))
        return "made by Windows' accessibility settings";
    return "a file of the user's";
}

void appendPointerSettings(std::string &text)
{
    UINT trails = 0;
    SystemParametersInfoW(SPI_GETMOUSETRAILS, 0, &trails, 0);
    BOOL vanish = FALSE;
    SystemParametersInfoW(SPI_GETMOUSEVANISH, 0, &vanish, 0);
    BOOL sonar = FALSE;
    SystemParametersInfoW(SPI_GETMOUSESONAR, 0, &sonar, 0);
    BOOL shadow = FALSE;
    SystemParametersInfoW(SPI_GETCURSORSHADOW, 0, &shadow, 0);
    char line[320] = {};
    std::snprintf(line, sizeof line,
                  "pointer settings: arrow %s, base size %s, trails %s, shadow %s, hidden while typing %s, "
                  "shown with Ctrl %s, mouse %s\n",
                  arrowFile().c_str(),
                  number(HKEY_CURRENT_USER, L"Control Panel\\Cursors", L"CursorBaseSize").c_str(),
                  trails > 1 ? "on" : "off", shadow ? "on" : "off", vanish ? "on" : "off", sonar ? "on" : "off",
                  GetSystemMetrics(SM_MOUSEPRESENT) != 0 ? "present" : "absent");
    text += line;
}

const char *colorSpace(DXGI_COLOR_SPACE_TYPE space)
{
    switch (space) {
    case DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709:
        return "SDR";
    case DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020:
        return "HDR";
    case DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709:
        return "linear";
    default:
        return "another color space";
    }
}

void appendOutput(std::string &text, IDXGIOutput *output, HMONITOR ours)
{
    DXGI_OUTPUT_DESC desc{};
    if (FAILED(output->GetDesc(&desc)))
        return;
    const RECT &area = desc.DesktopCoordinates;
    char line[256] = {};
    std::snprintf(line, sizeof line, "display: %ldx%ld at %ld,%ld%s", area.right - area.left,
                  area.bottom - area.top, area.left, area.top,
                  desc.Monitor == ours ? " (RVP's window is on it)" : "");
    text += line;
    IDXGIOutput2 *second = nullptr;
    if (SUCCEEDED(output->QueryInterface(__uuidof(IDXGIOutput2), reinterpret_cast<void **>(&second)))) {
        text += second->SupportsOverlays() ? ", overlay planes yes" : ", overlay planes no";
        second->Release();
    }
    IDXGIOutput6 *sixth = nullptr;
    if (SUCCEEDED(output->QueryInterface(__uuidof(IDXGIOutput6), reinterpret_cast<void **>(&sixth)))) {
        UINT flags = 0;
        if (SUCCEEDED(sixth->CheckHardwareCompositionSupport(&flags))) {
            text += ", composed by the card:";
            text += (flags & DXGI_HARDWARE_COMPOSITION_SUPPORT_FLAG_FULLSCREEN) != 0 ? " fullscreen" : "";
            text += (flags & DXGI_HARDWARE_COMPOSITION_SUPPORT_FLAG_WINDOWED) != 0 ? " windows" : "";
            text += (flags & DXGI_HARDWARE_COMPOSITION_SUPPORT_FLAG_CURSOR_STRETCHED) != 0 ? " scaled pointer" : "";
            text += flags == 0 ? " nothing" : "";
        }
        DXGI_OUTPUT_DESC1 color{};
        if (SUCCEEDED(sixth->GetDesc1(&color))) {
            std::snprintf(line, sizeof line, ", %u bits, %s", color.BitsPerColor, colorSpace(color.ColorSpace));
            text += line;
        }
        sixth->Release();
    }
    text += '\n';
}

void appendDisplays(std::string &text)
{
    IDXGIFactory1 *factory = nullptr;
    if (FAILED(CreateDXGIFactory1(__uuidof(IDXGIFactory1), reinterpret_cast<void **>(&factory))))
        return;
    const auto window = reinterpret_cast<HWND>(rvp_main_window_id());
    const HMONITOR ours = window != nullptr ? MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) : nullptr;
    for (UINT index = 0;; ++index) {
        IDXGIAdapter1 *adapter = nullptr;
        if (FAILED(factory->EnumAdapters1(index, &adapter)) || adapter == nullptr)
            break;
        for (UINT place = 0;; ++place) {
            IDXGIOutput *output = nullptr;
            if (FAILED(adapter->EnumOutputs(place, &output)) || output == nullptr)
                break;
            char line[64] = {};
            std::snprintf(line, sizeof line, "card %u, ", index + 1);
            text += line;
            appendOutput(text, output, ours);
            output->Release();
        }
        adapter->Release();
    }
    factory->Release();
}

void appendWindows(std::string &text)
{
    const wchar_t *version = L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    wchar_t build[32] = {};
    DWORD size = sizeof build;
    if (RegGetValueW(HKEY_LOCAL_MACHINE, version, L"CurrentBuildNumber", RRF_RT_REG_SZ, nullptr, build, &size)
        == ERROR_SUCCESS)
        text += "Windows build " + QString::fromWCharArray(build).toStdString() + "."
            + number(HKEY_LOCAL_MACHINE, version, L"UBR") + ", ";
    text += GetSystemMetrics(SM_REMOTESESSION) != 0 ? "a remote session" : "a session at the computer";
    text += ", OverlayTestMode " + number(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows\\Dwm", L"OverlayTestMode");
    text += ", HwSchMode "
        + number(HKEY_LOCAL_MACHINE, L"SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers", L"HwSchMode");
    text += '\n';
}
#endif

} // namespace

// "x,y<TAB>state": the pointer's place in the main window's pixels and
// what the system says of it; empty where the system tells a program
// nothing (Wayland), or RVP does not ask (X11).
rust::String rvp_pointer_state()
{
#ifdef Q_OS_WIN
    CURSORINFO info{};
    info.cbSize = sizeof info;
    if (!GetCursorInfo(&info))
        return rust::String("\tno answer (error " + std::to_string(GetLastError()) + ")");
    std::string text;
    POINT place = info.ptScreenPos;
    const auto window = reinterpret_cast<HWND>(rvp_main_window_id());
    if (window != nullptr && ScreenToClient(window, &place))
        text += std::to_string(place.x) + "," + std::to_string(place.y);
    text += '\t';
    if ((info.flags & CURSOR_SHOWING) != 0)
        text += "shown";
    else if ((info.flags & CURSOR_SUPPRESSED) != 0)
        text += "suppressed for touch or a pen";
    else
        text += "hidden";
    text += ", shape ";
    text += shapeName(info.hCursor);
    text += ", " + underPointer(info.ptScreenPos);
    RECT clip{};
    if (GetClipCursor(&clip)
        && (clip.right - clip.left < GetSystemMetrics(SM_CXVIRTUALSCREEN)
            || clip.bottom - clip.top < GetSystemMetrics(SM_CYVIRTUALSCREEN)))
        text += ", kept within " + std::to_string(clip.right - clip.left) + "x"
            + std::to_string(clip.bottom - clip.top);
    return rust::String::lossy(text);
#else
    return rust::String();
#endif
}

// The system, the displays, the graphics cards and the pointer's settings,
// a line each.
rust::String rvp_display_facts()
{
    std::string text = "system: " + QSysInfo::prettyProductName().toStdString() + ", Qt "
        + qVersion() + " on " + QGuiApplication::platformName().toStdString() + '\n';
    const QList<QScreen *> screens = QGuiApplication::screens();
    for (const QScreen *screen : screens) {
        const QRect area = screen->geometry();
        char line[200] = {};
        std::snprintf(line, sizeof line, "screen: %dx%d at %d,%d, scale %.2f, %.3f Hz%s\n", area.width(),
                      area.height(), area.x(), area.y(), screen->devicePixelRatio(), screen->refreshRate(),
                      screen == QGuiApplication::primaryScreen() ? ", primary" : "");
        text += line;
    }
#ifdef Q_OS_WIN
    appendWindows(text);
    text += "cards: " + std::string(rvp_hardware()) + '\n';
    appendDisplays(text);
    appendPointerSettings(text);
#endif
    return rust::String::lossy(text);
}

// The current OpenGL context's card and driver.
rust::String rvp_gl_names()
{
    const QOpenGLContext *context = QOpenGLContext::currentContext();
    if (context == nullptr)
        return rust::String();
    QOpenGLFunctions *functions = context->functions();
    std::string text;
    for (const GLenum name : { GL_VENDOR, GL_RENDERER, GL_VERSION }) {
        const auto *value = reinterpret_cast<const char *>(functions->glGetString(name));
        text += (text.empty() ? "" : "; ") + std::string(value != nullptr ? value : "?");
    }
    return rust::String::lossy(text);
}

QPointF Tools::pointer_in(QWindow *window) const
{
    return window != nullptr ? QPointF(window->mapFromGlobal(QCursor::pos())) : QPointF(-1, -1);
}

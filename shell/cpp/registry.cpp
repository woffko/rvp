// The current user's registry (M14's Association page): RVP's types, verbs
// and AutoPlay handlers under HKEY_CURRENT_USER, as rvp_app::registration
// lists them, and the shell told when they change; and a file's short path
// for the screen saver setting. Nothing elsewhere.

#include "shell.h"

#include <vector>

#ifdef Q_OS_WIN
#include <windows.h>
#include <shlobj_core.h>
#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "shell32.lib")
#endif

namespace {

#ifdef Q_OS_WIN
std::wstring wide(rust::Str text)
{
    return QString::fromUtf8(text.data(), static_cast<qsizetype>(text.size())).toStdWString();
}
#endif

} // namespace

bool rvp_registry_set(rust::Str key, rust::Str name, rust::Str value)
{
#ifdef Q_OS_WIN
    const std::wstring path = wide(key);
    const std::wstring field = wide(name);
    const std::wstring data = wide(value);
    return RegSetKeyValueW(HKEY_CURRENT_USER, path.c_str(), field.empty() ? nullptr : field.c_str(), REG_SZ,
                           data.c_str(), static_cast<DWORD>((data.size() + 1) * sizeof(wchar_t)))
        == ERROR_SUCCESS;
#else
    (void)key;
    (void)name;
    (void)value;
    return false;
#endif
}

bool rvp_registry_delete_value(rust::Str key, rust::Str name)
{
#ifdef Q_OS_WIN
    const std::wstring path = wide(key);
    const std::wstring field = wide(name);
    const LSTATUS status = RegDeleteKeyValueW(HKEY_CURRENT_USER, path.c_str(), field.c_str());
    return status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND;
#else
    (void)key;
    (void)name;
    return false;
#endif
}

bool rvp_registry_delete_key(rust::Str key)
{
#ifdef Q_OS_WIN
    const std::wstring path = wide(key);
    const LSTATUS status = RegDeleteTreeW(HKEY_CURRENT_USER, path.c_str());
    if (status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND)
        return false;
    // RegDeleteTreeW leaves the key itself.
    const LSTATUS removed = RegDeleteKeyW(HKEY_CURRENT_USER, path.c_str());
    return removed == ERROR_SUCCESS || removed == ERROR_FILE_NOT_FOUND;
#else
    (void)key;
    return false;
#endif
}

bool rvp_registry_has_key(rust::Str key)
{
#ifdef Q_OS_WIN
    const std::wstring path = wide(key);
    HKEY opened = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, path.c_str(), 0, KEY_READ, &opened) != ERROR_SUCCESS)
        return false;
    RegCloseKey(opened);
    return true;
#else
    (void)key;
    return false;
#endif
}

rust::String rvp_registry_values(rust::Str key)
{
    // The import of PotPlayer's settings (rvp_app::pot_settings::read, whose
    // limits these are): 4096 values, names of 256 characters, 16 KiB each.
    QByteArray lines;
#ifdef Q_OS_WIN
    const std::wstring path = wide(key);
    HKEY opened = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, path.c_str(), 0, KEY_QUERY_VALUE, &opened) != ERROR_SUCCESS)
        return rust::String();
    std::vector<wchar_t> name(257);
    std::vector<BYTE> data(16 * 1024);
    for (DWORD index = 0; index < 4096; ++index) {
        DWORD length = static_cast<DWORD>(name.size());
        DWORD size = static_cast<DWORD>(data.size());
        DWORD type = 0;
        const LSTATUS status
            = RegEnumValueW(opened, index, name.data(), &length, nullptr, &type, data.data(), &size);
        if (status == ERROR_NO_MORE_ITEMS)
            break;
        // One too long (ERROR_MORE_DATA) is left out, the next ones read.
        const QString field = QString::fromWCharArray(name.data(), static_cast<qsizetype>(length));
        if (status != ERROR_SUCCESS || field.contains(QLatin1Char('\t')) || field.contains(QLatin1Char('\n')))
            continue;
        lines += field.toUtf8() + '\t' + QByteArray::number(static_cast<uint>(type)) + '\t'
            + QByteArray(reinterpret_cast<const char *>(data.data()), static_cast<qsizetype>(size)).toHex() + '\n';
    }
    RegCloseKey(opened);
#else
    (void)key;
#endif
    return rust::String(lines.constData(), static_cast<std::size_t>(lines.size()));
}

rust::String rvp_short_path(rust::Str path)
{
#ifdef Q_OS_WIN
    // Windows reads SCRNSAVE.EXE as one path without quotes: the short
    // form has no spaces where the volume keeps short names.
    const std::wstring wide_path = wide(path);
    const DWORD size = GetShortPathNameW(wide_path.c_str(), nullptr, 0);
    if (size > 0) {
        std::wstring buffer(size, L'\0');
        const DWORD length = GetShortPathNameW(wide_path.c_str(), buffer.data(), size);
        if (length > 0 && length < size) {
            buffer.resize(length);
            const QByteArray text = QString::fromStdWString(buffer).toUtf8();
            return rust::String(text.constData(), static_cast<std::size_t>(text.size()));
        }
    }
#endif
    return rust::String(path.data(), path.size());
}

bool Tools::registry_has_value(const QString &key, const QString &name) const
{
#ifdef Q_OS_WIN
    const std::wstring path = key.toStdWString();
    const std::wstring field = name.toStdWString();
    return RegGetValueW(HKEY_CURRENT_USER, path.c_str(), field.c_str(), RRF_RT_ANY, nullptr, nullptr,
                        nullptr)
        == ERROR_SUCCESS;
#else
    (void)key;
    (void)name;
    return false;
#endif
}

void rvp_associations_changed()
{
#ifdef Q_OS_WIN
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, nullptr, nullptr);
#endif
}

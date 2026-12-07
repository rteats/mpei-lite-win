// Read-only Windows diagnostics; run against a known synthetic app process.
#include <windows.h>
#include <UIAutomation.h>
#include <oleauto.h>
#include <cstdio>
#include <cwchar>
#include <limits>
#include <wrl/client.h>

using Microsoft::WRL::ComPtr;

struct Inventory {
    int nodes = 0;
    int tab_mask = 0;
    int edits = 0;
};

static bool Walk(IUIAutomationTreeWalker* walker, IUIAutomationElement* parent,
                 int pid, int depth, Inventory& found) {
    ComPtr<IUIAutomationElement> element;
    if (depth > 32 || FAILED(walker->GetFirstChildElement(parent, &element))) return false;
    const wchar_t* expected_tabs[] = {L"Расписание", L"БАРС", L"Почта"};
    while (element) {
        int element_pid = 0;
        CONTROLTYPEID type = 0;
        if (++found.nodes > 1024 || FAILED(element->get_CurrentProcessId(&element_pid)) ||
            FAILED(element->get_CurrentControlType(&type))) {
            return false;
        }
        if (element_pid == pid && type == UIA_TabItemControlTypeId) {
            BSTR name = nullptr;
            const HRESULT status = element->get_CurrentName(&name);
            if (SUCCEEDED(status) && name) {
                for (int bit = 0; bit < 3; ++bit) {
                    if (std::wcscmp(name, expected_tabs[bit]) == 0) found.tab_mask |= 1 << bit;
                }
            }
            SysFreeString(name);
            if (FAILED(status)) return false;
        }
        if (element_pid == pid && type == UIA_EditControlTypeId) {
            VARIANT read_only;
            VariantInit(&read_only);
            const HRESULT status = element->GetCurrentPropertyValueEx(
                UIA_ValueIsReadOnlyPropertyId, TRUE, &read_only);
            if (SUCCEEDED(status) && read_only.vt == VT_BOOL &&
                read_only.boolVal == VARIANT_FALSE) {
                ++found.edits;
            }
            VariantClear(&read_only);
            if (FAILED(status)) return false;
        }
        if (element_pid == pid && !Walk(walker, element.Get(), pid, depth + 1, found)) {
            return false;
        }
        ComPtr<IUIAutomationElement> next;
        if (FAILED(walker->GetNextSiblingElement(element.Get(), &next))) return false;
        element = next;
    }
    return true;
}

static bool Inspect(HWND window, DWORD pid, DWORD window_pid) {
    ComPtr<IUIAutomation2> client;
    ComPtr<IUIAutomationElement> root;
    ComPtr<IUIAutomationTreeWalker> walker;
    int root_pid = 0;
    Inventory found;
    if (FAILED(CoCreateInstance(__uuidof(CUIAutomation8), nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&client))) ||
        FAILED(client->put_ConnectionTimeout(3000)) ||
        FAILED(client->put_TransactionTimeout(3000)) ||
        FAILED(client->ElementFromHandle(window, &root)) || !root ||
        FAILED(root->get_CurrentProcessId(&root_pid)) ||
        static_cast<DWORD>(root_pid) != pid ||
        FAILED(client->get_RawViewWalker(&walker)) || !walker ||
        !Walk(walker.Get(), root.Get(), root_pid, 0, found)) {
        return false;
    }

    std::printf("{\"pid\":%lu,\"native_window_pid\":%lu,\"uia_root_pid\":%d,"
                "\"descendants\":%d,\"tabs_mask\":%d,\"editable_controls\":%d}\n",
                pid, window_pid, root_pid, found.nodes, found.tab_mask, found.edits);
    return true;
}

int wmain(int argc, wchar_t** argv) {
    if (argc != 3 || !*argv[1] || !*argv[2]) return 2;
    wchar_t* handle_end = nullptr;
    wchar_t* pid_end = nullptr;
    const auto handle = std::wcstoull(argv[1], &handle_end, 10);
    const auto input_pid = std::wcstoull(argv[2], &pid_end, 10);
    if (*handle_end || *pid_end || !handle || !input_pid ||
        input_pid > (std::numeric_limits<DWORD>::max)()) return 2;
    const auto window = reinterpret_cast<HWND>(static_cast<UINT_PTR>(handle));
    const auto pid = static_cast<DWORD>(input_pid);
    DWORD actual_pid = 0;
    if (!IsWindowVisible(window) || !GetWindowThreadProcessId(window, &actual_pid) ||
        pid != actual_pid) {
        std::fputs("The requested window does not belong to the requested process.\n", stderr);
        return 2;
    }

    if (FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) return 3;
    const bool success = Inspect(window, pid, actual_pid);
    CoUninitialize();
    if (!success) std::fputs("Could not read the native UI Automation tree.\n", stderr);
    return success ? 0 : 3;
}

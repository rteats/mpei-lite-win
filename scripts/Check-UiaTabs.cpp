// Optional Windows SDK probe. Run alongside the release executable.
#include <windows.h>
#include <UIAutomation.h>
#include <oleauto.h>
#include <cstdio>
#include <cwchar>
#include <wrl/client.h>

using Microsoft::WRL::ComPtr;

int wmain() {
    const HWND main = FindWindowW(L"MPEI.Lite.Win.Main", nullptr);
    if (!main) return 1;
    const HWND tab = FindWindowExW(main, nullptr, L"SysTabControl32", nullptr);
    if (!tab || FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) return 1;

    int count = 0;
    bool valid = true;
    {
        ComPtr<IUIAutomation> client;
        ComPtr<IUIAutomationElement> element, child;
        ComPtr<IUIAutomationTreeWalker> walker;
        if (FAILED(CoCreateInstance(__uuidof(CUIAutomation8), nullptr, CLSCTX_INPROC_SERVER,
                                   IID_PPV_ARGS(&client))) ||
            FAILED(client->ElementFromHandle(tab, &element)) ||
            FAILED(client->get_RawViewWalker(&walker)) ||
            FAILED(walker->GetFirstChildElement(element.Get(), &child))) {
            std::fputs("Could not query the native UI Automation tree.\n", stderr);
            valid = false;
        }
        const wchar_t* expected[] = {L"Расписание", L"БАРС", L"Почта"};
        while (child) {
            CONTROLTYPEID type = 0;
            child->get_CurrentControlType(&type);
            if (type == UIA_TabItemControlTypeId) {
                BSTR name = nullptr;
                child->get_CurrentName(&name);
                valid = valid && count < 3 && name && std::wcscmp(name, expected[count]) == 0;
                SysFreeString(name);
                ++count;
            }
            ComPtr<IUIAutomationElement> next;
            if (FAILED(walker->GetNextSiblingElement(child.Get(), &next))) valid = false;
            child = next;
        }
    }
    CoUninitialize();
    std::printf("Native UI Automation found %d tab items.\n", count);
    return valid && count == 3 ? 0 : 1;
}

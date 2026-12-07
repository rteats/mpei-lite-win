# Hosted Windows Schedule UI Automation probe

This diagnostic compares two release builds from the same commit: the actual fixture Schedule GPUI binary and unchanged Win32 app. No app, UI Automation provider, consent, or shipping behavior is changed. The probe reads control roles and specific tab names from Windows itself, not the apps' debug traces.

From x64 Visual Studio Native Tools at the repo root, after building both apps as in the GPUI workflow:

```bat
cl /nologo /EHsc /utf-8 /W4 /WX scripts\Check-UiaSchedule.cpp /Fotarget\Check-UiaSchedule.obj /Fetarget\Check-UiaSchedule.exe ole32.lib oleaut32.lib user32.lib
```

On an interactive Windows desktop with no other copy running:

```powershell
./experiments/gpui-smoke/smoke-windows.ps1 `
  -Executable experiments/gpui-smoke/target/release/mpei-gpui-schedule.exe `
  -BaselineExecutable target/release/mpei-lite-win.exe `
  -AutomationProbe target/Check-UiaSchedule.exe -Schedule -Samples 1 -NoScreenshots `
  -OutputDirectory gpui-uia-windows
python experiments/gpui-smoke/report_windows_uia.py gpui-uia-windows
```

Each launch uses empty disposable app directories, no credentials and no real services. The same [native client](https://learn.microsoft.com/en-us/windows/win32/api/uiautomationclient/nn-uiautomationclient-iuiautomation2) checks Win32 and UI Automation process identity before reading descendant control types. It records exact matches for the three service tabs and the number of Edit controls that expose a writable Value pattern; it does not read edit contents or attempt a UI Automation action. All three native Win32 tabs must be found. A successful GPUI probe with missing roles is a signal to investigate the platform support, not a harness failure or confirmation of a complete accessibility tree.

The hosted result does not establish Narrator speech or navigation order, input/IME, contrast, desktop Windows client support, or rollout acceptance.

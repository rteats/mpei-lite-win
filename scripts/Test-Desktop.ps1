param(
    [string]$Executable = 'target/release/mpei-lite-win.exe',
    [switch]$Profile
)

$ErrorActionPreference = 'Stop'
$executablePath = (Resolve-Path -LiteralPath $Executable).Path
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class DesktopSmoke
{
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string name);
    public static IntPtr FindClass(IntPtr parent, IntPtr after, string cls)
    {
        return FindWindowEx(parent, after, cls, null);
    }
    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")]
    public static extern bool IsWindowEnabled(IntPtr hwnd);
    [DllImport("user32.dll")]
    public static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hwnd, int show);
    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")]
    public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")]
    public static extern IntPtr GetWindowDpiAwarenessContext(IntPtr hwnd);
    [DllImport("user32.dll")]
    public static extern bool AreDpiAwarenessContextsEqual(IntPtr a, IntPtr b);
    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out int pid);
    [DllImport("user32.dll")]
    public static extern bool MoveWindow(IntPtr hwnd, int x, int y, int w, int h, bool repaint);
    [DllImport("user32.dll")]
    public static extern IntPtr GetDlgItem(IntPtr hwnd, int id);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr SendMessageTimeout(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp,
                                           uint flags, uint timeout, out IntPtr result);
    [DllImport("psapi.dll", SetLastError = true)]
    static extern bool QueryWorkingSet(IntPtr process, IntPtr buffer, int bytes);
    [DllImport("dwmapi.dll")]
    public static extern int DwmSetWindowAttribute(IntPtr hwnd, uint attribute, ref int value, uint size);
    [DllImport("oleacc.dll")]
    public static extern int AccessibleObjectFromWindow(IntPtr hwnd, uint objectId, ref Guid iid,
        [MarshalAs(UnmanagedType.Interface)] out object accessible);
    public static int AccessibleTabs(IntPtr hwnd)
    {
        Guid iid = typeof(Accessibility.IAccessible).GUID;
        object accessible;
        int hr = AccessibleObjectFromWindow(hwnd, unchecked((uint)-4), ref iid, out accessible);
        Marshal.ThrowExceptionForHR(hr);
        var tabs = (Accessibility.IAccessible)accessible;
        int count = 0;
        for (int child = 1; child <= tabs.accChildCount; child++) {
            if ((int)tabs.get_accRole(child) == 0x25 &&
                !String.IsNullOrWhiteSpace(tabs.get_accName(child))) count++;
        }
        return count;
    }
    public static long Send(IntPtr hwnd, uint msg, int wp = 0)
    {
        IntPtr result;
        if (SendMessageTimeout(hwnd, msg, (IntPtr)wp, IntPtr.Zero, 2, 1000, out result) == IntPtr.Zero)
            throw new Exception("Window did not respond within 1000 ms: " + msg);
        return result.ToInt64();
    }
    public static long PrivateWorkingSet(IntPtr process)
    {
        const int Bytes = 2 * 1024 * 1024;
        IntPtr buffer = Marshal.AllocHGlobal(Bytes);
        try {
            if (!QueryWorkingSet(process, buffer, Bytes))
                throw new System.ComponentModel.Win32Exception();
            long count = Marshal.ReadIntPtr(buffer).ToInt64();
            long privatePages = 0;
            for (int i = 1; i <= count; i++) {
                if ((Marshal.ReadIntPtr(buffer, i * IntPtr.Size).ToInt64() & 0x100) == 0)
                    privatePages++;
            }
            return privatePages * Environment.SystemPageSize;
        } finally {
            Marshal.FreeHGlobal(buffer);
        }
    }
}
'@ -ReferencedAssemblies Accessibility

function Assert($Condition, [string]$Message) {
    if (!$Condition) { throw $Message }
}

function Wait-Until([scriptblock]$Condition, [string]$Failure, [int]$TimeoutMs = 5000) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        $result = & $Condition
        if ($result) { return $result }
        Start-Sleep -Milliseconds 5
    } while ($timer.ElapsedMilliseconds -lt $TimeoutMs)
    throw $Failure
}

function Find-Main {
    [DesktopSmoke]::FindClass([IntPtr]::Zero, [IntPtr]::Zero, 'MPEI.Lite.Win.Main')
}

function Start-Desktop {
    $script:launchTimer = [Diagnostics.Stopwatch]::StartNew()
    $startInfo = New-Object Diagnostics.ProcessStartInfo $executablePath
    $startInfo.UseShellExecute = $false
    $script:app = [Diagnostics.Process]::Start($startInfo)
    $script:window = Wait-Until {
        $candidate = Find-Main
        $ownerPid = 0
        if ($candidate -ne [IntPtr]::Zero -and [DesktopSmoke]::IsWindowVisible($candidate)) {
            [void][DesktopSmoke]::GetWindowThreadProcessId($candidate, [ref]$ownerPid)
            if ($ownerPid -eq $app.Id) { $candidate }
        }
    } 'Release did not show a window owned by the launched process'
    $launchTimer.Stop()
}

function Stop-Desktop {
    [void][DesktopSmoke]::PostMessage($window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
    Assert ($app.WaitForExit(5000) -and $app.ExitCode -eq 0) 'Application did not close normally'
}

Assert ((Find-Main) -eq [IntPtr]::Zero) 'Close the existing MPEI Lite Win instance before the smoke test'
$originalData = $env:LOCALAPPDATA
$scratch = Join-Path ([IO.Path]::GetTempPath()) "mpei-win-smoke-$([guid]::NewGuid())"
$env:LOCALAPPDATA = $scratch
$app = $null
try {
    Start-Desktop
    $firstMs = $launchTimer.ElapsedMilliseconds
    $dpi = [DesktopSmoke]::GetDpiForWindow($window)
    Assert ([DesktopSmoke]::AreDpiAwarenessContextsEqual(
        [DesktopSmoke]::GetWindowDpiAwarenessContext($window), [IntPtr](-4))) 'Expected Per-Monitor V2 DPI awareness'
    $tab = [DesktopSmoke]::FindClass($window, [IntPtr]::Zero, 'SysTabControl32')
    Assert (([DesktopSmoke]::Send($tab, 0x1304)) -eq 3) 'Expected three native tabs'
    Assert (([DesktopSmoke]::Send($tab, 0x130B)) -eq 0) 'Schedule should be selected at launch'
    if ($Profile) {
        $accessibleTabs = [DesktopSmoke]::AccessibleTabs($tab)
        Assert ($accessibleTabs -eq 3) "Expected three named MSAA page tabs, found $accessibleTabs"
        $dark = 1
        $darkFrameResult = [DesktopSmoke]::DwmSetWindowAttribute($window, 20, [ref]$dark, 4)
        if ($darkFrameResult -ge 0) {
            $dark = 0
            [void][DesktopSmoke]::DwmSetWindowAttribute($window, 20, [ref]$dark, 4)
        }
    }

    $probe = [DesktopSmoke]::GetDlgItem($window, 102)
    Assert ([DesktopSmoke]::IsWindowEnabled($probe)) 'Simulation should be available on Schedule'
    [void][DesktopSmoke]::Send($probe, 0x00F5)
    Assert (![DesktopSmoke]::IsWindowEnabled($probe)) 'Only the simulation action should be disabled'
    [void][DesktopSmoke]::Send($window, 0x0111, 102)
    [void][DesktopSmoke]::Send($tab, 0x0100, 0x27)
    Assert (([DesktopSmoke]::Send($tab, 0x130B)) -eq 1) 'Tab navigation stalled during the simulation'
    Assert (![DesktopSmoke]::IsWindowVisible($probe)) 'Schedule action appeared on BARS'
    Assert ([DesktopSmoke]::MoveWindow($window, 100, 120, 780, 500, $true)) 'Could not move and resize the main window'
    $geometry = New-Object DesktopSmoke+Rect
    [void][DesktopSmoke]::GetWindowRect($window, [ref]$geometry)

    [void][DesktopSmoke]::Send($window, 0x0111, 100)
    $settings = Wait-Until {
        $candidate = [IntPtr]::Zero
        do {
            $candidate = [DesktopSmoke]::FindClass([IntPtr]::Zero, $candidate, '#32770')
            if ($candidate -ne [IntPtr]::Zero -and
                [DesktopSmoke]::GetDlgItem($candidate, 103) -ne [IntPtr]::Zero) { return $candidate }
        } while ($candidate -ne [IntPtr]::Zero)
    } 'Native settings dialog did not open'
    $export = [DesktopSmoke]::GetDlgItem($settings, 103)
    Assert ([DesktopSmoke]::IsWindowEnabled($export)) 'Export should be independent of the simulation'
    [void][DesktopSmoke]::Send($export, 0x00F5)
    $data = Join-Path $scratch 'MPEI Lite Win'
    $log = Join-Path $data 'diagnostics/runtime.jsonl'
    $archive = Join-Path $data 'diagnostics/MPEI-Lite-Win-diagnostics.zip'
    [void](Wait-Until { Test-Path -LiteralPath $archive } 'Diagnostics ZIP was not created')
    [void][DesktopSmoke]::Send($settings, 0x0111, 2)
    Assert (([DesktopSmoke]::Send($tab, 0x130B)) -eq 1) 'Closing settings must preserve the selected tab'
    [void][DesktopSmoke]::Send($tab, 0x0100, 0x25)
    [void](Wait-Until { [DesktopSmoke]::IsWindowEnabled($probe) } 'Simulation did not complete')
    Assert (([array](Select-String -LiteralPath $log -SimpleMatch '"stage":"probe_finished"')).Count -eq 1) 'A duplicate simulation ran'

    [void][DesktopSmoke]::ShowWindow($window, 6)
    $startInfo = New-Object Diagnostics.ProcessStartInfo $executablePath
    $startInfo.UseShellExecute = $false
    $duplicate = [Diagnostics.Process]::Start($startInfo)
    Assert ($duplicate.WaitForExit(6000) -and $duplicate.ExitCode -eq 0) 'Second launch did not exit'
    [void](Wait-Until { ![DesktopSmoke]::IsIconic($window) } 'Second launch did not restore the first window')
    Stop-Desktop

    Start-Desktop
    $actual = New-Object DesktopSmoke+Rect
    [void][DesktopSmoke]::GetWindowRect($window, [ref]$actual)
    Assert ($actual.Left -eq $geometry.Left -and $actual.Top -eq $geometry.Top -and
        $actual.Right -eq $geometry.Right -and $actual.Bottom -eq $geometry.Bottom) 'Window geometry did not survive restart'

    if ($Profile) {
        $warm = @($launchTimer.ElapsedMilliseconds)
        Stop-Desktop
        foreach ($iteration in 1..8) {
            Start-Desktop
            $warm += $launchTimer.ElapsedMilliseconds
            if ($iteration -lt 8) { Stop-Desktop }
        }
        Start-Sleep -Seconds 2
        $app.Refresh()
        $cpuStart = $app.TotalProcessorTime
        $idle = [Diagnostics.Stopwatch]::StartNew()
        Start-Sleep -Seconds 15
        $app.Refresh()
        $idle.Stop()
        [pscustomobject]@{
            executable_bytes = (Get-Item -LiteralPath $executablePath).Length
            first_launch_ms = $firstMs
            warm_launch_ms = $warm
            dpi = $dpi
            accessible_tab_items = $accessibleTabs
            dwm_dark_frame_hresult = ('0x{0:X8}' -f $darkFrameResult)
            private_working_set_bytes = [DesktopSmoke]::PrivateWorkingSet($app.Handle)
            working_set_bytes = $app.WorkingSet64
            idle_wall_ms = $idle.ElapsedMilliseconds
            idle_cpu_ms = ($app.TotalProcessorTime - $cpuStart).TotalMilliseconds
            threads = $app.Threads.Count
            handles = $app.HandleCount
        } | ConvertTo-Json
    }
    Stop-Desktop
    'Windows desktop smoke passed.'
} finally {
    if ($app -and !$app.HasExited) {
        $app.Kill()
        [void]$app.WaitForExit(5000)
    }
    $env:LOCALAPPDATA = $originalData
    if (Test-Path -LiteralPath $scratch) {
        $verifiedScratch = (Resolve-Path -LiteralPath $scratch).Path
        if ($verifiedScratch -eq $scratch -and (Split-Path -Leaf $verifiedScratch) -match '^mpei-win-smoke-[0-9a-f-]{36}$') {
            Remove-Item -LiteralPath $verifiedScratch -Recurse -Force
        }
    }
}

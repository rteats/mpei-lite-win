param(
    [string]$Executable = 'target/release/mpei-lite-win.exe',
    [switch]$Profile,
    [switch]$ScheduleProfile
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
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool DeviceIoControl(Microsoft.Win32.SafeHandles.SafeFileHandle handle,
        uint code, IntPtr input, int inputSize, IntPtr output, int outputSize,
        IntPtr bytesReturned, IntPtr overlapped);
    [StructLayout(LayoutKind.Sequential)]
    struct Overlapped
    {
        public IntPtr Internal, InternalHigh;
        public long Offset;
        public IntPtr Event;
    }
    // A conflicting open on NTFS waits until this exclusive oplock is released.
    public sealed class SettingsOplock : IDisposable
    {
        readonly System.IO.FileStream file;
        readonly System.Threading.ManualResetEvent ready = new System.Threading.ManualResetEvent(false);
        readonly IntPtr overlapped = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(Overlapped)));
        readonly bool pending;
        public SettingsOplock(string path)
        {
            try {
                file = new System.IO.FileStream(path, System.IO.FileMode.Open, System.IO.FileAccess.ReadWrite,
                    System.IO.FileShare.ReadWrite | System.IO.FileShare.Delete, 4096, true);
                var request = new Overlapped { Event = ready.SafeWaitHandle.DangerousGetHandle() };
                Marshal.StructureToPtr(request, overlapped, false);
                if (DeviceIoControl(file.SafeFileHandle, 0x90000, IntPtr.Zero, 0, IntPtr.Zero, 0,
                    IntPtr.Zero, overlapped) || Marshal.GetLastWin32Error() != 997)
                    throw new Exception("Could not request the NTFS exclusive settings oplock");
                pending = true;
            } catch {
                Dispose();
                throw;
            }
        }
        public bool BreakRequested { get { return ready.WaitOne(0); } }
        public void Dispose()
        {
            if (file != null) file.Dispose();
            if (pending && !ready.WaitOne(1000))
                throw new Exception("The NTFS oplock did not complete when its file was closed");
            ready.Dispose();
            Marshal.FreeHGlobal(overlapped);
        }
    }
    [DllImport("user32.dll")]
    public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")]
    public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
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
    [DllImport("user32.dll", EntryPoint = "SendMessageTimeoutW", CharSet = CharSet.Unicode)]
    static extern IntPtr ReadTextTimeout(IntPtr hwnd, uint msg, IntPtr wp, System.Text.StringBuilder text,
                                         uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll", EntryPoint = "SendMessageTimeoutW", CharSet = CharSet.Unicode)]
    static extern IntPtr WriteTextTimeout(IntPtr hwnd, uint msg, IntPtr wp, string text,
                                          uint flags, uint timeout, out IntPtr result);
    public static void WriteText(IntPtr hwnd, string text)
    {
        IntPtr result;
        if (WriteTextTimeout(hwnd, 0xC, IntPtr.Zero, text, 2, 1000, out result) == IntPtr.Zero)
            throw new Exception("Could not write control text");
    }
    public static void RejectProxyConnections(System.Net.Sockets.TcpListener listener)
    {
        var server = new System.Threading.Thread(() => {
            byte[] reply = System.Text.Encoding.ASCII.GetBytes(
                "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            while (true) {
                System.Net.Sockets.TcpClient client;
                try { client = listener.AcceptTcpClient(); }
                catch (System.Net.Sockets.SocketException) { return; }
                catch (InvalidOperationException) { return; }
                using (client) {
                    try {
                        var stream = client.GetStream();
                        stream.ReadTimeout = 1000;
                        stream.WriteTimeout = 1000;
                        var buffer = new byte[4096];
                        if (stream.Read(buffer, 0, buffer.Length) > 0) {
                            stream.Write(reply, 0, reply.Length);
                            client.Client.Shutdown(System.Net.Sockets.SocketShutdown.Send);
                        }
                    } catch (System.IO.IOException) {}
                    catch (System.Net.Sockets.SocketException) {}
                }
            }
        });
        server.IsBackground = true;
        server.Start();
    }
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
    public static string ReadText(IntPtr hwnd)
    {
        var text = new System.Text.StringBuilder(512);
        IntPtr result;
        if (ReadTextTimeout(hwnd, 0xD, (IntPtr)text.Capacity, text, 2, 1000, out result) == IntPtr.Zero)
            throw new Exception("Could not read the status control");
        return text.ToString();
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
    param([int]$TimeoutMs = 5000)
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
    } 'Release did not show a window owned by the launched process' $TimeoutMs
    $launchTimer.Stop()
}

function Stop-Desktop {
    [void][DesktopSmoke]::PostMessage($window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
    Assert ($app.WaitForExit(5000) -and $app.ExitCode -eq 0) 'Application did not close normally'
}

function Open-Settings {
    [void][DesktopSmoke]::Send($window, 0x0111, 100)
    Wait-Until {
        $candidate = [IntPtr]::Zero
        do {
            $candidate = [DesktopSmoke]::FindClass([IntPtr]::Zero, $candidate, '#32770')
            if ($candidate -ne [IntPtr]::Zero) {
                $ownerPid = 0
                [void][DesktopSmoke]::GetWindowThreadProcessId($candidate, [ref]$ownerPid)
                if ($ownerPid -eq $app.Id -and [DesktopSmoke]::GetDlgItem($candidate, 103) -ne [IntPtr]::Zero) {
                    return $candidate
                }
            }
        } while ($candidate -ne [IntPtr]::Zero)
    } 'Native settings dialog did not open'
}

function Schedule-Control([int]$Id) {
    $control = [DesktopSmoke]::GetDlgItem($window, $Id)
    Assert ($control -ne [IntPtr]::Zero) "Missing schedule control $Id"
    $control
}

function Schedule-Click([int]$Id) {
    [void][DesktopSmoke]::Send((Schedule-Control $Id), 0x00F5)
}

function Write-ScheduleFixture([string]$Root, [string]$NorthDescription) {
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $moscow = [DateTime]::UtcNow.AddHours(3).Date
    $monday = $moscow.AddDays(-(([int]$moscow.DayOfWeek + 6) % 7))
    $group = @{ id = 321; name = 'Synthetic group'; kind = 'group'; description = '' }
    $room = @{ id = 322; name = 'Synthetic room'; kind = 'room'; description = '' }
    [void](New-Item -ItemType Directory -Force -Path (Join-Path $Root 'weeks'))
    $profile = @{ version = 1; data = @{
        selected = $group
        favorites = @(@{ target = $group; custom_name = 'Alias A' })
        recent = @($group, $room)
    } }
    $profile | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $Root 'profile.json') -Encoding ASCII
    @{ version = 1; data = @(
        @{ id = 331; name = 'Duplicate room'; kind = 'room'; description = $NorthDescription },
        @{ id = 332; name = 'Duplicate room'; kind = 'room'; description = 'South building' }
    ) } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $Root 'search-index.json') -Encoding ASCII
    foreach ($offset in @(0,-7)) {
        $start = $monday.AddDays($offset)
        $key = $start.ToString('yyyy-MM-dd', $culture)
        $lesson = @{ name = $(if ($offset -eq 0) { 'Cached algebra' } else { 'Historical algebra' });
            kind = 'lab'; start = '13:45'; end = '15:20'; room = 'Synthetic room'; lecturer = ''; groups = @() }
        $days = @(foreach ($day in 0..6) {
            $items = @()
            if ($day -eq 0) { $items = @($lesson) }
            @{ date = $start.AddDays($day).ToString('yyyy-MM-dd', $culture); lessons = $items }
        })
        @{ version = 1; data = @{ target = $group; week = $key; days = $days; fetched_at_ms = 42 } } |
            ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $Root "weeks/group-321-$key.json") -Encoding ASCII
    }
}

function Assert-WeekText([string]$Expected) {
    [void](Wait-Until { [DesktopSmoke]::ReadText((Schedule-Control 208)).Contains($Expected) } "Schedule did not render $Expected")
}

function Test-ScheduleResize {
    # Give cross-process rectangle calls physical pixels regardless of PowerShell's DPI mode.
    $previousDpiContext = [DesktopSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
    Assert ($previousDpiContext -ne [IntPtr]::Zero) 'Could not set the resize probe DPI context'
    try {
        $dpi = [DesktopSmoke]::GetDpiForWindow($window)
        $original = New-Object DesktopSmoke+Rect
        Assert ([DesktopSmoke]::GetWindowRect($window, [ref]$original)) 'Could not read the initial window rectangle'
        $listHeight = 0
        # The first size is the shell's minimum track size; the second must grow the results list.
        foreach ($size in @(@{ Width = 620; Height = 450 }, @{ Width = 760; Height = 540 })) {
            $width = [int][Math]::Round($size.Width * $dpi / 96)
            $height = [int][Math]::Round($size.Height * $dpi / 96)
            Assert ([DesktopSmoke]::MoveWindow($window, $original.Left, $original.Top, $width, $height, $true)) 'Could not resize the Schedule window'
            $frame = New-Object DesktopSmoke+Rect
            Assert ([DesktopSmoke]::GetWindowRect($window, [ref]$frame)) 'Could not read the resized window rectangle'
            Assert (($frame.Right - $frame.Left -eq $width) -and ($frame.Bottom - $frame.Top -eq $height)) 'Schedule window did not reach the requested size'
            foreach ($id in @(200, 201, 202, 203, 206, 207, 208, 215)) {
                $control = New-Object DesktopSmoke+Rect
                Assert ([DesktopSmoke]::GetWindowRect((Schedule-Control $id), [ref]$control)) "Could not read Schedule control $id"
                Assert ($control.Left -ge $frame.Left -and $control.Top -ge $frame.Top -and
                    $control.Right -le $frame.Right -and $control.Bottom -le $frame.Bottom -and
                    $control.Right -gt $control.Left -and $control.Bottom -gt $control.Top) "Schedule control $id clips at ${dpi} DPI and ${width}x${height}"
                if ($id -eq 203) {
                    $newHeight = $control.Bottom - $control.Top
                    Assert ($newHeight -gt $listHeight) 'Search results did not grow on resize'
                    $listHeight = $newHeight
                }
            }
        }
        Assert ([DesktopSmoke]::MoveWindow($window, $original.Left, $original.Top,
            ($original.Right - $original.Left), ($original.Bottom - $original.Top), $true)) 'Could not restore the Schedule window size'
        "Schedule resize smoke passed at ${dpi} DPI."
    } finally {
        [void][DesktopSmoke]::SetThreadDpiAwarenessContext($previousDpiContext)
    }
}

function Test-NativeSchedule {
    $root = Join-Path $data 'schedule'
    $northDescription = 'North building, laboratory for electrical machines and industrial power systems. Use the entrance near the central stairs and follow the signs to the second floor.'
    Write-ScheduleFixture $root $northDescription
    $originalProxy = $env:HTTPS_PROXY
    $originalNoProxy = $env:NO_PROXY
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $socket = $null
    try {
        # Hold a CONNECT on a private local port. No request goes to the university
        # and the release still exercises the same HTTPS and cancellation paths.
        $listener.Start()
        $env:HTTPS_PROXY = "http://127.0.0.1:$($listener.LocalEndpoint.Port)"
        $env:NO_PROXY = ''
        Start-Desktop
        Assert-WeekText 'Cached algebra'
        [void](Wait-Until { $listener.Pending() } 'The asynchronous refresh never opened its HTTPS proxy connection')
        $socket = $listener.AcceptTcpClient()
        Assert (![DesktopSmoke]::IsWindowEnabled((Schedule-Control 209))) 'Only refresh should be pending'
        Assert (([DesktopSmoke]::ReadText((Schedule-Control 213))).Contains('Alias A')) 'Selected target or favorite alias did not restore'
        Assert ([DesktopSmoke]::IsWindowEnabled((Schedule-Control 202))) 'Search blocked during network refresh'
        Assert (([DesktopSmoke]::Send((Schedule-Control 203), 0x018B)) -eq 2) 'Favorites and recents were not restored or deduplicated'
        Schedule-Click 210
        Assert-WeekText 'Historical algebra'
        # Old current-week completion must not replace the historical view.
        $socket.Close()
        $socket = $null
        [DesktopSmoke]::RejectProxyConnections($listener)
        Assert-WeekText 'Historical algebra'
        Schedule-Click 211
        Assert-WeekText 'Cached algebra'
        [void](Wait-Until { [DesktopSmoke]::IsWindowEnabled((Schedule-Control 209)) } 'Offline retry did not become available' 12000)
        Assert-WeekText 'Cached algebra'

        [DesktopSmoke]::WriteText((Schedule-Control 200), 'Duplicate room')
        Assert (([DesktopSmoke]::Send((Schedule-Control 203), 0x018B)) -eq 2) 'Same-name targets should remain distinct'
        $separator = [char]0x00B7
        Assert (([DesktopSmoke]::ReadText((Schedule-Control 216))) -eq "Duplicate room $separator $northDescription") 'The long result summary was truncated'
        [void][DesktopSmoke]::Send((Schedule-Control 203), 0x0186, 1)
        [void][DesktopSmoke]::Send($window, 0x0111, (203 + 65536)) # LBN_SELCHANGE.
        Assert (([DesktopSmoke]::ReadText((Schedule-Control 216))) -eq "Duplicate room $separator South building") 'The second result summary is missing'
        [DesktopSmoke]::WriteText((Schedule-Control 200), 'Alias A')
        Assert (([DesktopSmoke]::Send((Schedule-Control 203), 0x018B)) -eq 1) 'Cached favorite-name search did not respond immediately'
        [DesktopSmoke]::WriteText((Schedule-Control 206), 'Draft alias')
        [void](Wait-Until { [DesktopSmoke]::ReadText((Schedule-Control 215)).Length -eq 0 } 'The asynchronous search did not complete')
        Assert (([DesktopSmoke]::ReadText((Schedule-Control 206))) -eq 'Draft alias') 'Search completion overwrote an unsaved favorite name'
        $category = Schedule-Control 201
        [void][DesktopSmoke]::Send($category, 0x014E, 3) # Room filter.
        [void][DesktopSmoke]::Send($window, 0x0111, (201 + 65536)) # CBN_SELCHANGE.
        Assert (([DesktopSmoke]::Send((Schedule-Control 203), 0x018B)) -eq 0) 'Category filter leaked a favorite from another type'
        [void][DesktopSmoke]::Send($category, 0x014E, 1)
        [void][DesktopSmoke]::Send($window, 0x0111, (201 + 65536))
        Assert (([DesktopSmoke]::Send((Schedule-Control 203), 0x018B)) -eq 1) 'Group filter dropped its favorite'
        [DesktopSmoke]::WriteText((Schedule-Control 206), 'Alias B')
        Schedule-Click 207
        # Close immediately to exercise the FIFO persistence barrier.
        Stop-Desktop
        Start-Desktop
        Assert-WeekText 'Cached algebra'
        Assert (([DesktopSmoke]::ReadText((Schedule-Control 213))).Contains('Alias B')) 'Custom name did not survive close and restart'
        [void](Wait-Until { [DesktopSmoke]::IsWindowEnabled((Schedule-Control 209)) } 'The refresh action did not recover after restart')
        [void][DesktopSmoke]::Send((Schedule-Control 203), 0x0186, 1) # LB_SETCURSEL.
        Schedule-Click 204
        [void](Wait-Until {
            ([DesktopSmoke]::ReadText((Schedule-Control 213))).Contains('Synthetic room') -and
            [DesktopSmoke]::IsWindowEnabled((Schedule-Control 209))
        } 'Uncached offline target did not expose a retry')
        Assert (([DesktopSmoke]::ReadText((Schedule-Control 208))).Length -eq 0) 'Uncached target displayed the old target week'
        [void][DesktopSmoke]::Send((Schedule-Control 203), 0x0186, 0)
        Schedule-Click 204
        Assert-WeekText 'Cached algebra'
        Stop-Desktop
        if ($ScheduleProfile) {
            $samples = @(foreach ($iteration in 1..5) {
                $cachedTimer = [Diagnostics.Stopwatch]::StartNew()
                Start-Desktop
                Assert-WeekText 'Cached algebra'
                $cachedTimer.Stop()
                [pscustomobject]@{ shell_ms = $launchTimer.ElapsedMilliseconds; cached_week_ms = $cachedTimer.ElapsedMilliseconds }
                [void](Wait-Until { [DesktopSmoke]::IsWindowEnabled((Schedule-Control 209)) } 'Profiling refresh did not settle')
                if ($iteration -lt 5) { Stop-Desktop }
            })
            $app.Refresh()
            $cpu = $app.TotalProcessorTime
            $idle = [Diagnostics.Stopwatch]::StartNew()
            Start-Sleep -Seconds 5
            $app.Refresh()
            $idle.Stop()
            'Schedule release profile (warm OS cache, offline proxy, synthetic week):'
            [pscustomobject]@{
                executable_bytes = (Get-Item -LiteralPath $executablePath).Length
                dpi = [DesktopSmoke]::GetDpiForWindow($window)
                samples = $samples
                private_working_set_bytes = [DesktopSmoke]::PrivateWorkingSet($app.Handle)
                total_working_set_bytes = $app.WorkingSet64
                idle_ms = $idle.ElapsedMilliseconds
                idle_cpu_ms = ($app.TotalProcessorTime - $cpu).TotalMilliseconds
            } | ConvertTo-Json -Depth 4 -Compress
            Stop-Desktop
        }
        Start-Desktop
        Assert-WeekText 'Cached algebra'
        $originalProfile = Join-Path $root 'profile.json'
        $previousProfile = Join-Path $root 'profile-before-failure.json'
        Move-Item -LiteralPath $originalProfile -Destination $previousProfile
        [void](New-Item -ItemType Directory -Path $originalProfile)
        [DesktopSmoke]::WriteText((Schedule-Control 206), 'Unwritten alias')
        Schedule-Click 207
        [void][DesktopSmoke]::PostMessage($window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
        $closeAgain = -join (@(0x041f, 0x043e, 0x0432, 0x0442, 0x043e, 0x0440, 0x043d, 0x043e, 0x0435) | ForEach-Object { [char]$_ })
        [void](Wait-Until {
            [DesktopSmoke]::ReadText((Schedule-Control 215)).Contains($closeAgain)
        } 'Failed schedule preference write was not reported during close')
        Assert (!$app.HasExited) 'Shutdown must wait for acknowledgment of the failure'
        Stop-Desktop # A second close explicitly discards this failed revision.
        Assert ((Get-Content -LiteralPath $previousProfile -Raw).Contains('Alias B')) 'The prior preferences were not preserved'
        'Windows native schedule smoke passed.'
    } finally {
        if ($socket) { $socket.Close() }
        $listener.Stop()
        $env:HTTPS_PROXY = $originalProxy
        $env:NO_PROXY = $originalNoProxy
    }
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
    Test-ScheduleResize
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

    $settings = Open-Settings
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

    $settingsFile = Join-Path $data 'settings.json'
    $savedContents = Get-Content -LiteralPath $settingsFile -Raw
    $oplock = New-Object DesktopSmoke+SettingsOplock $settingsFile
    try {
        Start-Desktop -TimeoutMs 1500
        $slowSettingsMs = $launchTimer.ElapsedMilliseconds
        [void](Wait-Until { $oplock.BreakRequested } 'The settings read did not block on the oplock')
        $slowTab = [DesktopSmoke]::FindClass($window, [IntPtr]::Zero, 'SysTabControl32')
        [void][DesktopSmoke]::Send($slowTab, 0x0100, 0x27)
        Assert (([DesktopSmoke]::Send($slowTab, 0x130B)) -eq 1) 'The UI stalled during the settings read'
        Assert ([DesktopSmoke]::MoveWindow($window, 150, 160, 710, 460, $true)) 'Could not move the shown window'
        $duringRead = New-Object DesktopSmoke+Rect
        [void][DesktopSmoke]::GetWindowRect($window, [ref]$duringRead)
    } finally {
        $oplock.Dispose()
    }
    [void](Wait-Until { Select-String -LiteralPath $log -SimpleMatch '"stage":"settings_late"' -Quiet } 'Late settings completion did not reach the UI')
    $afterRead = New-Object DesktopSmoke+Rect
    [void][DesktopSmoke]::GetWindowRect($window, [ref]$afterRead)
    Assert ($afterRead.Equals($duringRead)) 'The late read changed the on-screen window geometry'
    Stop-Desktop
    $movedContents = Get-Content -LiteralPath $settingsFile -Raw
    Assert ($movedContents -ne $savedContents) 'The user-adjusted fallback geometry was not saved'
    $geometry = $duringRead

    $oplock = New-Object DesktopSmoke+SettingsOplock $settingsFile
    try {
        Start-Desktop -TimeoutMs 1500
        [void](Wait-Until { $oplock.BreakRequested } 'The second settings read did not block on the oplock')
        Stop-Desktop
    } finally {
        $oplock.Dispose()
    }
    Assert ((Get-Content -LiteralPath $settingsFile -Raw) -eq $movedContents) 'Closing during startup replaced saved placement'

    $oplock = New-Object DesktopSmoke+SettingsOplock $settingsFile
    try {
        Start-Desktop -TimeoutMs 1500
        [void](Wait-Until { $oplock.BreakRequested } 'The third settings read did not block on the oplock')
    } finally {
        $oplock.Dispose()
    }
    [void](Wait-Until {
        @(Select-String -LiteralPath $log -SimpleMatch '"stage":"settings_late"').Count -eq 2
    } 'The untouched fallback did not receive the late settings')
    Stop-Desktop
    Assert ((Get-Content -LiteralPath $settingsFile -Raw) -eq $movedContents) 'The untouched fallback replaced saved placement'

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
            blocked_settings_launch_ms = $slowSettingsMs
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

    $diagnosticsDirectory = Join-Path $data 'diagnostics'
    Move-Item -LiteralPath $diagnosticsDirectory -Destination (Join-Path $data 'diagnostics-before-failure')
    Set-Content -LiteralPath $diagnosticsDirectory -Value 'test fixture blocking diagnostics writes'
    Start-Desktop
    $probe = [DesktopSmoke]::GetDlgItem($window, 102)
    [void][DesktopSmoke]::Send($probe, 0x00F5)
    Assert (![DesktopSmoke]::IsWindowEnabled($probe)) 'The simulation should disable its action'
    $dialog = Open-Settings
    $export = [DesktopSmoke]::GetDlgItem($dialog, 103)
    $exportStatus = [DesktopSmoke]::GetDlgItem($dialog, 104)
    Assert ($export -ne [IntPtr]::Zero -and $exportStatus -ne [IntPtr]::Zero) 'Expected the diagnostic export action and status'
    [void][DesktopSmoke]::Send($export, 0x00F5)
    [void](Wait-Until {
        $status = [DesktopSmoke]::ReadText($exportStatus)
        $status.Length -gt 0 -and !$status.EndsWith([string][char]0x2026) -and [DesktopSmoke]::IsWindowEnabled($export)
    } 'Failed export did not show an error and re-enable its action')
    Assert ((Get-Item -LiteralPath $diagnosticsDirectory) -is [IO.FileInfo]) 'The failure fixture was replaced'
    [void](Wait-Until { [DesktopSmoke]::IsWindowEnabled($probe) } 'Failed simulation did not re-enable its action')
    Stop-Desktop
    Test-NativeSchedule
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

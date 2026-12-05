param(
    [string]$Executable = 'target/release/mpei-lite-win.exe',
    [switch]$Profile,
    [switch]$ScheduleProfile,
    [switch]$WebViewProfile,
    [switch]$BarsCachedProfile,
    [ValidateRange(1, 600)][int]$ScheduleIdleSeconds = 5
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
    public static string AccessibleName(IntPtr hwnd, int child)
    {
        Guid iid = typeof(Accessibility.IAccessible).GUID;
        object accessible;
        int hr = AccessibleObjectFromWindow(hwnd, unchecked((uint)-4), ref iid, out accessible);
        Marshal.ThrowExceptionForHR(hr);
        return ((Accessibility.IAccessible)accessible).get_accName(child);
    }
    public static long Send(IntPtr hwnd, uint msg, int wp = 0, int lp = 0)
    {
        IntPtr result;
        if (SendMessageTimeout(hwnd, msg, (IntPtr)wp, (IntPtr)lp, 2, 1000, out result) == IntPtr.Zero)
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

function Find-DesktopDialog([int]$ControlId) {
    Wait-Until {
        $candidate = [IntPtr]::Zero
        do {
            $candidate = [DesktopSmoke]::FindClass([IntPtr]::Zero, $candidate, '#32770')
            if ($candidate -ne [IntPtr]::Zero) {
                $ownerPid = 0
                [void][DesktopSmoke]::GetWindowThreadProcessId($candidate, [ref]$ownerPid)
                if ($ownerPid -eq $app.Id -and [DesktopSmoke]::IsWindowVisible($candidate) -and
                    [DesktopSmoke]::GetDlgItem($candidate, $ControlId) -ne [IntPtr]::Zero) {
                    return $candidate
                }
            }
        } while ($candidate -ne [IntPtr]::Zero)
    } "Native dialog with control $ControlId did not open"
}

function Open-Settings {
    [void][DesktopSmoke]::Send($window, 0x0111, 100)
    Find-DesktopDialog 103
}

function Schedule-Control([int]$Id) {
    $control = [DesktopSmoke]::GetDlgItem($window, $Id)
    Assert ($control -ne [IntPtr]::Zero) "Missing schedule control $Id"
    $control
}

function Schedule-Click([int]$Id) {
    [void][DesktopSmoke]::Send((Schedule-Control $Id), 0x00F5)
}

function Show-ScheduleSearch {
    if (![DesktopSmoke]::IsWindowVisible((Schedule-Control 200))) {
        Schedule-Click 218
    }
    Assert ([DesktopSmoke]::IsWindowVisible((Schedule-Control 200))) 'Search panel did not open'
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
            kind = 'lab'; start = '09:20'; end = '10:55'; room = 'Synthetic room';
            lecturer = 'Synthetic Instructor'; groups = @('Synthetic group') }
        $days = @(foreach ($day in 0..6) {
            $items = @()
            if ($day -eq 0) {
                $items = @($lesson)
                if ($offset -eq 0) {
                    $items += @{ name = 'Parallel optics'; kind = 'lecture'; start = '09:20'; end = '10:55'; room = 'Room 2'; lecturer = ''; groups = @() }
                    $items += @{ name = 'Off-slot consultation'; kind = ''; start = '10:30'; end = '10:50'; room = ''; lecturer = ''; groups = @() }
                }
            }
            if ($offset -eq 0 -and $day -eq 1) {
                $items = @(@{ name = 'Tuesday exercise'; kind = 'practice'; start = '09:20'; end = '10:55'; room = ''; lecturer = ''; groups = @() })
            }
            if ($offset -eq 0 -and $day -eq 6) {
                $items = @(@{ name = 'Sunday seminar'; kind = 'practice'; start = '20:30'; end = '22:05'; room = ''; lecturer = ''; groups = @() })
            }
            @{ date = $start.AddDays($day).ToString('yyyy-MM-dd', $culture); lessons = $items }
        })
        @{ version = 1; data = @{ target = $group; week = $key; days = $days; fetched_at_ms = 1796083200000 } } |
            ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $Root "weeks/group-321-$key.json") -Encoding ASCII
    }
}

function Assert-Timetable([int]$Rows, [int]$Columns) {
    $grid = Schedule-Control 208
    Assert ([DesktopSmoke]::FindClass($window, [IntPtr]::Zero, 'SysListView32') -eq $grid) 'The weekly timetable is not a native report ListView'
    $header = [IntPtr][DesktopSmoke]::Send($grid, 0x101F) # LVM_GETHEADER
    Assert ($header -ne [IntPtr]::Zero) 'Timetable is missing its native column header'
    try {
        [void](Wait-Until {
            [DesktopSmoke]::IsWindowVisible($grid) -and [DesktopSmoke]::Send($grid, 0x1004) -eq $Rows -and
                [DesktopSmoke]::Send($header, 0x1200) -eq $Columns
        } "Timetable did not render $Rows rows and $Columns columns")
    } catch {
        $actualRows = [DesktopSmoke]::Send($grid, 0x1004)
        $actualColumns = [DesktopSmoke]::Send($header, 0x1200)
        $status = [DesktopSmoke]::ReadText((Schedule-Control 214))
        $active = [DesktopSmoke]::ReadText((Schedule-Control 213))
        throw "$_. Observed $actualRows rows, $actualColumns columns. Target/week: $active. Status: $status. Call site: $($_.ScriptStackTrace)"
    }
}

function Open-WeekPicker {
    Assert ([DesktopSmoke]::PostMessage($window, 0x0111, [IntPtr]217, [IntPtr]::Zero)) 'Could not open the week picker'
    Find-DesktopDialog 301
}

function Close-ScheduleDialog([IntPtr]$Dialog, [int]$Action) {
    [void][DesktopSmoke]::Send($Dialog, 0x0111, $Action)
    [void](Wait-Until { ![DesktopSmoke]::IsWindowVisible($Dialog) } 'The Schedule dialog did not close')
}

function Open-FirstLesson([ValidateSet("Monday", "Parallel", "Tuesday", "OffSlot", "Sunday")][string]$Cell = "Monday") {
    # Select the first Monday cell by its header boundary, then activate it using Enter.
    $grid = Schedule-Control 208
    [void][DesktopSmoke]::Send($grid, 0x1014, -4096, -4096) # LVM_SCROLL back to the first cell.
    $header = [IntPtr][DesktopSmoke]::Send($grid, 0x101F)
    $gridRect = New-Object DesktopSmoke+Rect
    $headerRect = New-Object DesktopSmoke+Rect
    $oldDpi = [DesktopSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
    try {
        Assert ([DesktopSmoke]::GetWindowRect($grid, [ref]$gridRect)) 'Could not locate the timetable'
        Assert ([DesktopSmoke]::GetWindowRect($header, [ref]$headerRect)) 'Could not locate the timetable header'
    } finally {
        [void][DesktopSmoke]::SetThreadDpiAwarenessContext($oldDpi)
    }
    $x = 10 + [DesktopSmoke]::Send($grid, 0x101D) # LVM_GETCOLUMNWIDTH, period gutter
    $y = 8 + $headerRect.Bottom - $gridRect.Top
    $point = [IntPtr](($y -shl 16) -bor $x)
    Assert ([DesktopSmoke]::PostMessage($grid, 0x0201, [IntPtr]1, $point)) 'Could not select the first lesson'
    Assert ([DesktopSmoke]::PostMessage($grid, 0x0202, [IntPtr]::Zero, $point)) 'Could not release the timetable click'
    [void](Wait-Until { [DesktopSmoke]::Send($grid, 0x100C, -1, 1) -eq 0 } 'The first row did not get focus')
    if ($Cell -eq 'Tuesday') {
        Assert ([DesktopSmoke]::PostMessage($grid, 0x0100, [IntPtr]0x27, [IntPtr]::Zero)) 'Could not move right to Tuesday'
    } elseif ($Cell -in @('OffSlot', 'Sunday')) {
        Assert ([DesktopSmoke]::PostMessage($grid, 0x0100, [IntPtr]0x28, [IntPtr]::Zero)) 'Could not move down to the next start time'
        [void](Wait-Until { [DesktopSmoke]::Send($grid, 0x100C, -1, 1) -eq 1 } 'Down did not focus the off-slot row')
        if ($Cell -eq 'Sunday') {
            Assert ([DesktopSmoke]::PostMessage($grid, 0x0100, [IntPtr]0x25, [IntPtr]::Zero)) 'Could not wrap left to Sunday'
            [void](Wait-Until { [DesktopSmoke]::Send($grid, 0x100C, -1, 1) -eq 7 } 'Left did not wrap to Sunday period 7')
        }
    }
    Assert ([DesktopSmoke]::PostMessage($grid, 0x0100, [IntPtr]0x0D, [IntPtr]::Zero)) 'Could not activate the selected lesson'
    if ($Cell -in @('Monday', 'Parallel')) {
        $picker = Find-DesktopDialog 309
        $list = [DesktopSmoke]::GetDlgItem($picker, 309)
        Assert ([DesktopSmoke]::Send($list, 0x018B) -eq 2) 'The slot picker must contain both simultaneous lessons'
        if ($Cell -eq 'Parallel') {
            [void][DesktopSmoke]::Send($list, 0x0100, 0x28) # Down selects the second lesson.
            Assert ([DesktopSmoke]::Send($list, 0x0188) -eq 1) 'Down did not select the second lesson in the native list'
        }
        Assert ([DesktopSmoke]::PostMessage($list, 0x0100, [IntPtr]0x0D, [IntPtr]::Zero)) 'Could not open the highlighted lesson'
    }
    Find-DesktopDialog 302
}

function Test-ScheduleResize {
    # Give cross-process rectangle calls physical pixels regardless of PowerShell's DPI mode.
    $previousDpiContext = [DesktopSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
    Assert ($previousDpiContext -ne [IntPtr]::Zero) 'Could not set the resize probe DPI context'
    try {
        $dpi = [DesktopSmoke]::GetDpiForWindow($window)
        $original = New-Object DesktopSmoke+Rect
        Assert ([DesktopSmoke]::GetWindowRect($window, [ref]$original)) 'Could not read the initial window rectangle'
        $wasSearchVisible = [DesktopSmoke]::IsWindowVisible((Schedule-Control 200))
        Show-ScheduleSearch
        $listHeight = 0
        # The first size is the shell's minimum track size; the second must grow the results list.
        foreach ($size in @(@{ Width = 620; Height = 450 }, @{ Width = 760; Height = 540 })) {
            $width = [int][Math]::Round($size.Width * $dpi / 96)
            $height = [int][Math]::Round($size.Height * $dpi / 96)
            Assert ([DesktopSmoke]::MoveWindow($window, $original.Left, $original.Top, $width, $height, $true)) 'Could not resize the Schedule window'
            $frame = New-Object DesktopSmoke+Rect
            Assert ([DesktopSmoke]::GetWindowRect($window, [ref]$frame)) 'Could not read the resized window rectangle'
            Assert (($frame.Right - $frame.Left -eq $width) -and ($frame.Bottom - $frame.Top -eq $height)) 'Schedule window did not reach the requested size'
            foreach ($id in @(200, 201, 202, 203, 204, 205, 206, 207, 208, 209, 213, 214, 215, 216, 217, 218)) {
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
        $narrowGrid = New-Object DesktopSmoke+Rect
        [void][DesktopSmoke]::GetWindowRect((Schedule-Control 208), [ref]$narrowGrid)
        Schedule-Click 218
        $wideGrid = New-Object DesktopSmoke+Rect
        [void][DesktopSmoke]::GetWindowRect((Schedule-Control 208), [ref]$wideGrid)
        Assert (($wideGrid.Right - $wideGrid.Left) -gt ($narrowGrid.Right - $narrowGrid.Left)) 'Hiding search did not expand the timetable'
        if ($wasSearchVisible) { Show-ScheduleSearch }
        Assert ([DesktopSmoke]::MoveWindow($window, $original.Left, $original.Top,
            ($original.Right - $original.Left), ($original.Bottom - $original.Top), $true)) 'Could not restore the Schedule window size'
        "Schedule resize smoke passed at ${dpi} DPI."
    } finally {
        [void][DesktopSmoke]::SetThreadDpiAwarenessContext($previousDpiContext)
    }
}

function Measure-ResizeRoundTrips {
    $oldDpi = [DesktopSmoke]::SetThreadDpiAwarenessContext([IntPtr](-4))
    Assert ($oldDpi -ne [IntPtr]::Zero) 'Could not set the responsiveness probe DPI context'
    try {
        $frame = New-Object DesktopSmoke+Rect
        Assert ([DesktopSmoke]::GetWindowRect($window, [ref]$frame)) 'Could not read the original responsiveness probe bounds'
        $width = $frame.Right - $frame.Left
        $height = $frame.Bottom - $frame.Top
        $step = [int]([DesktopSmoke]::GetDpiForWindow($window) / 2)
        foreach ($index in 1..16) {
            $timer = [Diagnostics.Stopwatch]::StartNew()
            Assert ([DesktopSmoke]::MoveWindow($window, $frame.Left, $frame.Top,
                ($width + ($index % 2) * $step), $height, $true)) 'Could not resize the loaded timetable spot check'
            [void][DesktopSmoke]::Send($window, 0x0000) # WM_NULL, with a bounded native send
            $timer.Stop()
            [Math]::Round($timer.Elapsed.TotalMilliseconds, 2)
        }
    } finally {
        [void][DesktopSmoke]::SetThreadDpiAwarenessContext($oldDpi)
    }
}

function Test-NativeBars {
    $oldProxy = $env:HTTPS_PROXY
    $oldNoProxy = $env:NO_PROXY
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $socket = $null
    try {
        $listener.Start()
        $env:HTTPS_PROXY = "http://127.0.0.1:$($listener.LocalEndpoint.Port)"
        $env:NO_PROXY = ''
        Start-Desktop
        $signIn = 326
        Assert ([DesktopSmoke]::GetDlgItem($window, $signIn) -eq [IntPtr]::Zero) 'BARS created controls during Schedule startup'
        Assert (!(Test-Path -LiteralPath (Join-Path $data 'bars'))) 'BARS touched the vault during Schedule startup'
        $tab = [DesktopSmoke]::FindClass($window, [IntPtr]::Zero, 'SysTabControl32')
        $timer = [Diagnostics.Stopwatch]::StartNew()
        [void][DesktopSmoke]::Send($tab, 0x0100, 0x27)
        $login = [DesktopSmoke]::GetDlgItem($window, $signIn)
        [void](Wait-Until { $login -ne [IntPtr]::Zero -and [DesktopSmoke]::IsWindowEnabled($login) } 'The lazy native BARS login did not become ready')
        $timer.Stop()
        Assert (!$listener.Pending()) 'Opening an empty BARS vault should not make a network request'
        Assert ([DesktopSmoke]::Send([DesktopSmoke]::GetDlgItem($window, 325), 0x00F0) -eq 0) 'Password storage was checked by default'
        [void][DesktopSmoke]::Send($login, 0x00F5)
        Assert (!$listener.Pending()) 'An empty form attempted sign-in'
        [DesktopSmoke]::WriteText([DesktopSmoke]::GetDlgItem($window, 322), 'synthetic-smoke-user')
        [DesktopSmoke]::WriteText([DesktopSmoke]::GetDlgItem($window, 324), 'synthetic-smoke-password')
        [void][DesktopSmoke]::Send($login, 0x00F5)
        [void](Wait-Until { $listener.Pending() } 'The synthetic sign-in did not reach the isolated HTTPS proxy')
        $socket = $listener.AcceptTcpClient()
        Assert (![DesktopSmoke]::IsWindowEnabled($login)) 'A duplicate sign-in could be submitted'
        [void][DesktopSmoke]::Send($window, 0x0111, $signIn)
        Assert (!$listener.Pending()) 'Duplicate sign-in made a second request'
        [void][DesktopSmoke]::Send([DesktopSmoke]::GetDlgItem($window, 333), 0x00F5)
        [void](Wait-Until { [DesktopSmoke]::IsWindowEnabled($login) } 'Cancel did not release the native login form')
        Assert (!(Test-Path -LiteralPath (Join-Path $data 'bars'))) 'An unverified login touched the private vault'
        # Complete a genuine network failure using only the isolated proxy,
        # then immediately export through the real Settings command.
        $socket.Dispose()
        $socket = $null
        [DesktopSmoke]::RejectProxyConnections($listener)
        [DesktopSmoke]::WriteText([DesktopSmoke]::GetDlgItem($window, 324), 'synthetic-smoke-password')
        [void][DesktopSmoke]::Send($login, 0x00F5)
        [void](Wait-Until { [DesktopSmoke]::IsWindowEnabled($login) } 'Synthetic connection failure did not finish')
        $dialog = Open-Settings
        [void][DesktopSmoke]::Send([DesktopSmoke]::GetDlgItem($dialog, 103), 0x00F5)
        $field = [DesktopSmoke]::GetDlgItem($dialog, 105)
        $expectedArchive = Join-Path (Join-Path $data 'diagnostics') 'MPEI-Lite-Win-diagnostics.zip'
        [void](Wait-Until { [DesktopSmoke]::ReadText($field) -eq $expectedArchive } 'The Settings path field did not show the exported archive')
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $bundle = [IO.Compression.ZipFile]::OpenRead($expectedArchive)
        try {
            $entry = $bundle.GetEntry('runtime.jsonl')
            Assert ($null -ne $entry) 'Exported archive is missing the runtime journal'
            $stream = [IO.StreamReader]::new($entry.Open())
            try { $journal = $stream.ReadToEnd() } finally { $stream.Dispose() }
            $events = @($journal -split '\r?\n' | Where-Object { $_.Trim().Length -gt 0 } | ForEach-Object { ConvertFrom-Json $_ })
            Assert (@($events | Where-Object { $_.stage -eq 'bars' -and $_.bars.stage -eq 'protected_storage' }).Count -gt 0) 'Missing completed BARS storage event'
            Assert (@($events | Where-Object { $_.stage -eq 'bars' -and $_.bars.stage -eq 'login_form' -and $_.bars.network -eq 'connection' }).Count -gt 0) 'Missing classified BARS connection failure'
            foreach ($private in @('synthetic-smoke-user', 'synthetic-smoke-password', 'bars.mpei.ru', 'studentID=')) {
                Assert (!$journal.Contains($private)) 'Exported BARS diagnostics contained a sensitive fixture value'
            }
        } finally { $bundle.Dispose() }
        [void][DesktopSmoke]::Send($dialog, 0x0111, 2)
        [void][DesktopSmoke]::Send($tab, 0x0100, 0x25)
        Assert ([DesktopSmoke]::Send($tab, 0x130B) -eq 0 -and ![DesktopSmoke]::IsWindowVisible($login)) 'Could not return from BARS to Schedule'
        $barsDpi = [DesktopSmoke]::GetDpiForWindow($window)
        Stop-Desktop
        [pscustomobject]@{
            bars_empty_vault_login_ready_ms = $timer.ElapsedMilliseconds
            bars_controls_on_schedule_start = 0
            dpi = $barsDpi
        } | ConvertTo-Json
    } finally {
        if ($socket) { $socket.Dispose() }
        $listener.Stop()
        $env:HTTPS_PROXY = $oldProxy
        $env:NO_PROXY = $oldNoProxy
    }
}

function Test-BarsCleanupRecovery {
    # Simulate a previous run that left durable cleanup intent beside a
    # vault file Windows still has open without delete sharing.
    $vault = Join-Path $data 'bars'
    $marker = Join-Path $data 'bars.cleanup-pending'
    [void](New-Item -ItemType Directory -Force -Path $vault)
    [void](New-Item -ItemType File -Force -Path $marker)
    $pointer = Join-Path $vault 'active.bin'
    Set-Content -LiteralPath $pointer -Value 'synthetic locked pointer'
    $lock = [IO.File]::Open($pointer, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
    try {
        Start-Desktop
        Assert ([DesktopSmoke]::GetDlgItem($window, 326) -eq [IntPtr]::Zero) 'Delayed BARS cleanup changed Schedule startup'
        Assert ([DesktopSmoke]::PostMessage($window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)) 'Could not request application exit'
        $retry = Wait-Until {
            if ($app.HasExited) { throw 'Exit silently accepted unresolved protected deletion' }
            $button = [DesktopSmoke]::GetDlgItem($window, 334)
            $signIn = [DesktopSmoke]::GetDlgItem($window, 326)
            if ($button -ne [IntPtr]::Zero -and [DesktopSmoke]::IsWindowVisible($button) -and
                [DesktopSmoke]::IsWindowEnabled($button) -and ![DesktopSmoke]::IsWindowVisible($signIn)) {
                $button
            }
        } 'Exit did not show the BARS cleanup retry'
        $login = [DesktopSmoke]::GetDlgItem($window, 326)
        [void][DesktopSmoke]::Send($retry, 0x00F5)
        [void](Wait-Until { [DesktopSmoke]::IsWindowEnabled($retry) } 'Failed retry did not release its action')
        Assert ((Test-Path -LiteralPath $marker) -and ![DesktopSmoke]::IsWindowVisible($login)) 'A locked retry published the old account'
    } finally {
        $lock.Dispose()
    }
    [void][DesktopSmoke]::Send($retry, 0x00F5)
    [void](Wait-Until {
        # Check the completed UI phase first. NTFS may report AccessDenied
        # while a file is delete-pending and its final handle is still open.
        [DesktopSmoke]::IsWindowVisible($login) -and !(Test-Path -LiteralPath $marker) -and !(Test-Path -LiteralPath $vault)
    } 'Successful retry did not clear the vault and restore the sign-in form')
    Stop-Desktop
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
        $cachedTimer = [Diagnostics.Stopwatch]::StartNew()
        Start-Desktop
        Assert-Timetable 8 8 # Seven standard periods and an off-slot row; Sunday is populated.
        $cachedTimer.Stop()
        $firstTimetable = [pscustomobject]@{ shell_ms = $launchTimer.ElapsedMilliseconds; cached_week_ms = $cachedTimer.ElapsedMilliseconds }
        [void](Wait-Until { $listener.Pending() } 'The asynchronous refresh never opened its HTTPS proxy connection')
        $socket = $listener.AcceptTcpClient()
        Assert (![DesktopSmoke]::IsWindowEnabled((Schedule-Control 209))) 'Only refresh should be pending'
        Assert (([DesktopSmoke]::ReadText((Schedule-Control 213))).Contains('Alias A')) 'Selected target or favorite alias did not restore'
        $cacheSource = -join (@(0x041A, 0x044D, 0x0448) | ForEach-Object { [char]$_ })
        $moscowTime = -join (@(0x041C, 0x0421, 0x041A) | ForEach-Object { [char]$_ })
        $weekStatus = [DesktopSmoke]::ReadText((Schedule-Control 214))
        Assert ($weekStatus.Contains($cacheSource) -and $weekStatus.Contains($moscowTime)) 'Cached timetable freshness/source is missing'
        $resizeRoundTrips = if ($ScheduleProfile) { @(Measure-ResizeRoundTrips) }
        Show-ScheduleSearch
        Assert ([DesktopSmoke]::IsWindowEnabled((Schedule-Control 202))) 'Search blocked during network refresh'
        Assert (([DesktopSmoke]::Send((Schedule-Control 203), 0x018B)) -eq 2) 'Favorites and recents were not restored or deduplicated'

        $weekBefore = [DesktopSmoke]::ReadText((Schedule-Control 213))
        $picker = Open-WeekPicker
        $calendar = [DesktopSmoke]::GetDlgItem($picker, 301)
        [void][DesktopSmoke]::Send($calendar, 0x0100, 0x22) # Page Down browses the next month.
        Assert (([DesktopSmoke]::ReadText((Schedule-Control 213)) -eq $weekBefore) -and !$listener.Pending()) 'Calendar browsing started a week change'
        Close-ScheduleDialog $picker 2
        Assert-Timetable 8 8
        $picker = Open-WeekPicker
        $calendar = [DesktopSmoke]::GetDlgItem($picker, 301)
        foreach ($day in 1..7) { [void][DesktopSmoke]::Send($calendar, 0x0100, 0x25) } # Previous Monday.
        Close-ScheduleDialog $picker 1
        Assert-Timetable 7 7
        # Old current-week completion must not replace the historical view.
        $socket.Close()
        $socket = $null
        [DesktopSmoke]::RejectProxyConnections($listener)
        Assert-Timetable 7 7
        Schedule-Click 212
        Assert-Timetable 8 8
        Schedule-Click 210
        Assert-Timetable 7 7
        Schedule-Click 211
        Assert-Timetable 8 8
        [void](Wait-Until { [DesktopSmoke]::IsWindowEnabled((Schedule-Control 209)) } 'Offline retry did not become available' 12000)
        Assert-Timetable 8 8

        $details = Open-FirstLesson
        $detailsText = [DesktopSmoke]::ReadText([DesktopSmoke]::GetDlgItem($details, 302))
        foreach ($value in @('Cached algebra', 'Synthetic room', 'Synthetic Instructor', 'Synthetic group', '09:20', '10:55')) {
            Assert ($detailsText.Contains($value)) "Lesson details missing $value"
        }
        [DesktopSmoke]::WriteText([DesktopSmoke]::GetDlgItem($details, 303), 'Algebra alias')
        Close-ScheduleDialog $details 304
        Assert-Timetable 8 8
        foreach ($choice in @(
            @{ Cell = 'Parallel'; Name = 'Parallel optics' },
            @{ Cell = 'Tuesday'; Name = 'Tuesday exercise' },
            @{ Cell = 'OffSlot'; Name = 'Off-slot consultation' },
            @{ Cell = 'Sunday'; Name = 'Sunday seminar' }
        )) {
            $details = Open-FirstLesson $choice.Cell
            Assert (([DesktopSmoke]::ReadText([DesktopSmoke]::GetDlgItem($details, 302))).Contains($choice.Name)) "Keyboard did not open $($choice.Name)"
            Close-ScheduleDialog $details 2
            if ($choice.Cell -eq 'Parallel') {
                $picker = Find-DesktopDialog 309
                Assert ([DesktopSmoke]::Send([DesktopSmoke]::GetDlgItem($picker, 309), 0x0188) -eq 1) 'Returning to the list lost its selection'
                Close-ScheduleDialog $picker 2
            }
        }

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
        Assert ((Get-Content -LiteralPath (Join-Path $root 'profile.json') -Raw).Contains('Algebra alias')) 'Subject alias did not survive close'
        Start-Desktop
        Assert-Timetable 8 8
        Assert (([DesktopSmoke]::ReadText((Schedule-Control 213))).Contains('Alias B')) 'Custom name did not survive close and restart'
        [void](Wait-Until { [DesktopSmoke]::IsWindowEnabled((Schedule-Control 209)) } 'The refresh action did not recover after restart')
        $details = Open-FirstLesson
        Assert (([DesktopSmoke]::ReadText([DesktopSmoke]::GetDlgItem($details, 303))) -eq 'Algebra alias') 'Subject alias did not restore in lesson details'
        Close-ScheduleDialog $details 307
        [void](Wait-Until {
            ([DesktopSmoke]::ReadText((Schedule-Control 213))).Contains('Synthetic room') -and
            [DesktopSmoke]::IsWindowEnabled((Schedule-Control 209))
        } 'Uncached offline target did not expose a retry')
        Assert (([DesktopSmoke]::Send((Schedule-Control 208), 0x1004)) -eq 0) 'Uncached target displayed the old target week'
        Show-ScheduleSearch
        [void][DesktopSmoke]::Send((Schedule-Control 201), 0x014E, 1) # Switch from rooms back to groups.
        [void][DesktopSmoke]::Send($window, 0x0111, (201 + 65536)) # CBN_SELCHANGE.
        [DesktopSmoke]::WriteText((Schedule-Control 200), 'Alias B')
        Assert (([DesktopSmoke]::Send((Schedule-Control 203), 0x018B)) -eq 1) 'Group favorite was not found after leaving a room schedule'
        [void][DesktopSmoke]::Send((Schedule-Control 203), 0x0186, 0) # LB_SETCURSEL.
        Schedule-Click 204
        Assert-Timetable 8 8
        Stop-Desktop
        if ($ScheduleProfile) {
            $samples = @(foreach ($iteration in 1..5) {
                $cachedTimer = [Diagnostics.Stopwatch]::StartNew()
                Start-Desktop
                Assert-Timetable 8 8
                $cachedTimer.Stop()
                [pscustomobject]@{ shell_ms = $launchTimer.ElapsedMilliseconds; cached_week_ms = $cachedTimer.ElapsedMilliseconds }
                [void](Wait-Until { [DesktopSmoke]::IsWindowEnabled((Schedule-Control 209)) } 'Profiling refresh did not settle')
                if ($iteration -lt 5) { Stop-Desktop }
            })
            $app.Refresh()
            $cpu = $app.TotalProcessorTime
            $idle = [Diagnostics.Stopwatch]::StartNew()
            Start-Sleep -Seconds $ScheduleIdleSeconds
            $app.Refresh()
            $idle.Stop()
            'Timetable release profile (offline proxy, synthetic week, OS cache not flushed):'
            [pscustomobject]@{
                executable_bytes = (Get-Item -LiteralPath $executablePath).Length
                dpi = [DesktopSmoke]::GetDpiForWindow($window)
                first_seeded_launch = $firstTimetable
                samples = $samples
                resize_roundtrip_ms_while_refresh_held = $resizeRoundTrips
                private_working_set_bytes = [DesktopSmoke]::PrivateWorkingSet($app.Handle)
                total_working_set_bytes = $app.WorkingSet64
                idle_ms = $idle.ElapsedMilliseconds
                idle_cpu_ms = ($app.TotalProcessorTime - $cpu).TotalMilliseconds
                threads = $app.Threads.Count
                handles = $app.HandleCount
            } | ConvertTo-Json -Depth 4 -Compress
            Stop-Desktop
        }
        Start-Desktop
        Assert-Timetable 8 8
        Show-ScheduleSearch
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

function Find-BarsBrowser {
    [DesktopSmoke]::FindClass([IntPtr]::Zero, [IntPtr]::Zero, 'MPEI.Lite.Win.BarsBrowser')
}

function Open-BarsBrowser {
    $tab = [DesktopSmoke]::FindClass($window, [IntPtr]::Zero, 'SysTabControl32')
    if ([DesktopSmoke]::Send($tab, 0x130B) -ne 1) {
        [void][DesktopSmoke]::Send($tab, 0x0100, 0x27)
    }
    $open = [DesktopSmoke]::GetDlgItem($window, 337)
    [void](Wait-Until { [DesktopSmoke]::IsWindowVisible($open) -and [DesktopSmoke]::IsWindowEnabled($open) } 'The explicit WebView2 option did not become available')
    [void][DesktopSmoke]::Send($open, 0x00F5)
    return [DesktopSmoke]::GetDlgItem($window, 320)
}

function Read-ExportedBarsJournal {
    $dialog = Open-Settings
    try {
        $export = [DesktopSmoke]::GetDlgItem($dialog, 105)
        [void][DesktopSmoke]::Send([DesktopSmoke]::GetDlgItem($dialog, 103), 0x00F5)
        $archive = Wait-Until {
            $candidate = [DesktopSmoke]::ReadText($export)
            if ($candidate.EndsWith('.zip') -and (Test-Path -LiteralPath $candidate)) { $candidate }
        } 'Could not export the BARS diagnostics'
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $zip = [IO.Compression.ZipFile]::OpenRead($archive)
        try {
            $reader = [IO.StreamReader]::new($zip.GetEntry('runtime.jsonl').Open())
            try { $reader.ReadToEnd() } finally { $reader.Dispose() }
        } finally { $zip.Dispose() }
    } finally {
        [void][DesktopSmoke]::Send($dialog, 0x0111, 2)
    }
}

function Wait-BarsBrowserClean {
    $base = Join-Path $env:LOCALAPPDATA 'MPEI Lite Win\browser-private-v1'
    [void](Wait-Until {
        @(Get-ChildItem -LiteralPath $base -Directory -Filter 'session-*').Count -eq 0
    } 'WebView2 did not remove the closed profile' -TimeoutMs 16000)
}

function Write-WebViewStages($journal) {
    $journal -split '\r?\n' | ForEach-Object {
        if ($_.Trim().Length -eq 0) { return }
        $entry = (ConvertFrom-Json $_).bars
        if ($entry.stage -like 'browser_*') {
            Write-Host ('WebView diagnostic: {0} {1} {2}' -f $entry.stage, $entry.outcome, $entry.hresult)
        }
    }
}

function Test-BarsWebViewEarlyLifecycle {
    $env:MPEI_WEBVIEW_SYNTHETIC = '1'
    $env:MPEI_WEBVIEW_TEST_DELAY = 'controller'
    try {
        Start-Desktop
        $status = Open-BarsBrowser
        [void](Wait-Until {
            [DesktopSmoke]::ReadText($status) -eq 'WebView2 synthetic controller delay.'
        } 'Did not reach delayed controller startup' -TimeoutMs 16000)
        $browser = Find-BarsBrowser
        Assert ($browser -ne [IntPtr]::Zero -and [DesktopSmoke]::IsWindowVisible($browser)) 'The modeless browser was not visible during initialization'
        $browserPid = 0
        $mainPid = 0
        $browserTid = [DesktopSmoke]::GetWindowThreadProcessId($browser, [ref]$browserPid)
        $mainTid = [DesktopSmoke]::GetWindowThreadProcessId($window, [ref]$mainPid)
        Assert ($browserPid -eq $app.Id -and $browserTid -ne $mainTid) 'Browser must use a separate STA/window pump'
        1..5 | ForEach-Object {
            [void][DesktopSmoke]::Send($window, 0)
            Assert ([DesktopSmoke]::ReadText($status) -eq 'WebView2 synthetic controller delay.') 'Main responsiveness test missed the initialization window'
            Start-Sleep -Milliseconds 100
        }
        [void][DesktopSmoke]::Send([DesktopSmoke]::GetDlgItem($window, 338), 0x00F5)
        Assert ([DesktopSmoke]::IsWindowVisible([DesktopSmoke]::GetDlgItem($window, 337))) 'Main Cancel did not return to native sign-in during initialization'
        [void][DesktopSmoke]::Send($window, 0)
        [void](Wait-Until {
            (Find-BarsBrowser) -eq [IntPtr]::Zero
        } 'Late controller startup left the authentication window visible' -TimeoutMs 16000)
        Wait-BarsBrowserClean
        $journal = Read-ExportedBarsJournal
        Assert ($journal -match '"stage":"browser_controller_request".*"outcome":"cancelled"') 'Delayed controller did not observe cancellation'
        Stop-Desktop

        $env:MPEI_WEBVIEW_TEST_DELAY = 'watchdog'
        Start-Desktop
        $status = Open-BarsBrowser
        [void](Wait-Until {
            [DesktopSmoke]::ReadText($status) -eq 'WebView2 synthetic controller delay.'
        } 'Did not reach the simulated blocking controller call' -TimeoutMs 16000)
        [void](Wait-Until {
            [DesktopSmoke]::IsWindowVisible([DesktopSmoke]::GetDlgItem($window, 337))
        } 'Independent watchdog did not release the shell controls' -TimeoutMs 5000)
        [void][DesktopSmoke]::Send($window, 0)
        Assert ((Find-BarsBrowser) -ne [IntPtr]::Zero) 'Watchdog test missed the blocked STA'
        $journal = Read-ExportedBarsJournal
        Assert ($journal -match '"stage":"browser_controller_request".*"outcome":"timed_out"') 'Watchdog archive did not identify blocking stage'
        Assert ($journal -notmatch 'mpei-bars-smoke\.invalid|browser-private-v1|session-[0-9a-zA-Z]') 'Watchdog archive leaked profile or request data'
        Stop-Desktop

        $base = Join-Path $env:LOCALAPPDATA 'MPEI Lite Win\browser-private-v1'
        $leftovers = @(Get-ChildItem -LiteralPath $base -Directory -Filter 'session-*')
        Assert ($leftovers.Count -eq 1) 'The interrupted process did not leave recovery intent'
        $dir = $leftovers[0].FullName
        $hold = [IO.File]::Open((Join-Path $dir 'synthetic-locked-file'), 'OpenOrCreate', 'ReadWrite', 'None')
        try {
            $env:MPEI_WEBVIEW_TEST_DELAY = ''
            Start-Desktop
            $status = Open-BarsBrowser
            [void](Wait-Until {
                [DesktopSmoke]::IsWindowVisible([DesktopSmoke]::GetDlgItem($window, 337)) -and
                    [DesktopSmoke]::ReadText($status).StartsWith('WebView2 ')
            } 'Unresolved profile did not return to native sign-in')
            Assert ((Find-BarsBrowser) -eq [IntPtr]::Zero -and (Test-Path -LiteralPath $dir)) 'A new browser opened despite locked old profile'
        } finally { $hold.Dispose() }
        $status = Open-BarsBrowser
        [void](Wait-Until { [DesktopSmoke]::ReadText($status) -eq 'WebView2 synthetic fixture loaded.' } 'Retry did not recover pending profile cleanup' -TimeoutMs 32000)
        Assert (!(Test-Path -LiteralPath $dir)) 'Abandoned profile survived successful recovery'
        [void][DesktopSmoke]::PostMessage((Find-BarsBrowser), 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
        [void](Wait-Until { (Find-BarsBrowser) -eq [IntPtr]::Zero } 'Closing browser with its window chrome did not work')
        try { Wait-BarsBrowserClean } catch {
            Write-WebViewStages (Read-ExportedBarsJournal)
            throw
        }
        Stop-Desktop
        Write-Host 'WebView2 delayed start, watchdog, and restart cleanup passed.'

        $env:MPEI_WEBVIEW_TEST_DELAY = 'missing'
        Start-Desktop
        [void](Open-BarsBrowser)
        [void](Wait-Until {
            [DesktopSmoke]::IsWindowVisible([DesktopSmoke]::GetDlgItem($window, 337)) -and
                (Find-BarsBrowser) -eq [IntPtr]::Zero
        } 'Missing runtime did not return to native sign-in')
        $journal = Read-ExportedBarsJournal
        $missing = @($journal -split '\r?\n' | Where-Object { $_.Trim().Length -gt 0 } |
            ForEach-Object { (ConvertFrom-Json $_).bars } | Where-Object {
                $_.stage -eq 'browser_runtime' -and $_.outcome -eq 'not_present' -and $_.hresult -eq -2147024894
            })
        if ($missing.Count -eq 0) { Write-WebViewStages $journal }
        Assert ($missing.Count -eq 1) 'Missing-runtime diagnostics did not include the numeric failure'
        Write-Host 'WebView2 missing-runtime case passed.'
        Wait-BarsBrowserClean
        Stop-Desktop
    } finally {
        Remove-Item Env:MPEI_WEBVIEW_TEST_DELAY -ErrorAction SilentlyContinue
        Remove-Item Env:MPEI_WEBVIEW_SYNTHETIC -ErrorAction SilentlyContinue
    }
}

function Test-BarsWebView {
    # Diagnostic build only. The reserved .invalid hostname has a synthetic response;
    # neither WebView2 nor the native client accesses BARS in this test.
    $originalFixture = $env:MPEI_WEBVIEW_SYNTHETIC
    $env:MPEI_WEBVIEW_SYNTHETIC = '1'
    try {
        Start-Desktop
        function Snapshot-WebViewTree {
            $processTree = @(Get-CimInstance Win32_Process)
            $ids = @($app.Id)
            do {
                $next = @($processTree | Where-Object { $_.ParentProcessId -in $ids -and $_.ProcessId -notin $ids } | ForEach-Object { [int]$_.ProcessId })
                $ids += $next
            } while ($next.Count -gt 0)
            $processes = @(Get-Process -Id $ids -ErrorAction SilentlyContinue)
            $app.Refresh()
            [pscustomobject]@{
                app_private_bytes = [DesktopSmoke]::PrivateWorkingSet($app.Handle)
                webview_processes = @($processes | Where-Object { $_.ProcessName -eq 'msedgewebview2' }).Count
                webview_working_set_bytes = [long](($processes | Where-Object { $_.ProcessName -eq 'msedgewebview2' } | Measure-Object -Property WorkingSet64 -Sum).Sum)
                webview_ids = @($processes | Where-Object { $_.ProcessName -eq 'msedgewebview2' } | ForEach-Object { $_.Id })
            }
        }
        $schedule = Snapshot-WebViewTree
        Assert ($schedule.webview_processes -eq 0) 'WebView2 started during Schedule startup'
        $tab = [DesktopSmoke]::FindClass($window, [IntPtr]::Zero, 'SysTabControl32')
        [void][DesktopSmoke]::Send($tab, 0x0100, 0x27)
        $open = [DesktopSmoke]::GetDlgItem($window, 337)
        [void](Wait-Until { [DesktopSmoke]::IsWindowVisible($open) -and [DesktopSmoke]::IsWindowEnabled($open) } 'The explicit WebView2 option did not become available')
        Assert ((Snapshot-WebViewTree).webview_processes -eq 0) 'Opening native BARS initialized WebView2 before selection'
        $timer = [Diagnostics.Stopwatch]::StartNew()
        [void][DesktopSmoke]::Send($open, 0x00F5)
        $status = [DesktopSmoke]::GetDlgItem($window, 320)
        try {
            [void](Wait-Until {
                if ($app.HasExited) { throw 'Application exited during WebView2 startup.' }
                [DesktopSmoke]::ReadText($status) -eq 'WebView2 synthetic fixture loaded.'
            } 'WebView2 did not load the offline fixture' -TimeoutMs 32000)
        } catch {
            Write-Host ('WebView2 last status: ' + [DesktopSmoke]::ReadText($status))
            throw
        }
        $timer.Stop()
        $browser = Find-BarsBrowser
        Assert ([DesktopSmoke]::IsWindowVisible($browser)) 'The ready browser window is not visible'
        $rect = New-Object DesktopSmoke+Rect
        [void][DesktopSmoke]::GetWindowRect($browser, [ref]$rect)
        Assert ([DesktopSmoke]::MoveWindow($browser, $rect.Left, $rect.Top,
            ($rect.Right - $rect.Left + 180), ($rect.Bottom - $rect.Top + 120), $true)) 'Could not resize the modeless browser'
        [void](Wait-Until {
            [DesktopSmoke]::ReadText($status) -eq 'WebView2 synthetic fixture resized.'
        } 'The WebView2 content did not resize with the Win32 window')
        Write-Host 'WebView2 native viewport resize passed.'
        $active = Snapshot-WebViewTree
        Assert ($active.webview_processes -gt 0) 'Fixture did not use a WebView2 process'
        $close = [DesktopSmoke]::GetDlgItem($window, 338)
        [void][DesktopSmoke]::Send($close, 0x00F5)
        [void](Wait-Until {
            @(Get-Process -Id $active.webview_ids -ErrorAction SilentlyContinue).Count -eq 0
        } 'The WebView2 process tree did not terminate after close' -TimeoutMs 25000)
        $closed = Snapshot-WebViewTree
        [pscustomobject]@{
            webview_fixture_ready_ms = $timer.ElapsedMilliseconds
            executable_bytes = (Get-Item -LiteralPath $executablePath).Length
            dpi = [DesktopSmoke]::GetDpiForWindow($window)
            schedule = $schedule
            browser_open = $active
            browser_closed = $closed
        } | ConvertTo-Json -Depth 4 -Compress
        Wait-BarsBrowserClean
        # Kill only the browser process whose parent is this synthetic fixture app.
        $status = Open-BarsBrowser
        [void](Wait-Until { [DesktopSmoke]::ReadText($status) -eq 'WebView2 synthetic fixture loaded.' } 'Could not open the process-failure fixture' -TimeoutMs 32000)
        $browserProcess = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $($app.Id) AND Name = 'msedgewebview2.exe'" |
            Where-Object { $_.CommandLine -notmatch '\s--type=' })
        Assert ($browserProcess.Count -eq 1) 'The synthetic app did not own exactly one browser process'
        Stop-Process -Id $browserProcess[0].ProcessId -Force
        [void](Wait-Until {
            (Find-BarsBrowser) -eq [IntPtr]::Zero -and
                [DesktopSmoke]::IsWindowVisible([DesktopSmoke]::GetDlgItem($window, 337))
        } 'Browser-process failure did not restore native sign-in' -TimeoutMs 10000)
        $journal = Read-ExportedBarsJournal
        Assert ($journal -match '"stage":"browser_process".*"outcome":"invalid_state"') 'Missing browser-process failure diagnostic'
        Write-Host 'WebView2 browser-process failure case passed.'
        Stop-Desktop
    } finally {
        $env:MPEI_WEBVIEW_SYNTHETIC = $originalFixture
    }
}

# Common issue-4/issue-5 benchmark: seed identical synthetic data once, then
# time a local cache-only open after five independent process restarts.
function Measure-BarsCachedOpen {
    $env:MPEI_WEBVIEW_SYNTHETIC = '1'
    $env:MPEI_WEBVIEW_TEST_DELAY = 'extraction'
    try {
        Start-Desktop
        [void](Open-BarsBrowser)
        $import = [DesktopSmoke]::GetDlgItem($window, 339)
        [void](Wait-Until { [DesktopSmoke]::IsWindowEnabled($import) } 'Synthetic import did not become ready' -TimeoutMs 32000)
        [void][DesktopSmoke]::Send($import, 0x00F5)
        $ready = {
            $grid = [DesktopSmoke]::GetDlgItem($window, 361)
            $old = [DesktopSmoke]::GetDlgItem($window, 336)
            if ($grid -ne [IntPtr]::Zero) {
                [DesktopSmoke]::IsWindowVisible($grid) -and [DesktopSmoke]::Send($grid, 0x1004) -ge 2
            } else {
                $old -ne [IntPtr]::Zero -and [DesktopSmoke]::IsWindowVisible($old) -and [DesktopSmoke]::ReadText($old).Length -gt 40
            }
        }
        [void](Wait-Until $ready 'Synthetic benchmark cache was not written' -TimeoutMs 20000)
        Wait-BarsBrowserClean
        Stop-Desktop
        $samples = @(1..5 | ForEach-Object {
            Start-Desktop
            $shell = $launchTimer.ElapsedMilliseconds
            $service = [DesktopSmoke]::FindClass($window, [IntPtr]::Zero, 'SysTabControl32')
            $timer = [Diagnostics.Stopwatch]::StartNew()
            [void][DesktopSmoke]::Send($service, 0x0100, 0x27)
            [void](Wait-Until $ready 'Synthetic cached dashboard did not render')
            $elapsed = $timer.ElapsedMilliseconds
            $reportTabs = [DesktopSmoke]::GetDlgItem($window, 360)
            $roundTrip = if ($reportTabs -ne [IntPtr]::Zero) {
                $timer.Restart()
                [void][DesktopSmoke]::Send($reportTabs, 0x0100, 0x27)
                [void][DesktopSmoke]::Send($reportTabs, 0x0100, 0x25)
                $timer.Elapsed.TotalMilliseconds
            } else { $null }
            Start-Sleep -Milliseconds 250
            Assert ((Find-BarsBrowser) -eq [IntPtr]::Zero) 'Profiling cached view started a browser'
            [pscustomobject]@{
                warm_shell_ms = $shell
                cached_bars_ms = $elapsed
                report_roundtrip_ms = $roundTrip
                app_private_bytes = [DesktopSmoke]::PrivateWorkingSet($app.Handle)
            }
            Stop-Desktop
        })
        [pscustomobject]@{
            bars_cached_profile = $samples
            executable_bytes = (Get-Item -LiteralPath $executablePath).Length
        } | ConvertTo-Json -Depth 4 -Compress
    } finally {
        Remove-Item Env:MPEI_WEBVIEW_TEST_DELAY -ErrorAction SilentlyContinue
        Remove-Item Env:MPEI_WEBVIEW_SYNTHETIC -ErrorAction SilentlyContinue
    }
}

function Test-BarsWebViewExtraction {
    $env:MPEI_WEBVIEW_SYNTHETIC = '1'
    $env:MPEI_WEBVIEW_SYNTHETIC_DASHBOARD = '1'
    $env:MPEI_WEBVIEW_TEST_DELAY = 'extraction'
    try {
        Start-Desktop
        [void](Open-BarsBrowser)
        $import = [DesktopSmoke]::GetDlgItem($window, 339)
        [void](Wait-Until {
            [DesktopSmoke]::IsWindowVisible($import) -and [DesktopSmoke]::IsWindowEnabled($import)
        } 'Synthetic Main navigation did not enable the import' -TimeoutMs 32000)
        [void][DesktopSmoke]::Send($import, 0x00F5)
        $records = [DesktopSmoke]::GetDlgItem($window, 361)
        $rendered = -join (@(0x041C,0x043E,0x0434,0x0435,0x043B,0x0438,0x0440,0x043E,0x0432,0x0430,0x043D,0x0438,0x0435) |
            ForEach-Object { [char]$_ })
        try {
            [void](Wait-Until {
                [DesktopSmoke]::IsWindowVisible($records) -and ([DesktopSmoke]::Send($records, 0x1004) -ge 2)
            } 'Rendered Main and Summary did not reach the native academic pane' -TimeoutMs 16000)
        } catch {
            Write-WebViewStages (Read-ExportedBarsJournal)
            throw
        }
        $ack = [DesktopSmoke]::GetDlgItem($window, 340)
        Assert (![DesktopSmoke]::IsWindowVisible($ack)) 'The first snapshot emitted changes'
        $reportTabs = [DesktopSmoke]::GetDlgItem($window, 360)
        Assert ([DesktopSmoke]::AccessibleTabs($reportTabs) -eq 4) 'BARS did not expose four named report tabs'
        for ($section = 1; $section -le 3; $section++) {
            [void][DesktopSmoke]::Send($reportTabs, 0x0100, 0x27)
            Assert ([DesktopSmoke]::Send($reportTabs, 0x130B) -eq $section) 'Native BARS report tabs did not move by keyboard'
            Assert ([DesktopSmoke]::IsWindowVisible($records) -and [DesktopSmoke]::Send($records, 0x1004) -gt 0) "Empty fixture report section $section"
        }
        # Select the actual week (not an invented position in the table).
        [void][DesktopSmoke]::Send($reportTabs, 0x0100, 0x25)
        [void][DesktopSmoke]::Send($reportTabs, 0x0100, 0x25)
        $week = [DesktopSmoke]::GetDlgItem($window, 371)
        Assert ([DesktopSmoke]::IsWindowVisible($week) -and [DesktopSmoke]::Send($week, 0x0146) -eq 2) 'Real weekly header did not expose both weeks'
        Assert ([DesktopSmoke]::Send($week, 0x0147) -eq 1) 'The current week was not selected'
        [void][DesktopSmoke]::Send($week, 0x014E, 0)
        [void][DesktopSmoke]::Send($window, 0x0111, (0x10000 + 371))
        $header = [IntPtr][DesktopSmoke]::Send($records, 0x101F)
        Assert ([DesktopSmoke]::AccessibleName($header, 2).EndsWith(' 7')) 'Changing week did not align the grade table heading'
        $journal = Read-ExportedBarsJournal
        $events = @($journal -split '\r?\n' | Where-Object { $_.Trim().Length -gt 0 } |
            ForEach-Object { (ConvertFrom-Json $_).bars } | Where-Object { $_.stage -eq 'browser_extraction' })
        foreach ($route in @('main', 'summary')) {
            Assert (@($events | Where-Object { $_.route -eq $route -and $_.extraction.retrying }).Count -gt 0) "Missing delayed DOM observation for $route"
            Assert (@($events | Where-Object {
                $_.route -eq $route -and $_.outcome -eq 'verified' -and $_.extraction.structure.semester -eq 'agree'
            }).Count -eq 1) "Missing verified semester from the live option and label for $route"
        }
        Assert ($journal -notmatch 'synth-a|studentID=|<table|bars\.mpei\.ru|SyntheticBarsSession|private-fixture-cookie' -and !$journal.Contains($rendered)) 'WebView archive leaked fixture data'
        Wait-BarsBrowserClean
        Stop-Desktop
        $cached = {
            $tab = [DesktopSmoke]::FindClass($window, [IntPtr]::Zero, 'SysTabControl32')
            [void][DesktopSmoke]::Send($tab, 0x0100, 0x27)
            $records = [DesktopSmoke]::GetDlgItem($window, 361)
            [void](Wait-Until {
                [DesktopSmoke]::IsWindowVisible($records) -and ([DesktopSmoke]::Send($records, 0x1004) -ge 2)
            } 'Verified WebView2 records were not restored offline after restart')
            Assert (@(Get-CimInstance Win32_Process -Filter "ParentProcessId = $($app.Id) AND Name = 'msedgewebview2.exe'").Count -eq 0) 'Offline cache started WebView2'
            $records
        }
        $readEvents = {
            (Read-ExportedBarsJournal) -split '\r?\n' | Where-Object { $_.Trim().Length -gt 0 } |
                ForEach-Object { (ConvertFrom-Json $_).bars }
        }
        foreach ($mode in @('extraction-offline', 'extraction', 'extraction-expired')) {
            $env:MPEI_WEBVIEW_TEST_DELAY = $mode
            if ($mode -eq 'extraction') { $env:MPEI_WEBVIEW_SYNTHETIC_GRADE = 'corrected' }
            else { Remove-Item Env:MPEI_WEBVIEW_SYNTHETIC_GRADE -ErrorAction SilentlyContinue }
            Start-Desktop
            $records = & $cached
            $open = [DesktopSmoke]::GetDlgItem($window, 337)
            $previousLabel = [DesktopSmoke]::ReadText($open)
            $reportTabs = [DesktopSmoke]::GetDlgItem($window, 360)
            [void][DesktopSmoke]::Send($reportTabs, 0x0100, 0x27)
            $week = [DesktopSmoke]::GetDlgItem($window, 371)
            [void][DesktopSmoke]::Send($week, 0x014E, 0)
            [void][DesktopSmoke]::Send($window, 0x0111, (0x10000 + 371))
            [void](Open-BarsBrowser)
            [void](Wait-Until {
                ![DesktopSmoke]::IsWindowVisible([DesktopSmoke]::GetDlgItem($window, 338)) -and
                    [DesktopSmoke]::IsWindowVisible($open) -and [DesktopSmoke]::IsWindowEnabled($open)
            } "Manual browser refresh did not resolve: $mode" -TimeoutMs 32000)
            Assert (([DesktopSmoke]::Send($records, 0x1004) -gt 0)) "Refresh lost the cache: $mode"
            Assert ([DesktopSmoke]::Send($reportTabs, 0x130B) -eq 1) "Refresh reset the selected report: $mode"
            Assert ([DesktopSmoke]::Send($week, 0x0147) -eq 0) "Refresh reset the selected week: $mode"
            Wait-BarsBrowserClean
            $events = @(& $readEvents)
            if ($mode -eq 'extraction-offline') {
                Assert (@($events | Where-Object { $_.stage -eq 'browser_navigation' -and $_.http_status -eq 503 }).Count -gt 0) 'Offline fixture did not fail before extraction'
                Assert ([DesktopSmoke]::ReadText($open) -eq $previousLabel) 'Transient failure discarded the session'
            } elseif ($mode -eq 'extraction') {
                Assert ([DesktopSmoke]::IsWindowVisible([DesktopSmoke]::GetDlgItem($window, 340))) 'Corrected grade did not surface in the native dashboard'
                Assert (@($events | Where-Object { $_.stage -eq 'browser_session_read' -and $_.outcome -eq 'ok' }).Count -eq 2) 'The renewed browser cookie did not round-trip through DPAPI and WebView2'
                Assert (@($events | Where-Object { $_.stage -eq 'browser_extraction' -and $_.route -eq 'summary' -and $_.outcome -eq 'verified' }).Count -eq 2) 'Restored session did not import automatically'
            } else {
                Assert (@($events | Where-Object { $_.stage -eq 'browser_session_restore' -and $_.outcome -eq 'session_expired' }).Count -eq 1) 'The browser did not recognize confirmed expiry'
                Assert ([DesktopSmoke]::ReadText($open) -ne $previousLabel) 'Expired session still offered silent refresh'
            }
            Stop-Desktop
        }
        $env:MPEI_WEBVIEW_TEST_DELAY = 'extraction-offline'
        Start-Desktop
        $records = & $cached
        $ack = [DesktopSmoke]::GetDlgItem($window, 340)
        Assert ([DesktopSmoke]::IsWindowVisible($ack)) 'Unacknowledged grade was lost after restart and expiry'
        [void][DesktopSmoke]::Send($ack, 0x00F5)
        [void](Wait-Until { ![DesktopSmoke]::IsWindowVisible($ack) } 'Acknowledgement did not clear the change indicator')
        Stop-Desktop
        Start-Desktop
        $records = & $cached
        Assert (![DesktopSmoke]::IsWindowVisible([DesktopSmoke]::GetDlgItem($window, 340))) 'Acknowledged grade reappeared after restart'
        $logout = [DesktopSmoke]::GetDlgItem($window, 334)
        [void][DesktopSmoke]::Send($logout, 0x00F5)
        [void](Wait-Until {
            ![DesktopSmoke]::IsWindowVisible($records) -and !(Test-Path -LiteralPath (Join-Path $data 'bars'))
        } 'Browser logout did not remove the protected cache')
        Stop-Desktop
        Write-Host 'WebView2 delayed extraction, protected restart, offline refresh, restored session, expiry, logout and diagnostic redaction passed.'
    } finally {
        Remove-Item Env:MPEI_WEBVIEW_SYNTHETIC_DASHBOARD -ErrorAction SilentlyContinue
        Remove-Item Env:MPEI_WEBVIEW_SYNTHETIC_GRADE -ErrorAction SilentlyContinue
        Remove-Item Env:MPEI_WEBVIEW_TEST_DELAY -ErrorAction SilentlyContinue
        Remove-Item Env:MPEI_WEBVIEW_SYNTHETIC -ErrorAction SilentlyContinue
    }
}

Assert ((Find-Main) -eq [IntPtr]::Zero) 'Close the existing MPEI Lite Win instance before the smoke test'
$originalData = $env:LOCALAPPDATA
$scratch = Join-Path ([IO.Path]::GetTempPath()) "mpei-win-smoke-$([guid]::NewGuid())"
$env:LOCALAPPDATA = $scratch
$app = $null
try {
    if ($BarsCachedProfile) { Measure-BarsCachedOpen; return }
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
    Remove-Item -LiteralPath $diagnosticsDirectory
    Move-Item -LiteralPath (Join-Path $data 'diagnostics-before-failure') -Destination $diagnosticsDirectory
    Test-NativeBars
    if ($WebViewProfile) { Test-BarsWebViewEarlyLifecycle; Test-BarsWebView; Test-BarsWebViewExtraction }
    Test-BarsCleanupRecovery
    Test-NativeSchedule
    'Windows desktop smoke passed.'
} catch {
    # Never let a secondary scratch cleanup failure hide the failed assertion.
    Write-Host ('Desktop smoke failed: ' + $_.Exception.Message)
    throw
} finally {
    if ($app -and !$app.HasExited) {
        $app.Kill()
        [void]$app.WaitForExit(5000)
    }
    $env:LOCALAPPDATA = $originalData
    if (Test-Path -LiteralPath $scratch) {
        $verifiedScratch = (Resolve-Path -LiteralPath $scratch).Path
        if ($verifiedScratch -eq $scratch -and (Split-Path -Leaf $verifiedScratch) -match '^mpei-win-smoke-[0-9a-f-]{36}$') {
            $removed = $false
            for ($attempt = 0; !$removed -and $attempt -lt 12; $attempt++) {
                try {
                    Remove-Item -LiteralPath $verifiedScratch -Recurse -Force
                    $removed = $true
                } catch {
                    Start-Sleep -Milliseconds 250
                }
            }
            if (!$removed) { Write-Warning 'Synthetic scratch files remain locked; the ephemeral runner owns them.' }
        }
    }
}

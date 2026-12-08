# Run from an unlocked interactive Windows desktop (do not use the mouse or
# keyboard during the brief synthetic interaction). No admin or live data.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [string]$BaselineExecutable,
    [string]$UpdateSupervisor,
    [string]$UpdateCandidate,
    [string]$ReleaseReplay,
    [string]$OutputDirectory = 'gpui-windows-evidence',
    [string]$Title = 'MPEI GPUI Feasibility',
    [ValidateRange(1, 25)][int]$Samples = 5,
    [ValidateRange(1, 30)][int]$IdleSeconds = 2,
    [ValidateRange(0, 480)][int]$ExpectedDpi = 0,
    [switch]$Schedule,
    [switch]$WireSchedule,
    [switch]$WireCache,
    [switch]$PortableSchedule,
    [switch]$CompareSchedule,
    [switch]$MeasureSettledIdle,
    [switch]$NoScreenshots
)

$ErrorActionPreference = 'Stop'
if ($Schedule -or $PortableSchedule) { $Title = 'MPEI GPUI Schedule' }
if ($env:OS -ne 'Windows_NT' -or ![Environment]::Is64BitProcess) {
    throw 'This smoke needs 64-bit PowerShell on an interactive Windows desktop.'
}
if (![Environment]::UserInteractive) { throw 'No interactive Windows desktop.' }
$gpuiPath = (Resolve-Path -LiteralPath $Executable).ProviderPath
$baselinePath = if ($BaselineExecutable) { (Resolve-Path -LiteralPath $BaselineExecutable).ProviderPath }
$evidence = (New-Item -Path $OutputDirectory -ItemType Directory -Force).FullName
$scratch = (New-Item -Path (Join-Path ([IO.Path]::GetTempPath()) "mpei-gpui-$([Guid]::NewGuid())") -ItemType Directory).FullName

Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class GpuiSmoke {
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)]
    public struct Point { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)]
    private struct MonitorInfo { public int Size; public Rect Full, Work; public uint Flags; }
    // SendInput has a union; these offsets include the x64 ABI alignment.
    [StructLayout(LayoutKind.Explicit, Size=40)]
    private struct Input {
        [FieldOffset(0)] public uint Type;
        [FieldOffset(8)] public ushort Key;
        [FieldOffset(12)] public uint KeyFlags;
        [FieldOffset(20)] public uint MouseFlags;
    }
    private delegate bool EnumCallback(IntPtr hwnd, IntPtr param);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumCallback callback, IntPtr param);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int limit);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetClassName(IntPtr hwnd, StringBuilder text, int limit);
    [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] private static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] private static extern bool ClientToScreen(IntPtr hwnd, ref Point p);
    [DllImport("user32.dll")] private static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint flags);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern bool GetMonitorInfo(IntPtr handle, ref MonitorInfo info);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll", SetLastError=true)] private static extern bool MoveWindow(IntPtr hwnd, int x, int y, int w, int h, bool repaint);
    [DllImport("user32.dll")] private static extern bool AllowSetForegroundWindow(uint pid);
    [DllImport("user32.dll")] private static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] private static extern bool AttachThreadInput(uint caller, uint other, bool attach);
    [DllImport("kernel32.dll")] private static extern uint GetCurrentThreadId();
    [DllImport("user32.dll", SetLastError=true)] private static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] private static extern IntPtr WindowFromPoint(Point p);
    [DllImport("user32.dll")] private static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
    [DllImport("user32.dll", SetLastError=true)] private static extern uint SendInput(uint count, Input[] inputs, int inputSize);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint message, IntPtr wparam, IntPtr lparam);
    [DllImport("dwmapi.dll")] public static extern int DwmFlush();

    [DllImport("psapi.dll", SetLastError=true)]
    private static extern bool QueryWorkingSet(IntPtr process, IntPtr buffer, int bytes);

    public static long PrivateWorkingSet(IntPtr process) {
        for (int bytes = 1024 * 1024; bytes <= 64 * 1024 * 1024; bytes *= 2) {
            IntPtr buffer = Marshal.AllocHGlobal(bytes);
            try {
                if (!QueryWorkingSet(process, buffer, bytes)) {
                    int error = Marshal.GetLastWin32Error();
                    if (error == 24 || error == 122) continue;
                    throw new Win32Exception(error, "QueryWorkingSet");
                }
                long pages = Marshal.ReadIntPtr(buffer).ToInt64();
                if (pages >= bytes / IntPtr.Size) continue;
                long privatePages = 0;
                for (int i = 1; i <= pages; i++) {
                    if ((Marshal.ReadIntPtr(buffer, i * IntPtr.Size).ToInt64() & 0x100) == 0)
                        privatePages++;
                }
                return privatePages * Environment.SystemPageSize;
            } finally { Marshal.FreeHGlobal(buffer); }
        }
        throw new InvalidOperationException("Working set exceeded the 64 MiB query buffer.");
    }

    public static IntPtr Find(int processId, string title, string windowClass) {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate (IntPtr hwnd, IntPtr ignored) {
            uint owner;
            GetWindowThreadProcessId(hwnd, out owner);
            if ((processId != 0 && owner != processId) || !IsWindowVisible(hwnd)) return true;
            StringBuilder buffer = new StringBuilder(256);
            if (!String.IsNullOrEmpty(title) && (GetWindowText(hwnd, buffer, buffer.Capacity) == 0 || buffer.ToString() != title)) return true;
            buffer.Clear();
            if (!String.IsNullOrEmpty(windowClass) && (GetClassName(hwnd, buffer, buffer.Capacity) == 0 || buffer.ToString() != windowClass)) return true;
            found = hwnd;
            return false;
        }, IntPtr.Zero);
        return found;
    }

    private static IntPtr PhysicalCoordinates() {
        IntPtr prior = SetThreadDpiAwarenessContext(new IntPtr(-4)); // Per-monitor aware v2
        if (prior == IntPtr.Zero) throw new InvalidOperationException("Cannot select physical desktop coordinates.");
        return prior;
    }
    public static Rect ScreenClient(IntPtr hwnd) {
        IntPtr prior = PhysicalCoordinates();
        try {
            Rect r;
            Point top = new Point();
            if (!GetClientRect(hwnd, out r) || !ClientToScreen(hwnd, ref top))
                throw new InvalidOperationException("Cannot locate the client rectangle.");
            return new Rect { Left=top.X, Top=top.Y, Right=top.X+r.Right, Bottom=top.Y+r.Bottom };
        } finally { SetThreadDpiAwarenessContext(prior); }
    }
    public static Rect WorkArea(IntPtr hwnd) {
        IntPtr prior = PhysicalCoordinates();
        try {
            MonitorInfo bounds = new MonitorInfo();
            bounds.Size = Marshal.SizeOf(typeof(MonitorInfo));
            if (!GetMonitorInfo(MonitorFromWindow(hwnd, 2), ref bounds))
                throw new InvalidOperationException("Cannot locate the window's display.");
            return bounds.Work;
        } finally { SetThreadDpiAwarenessContext(prior); }
    }
    public static void Place(IntPtr hwnd, int logicalWidth, int logicalHeight) {
        IntPtr prior = PhysicalCoordinates();
        try {
            Rect outer, client;
            if (!GetWindowRect(hwnd, out outer) || !GetClientRect(hwnd, out client))
                throw new InvalidOperationException("Cannot resize the client rectangle.");
            int dpi = (int)GetDpiForWindow(hwnd);
            int w = logicalWidth == 0 ? outer.Right-outer.Left : logicalWidth*dpi/96 + outer.Right-outer.Left-client.Right;
            int h = logicalHeight == 0 ? outer.Bottom-outer.Top : logicalHeight*dpi/96 + outer.Bottom-outer.Top-client.Bottom;
            Rect work = WorkArea(hwnd);
            int x = work.Left + Math.Max(0, (work.Right-work.Left-w)/2);
            int y = work.Top + Math.Max(0, (work.Bottom-work.Top-h)/2);
            if (!MoveWindow(hwnd, x, y, w, h, true)) throw new Win32Exception(Marshal.GetLastWin32Error());
        } finally { SetThreadDpiAwarenessContext(prior); }
    }
    public static void BringFront(IntPtr hwnd, uint processId) {
        if (GetForegroundWindow() == hwnd) return;
        AllowSetForegroundWindow(processId);
        SetForegroundWindow(hwnd);
        if (GetForegroundWindow() == hwnd) return;
        uint owner;
        uint foreground = GetWindowThreadProcessId(GetForegroundWindow(), out owner);
        uint caller = GetCurrentThreadId();
        bool attached = foreground != 0 && foreground != caller && AttachThreadInput(caller, foreground, true);
        try { SetForegroundWindow(hwnd); }
        finally { if (attached) AttachThreadInput(caller, foreground, false); }
        for (int i=0; i<10 && GetForegroundWindow()!=hwnd; i++) Thread.Sleep(20);
        RequireForeground(hwnd);
    }
    public static void RequireForeground(IntPtr hwnd) {
        if (GetForegroundWindow() != hwnd)
            throw new InvalidOperationException("The synthetic window is not foreground; input was not sent.");
    }
    public static void Click(IntPtr hwnd, int x, int y) {
        RequireForeground(hwnd);
        IntPtr prior = PhysicalCoordinates();
        try {
            Rect r = ScreenClient(hwnd);
            int dpi = (int)GetDpiForWindow(hwnd);
            Point p = new Point { X=r.Left+x*dpi/96, Y=r.Top+y*dpi/96 };
            if (p.X >= r.Right || p.Y >= r.Bottom || GetAncestor(WindowFromPoint(p), 2) != hwnd)
                throw new InvalidOperationException("The synthetic click target is occluded or outside the window.");
            if (!SetCursorPos(p.X, p.Y)) throw new Win32Exception(Marshal.GetLastWin32Error());
            Send(new Input { Type=0, MouseFlags=2 }, new Input { Type=0, MouseFlags=4 });
        } finally { SetThreadDpiAwarenessContext(prior); }
    }
    public static void NeutralCursor(IntPtr hwnd) {
        RequireForeground(hwnd);
        Rect r = ScreenClient(hwnd);
        IntPtr prior = PhysicalCoordinates();
        try {
            if (!SetCursorPos(r.Left + 4, r.Top + 35))
                throw new Win32Exception(Marshal.GetLastWin32Error());
        } finally { SetThreadDpiAwarenessContext(prior); }
    }
    public static void Key(IntPtr hwnd, ushort key) {
        RequireForeground(hwnd);
        Send(new Input { Type=1, Key=key }, new Input { Type=1, Key=key, KeyFlags=2 });
    }
    public static void ControlKey(IntPtr hwnd, ushort key, bool shift) {
        RequireForeground(hwnd);
        var inputs = new System.Collections.Generic.List<Input>();
        inputs.Add(new Input { Type=1, Key=0x11 }); // Ctrl down
        if (shift) inputs.Add(new Input { Type=1, Key=0x10 });
        inputs.Add(new Input { Type=1, Key=key });
        inputs.Add(new Input { Type=1, Key=key, KeyFlags=2 });
        if (shift) inputs.Add(new Input { Type=1, Key=0x10, KeyFlags=2 });
        inputs.Add(new Input { Type=1, Key=0x11, KeyFlags=2 });
        Send(inputs.ToArray());
    }
    private static void Send(params Input[] inputs) {
        if (SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(Input))) != (uint)inputs.Length)
            throw new InvalidOperationException("Win32 rejected SendInput; check desktop, focus and process integrity level.");
    }
}
'@

if (!$NoScreenshots) { Add-Type -AssemblyName System.Drawing }

function Read-Trace([string]$Path) {
    # The renderer may append as we poll; consume complete lines only.
    if (!(Test-Path -LiteralPath $Path)) { return }
    $stream = [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, ([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
    try {
        $reader = [IO.StreamReader]::new($stream)
        try {
            $lines = $reader.ReadToEnd() -split "\n"
            for ($i = 0; $i -lt $lines.Count - 1; $i++) { $lines[$i].Trim() }
        } finally { $reader.Dispose() }
    } finally { $stream.Dispose() }
}

function Wait-Smoke($Process, [scriptblock]$Condition, [string]$Failure, [int]$TimeoutMs = 20000) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        if ($Process.HasExited) { throw "$Failure The program exited with code $($Process.ExitCode)." }
        $result = & $Condition
        if ($result) { return $result }
        Start-Sleep -Milliseconds 10
    } while ($timer.ElapsedMilliseconds -lt $TimeoutMs)
    throw $Failure
}

function Last-Trace([string]$Path, [string]$Prefix) {
    Read-Trace $Path | Where-Object { $_.StartsWith($Prefix) } | Select-Object -Last 1
}

function Test-Pixel($Color, [int[]]$ExpectedRgb) {
    # Tolerance accommodates minor desktop compositing/color differences.
    return ([math]::Abs([int]$Color.R - $ExpectedRgb[0]) -le 6 -and
        [math]::Abs([int]$Color.G - $ExpectedRgb[1]) -le 6 -and
        [math]::Abs([int]$Color.B - $ExpectedRgb[2]) -le 6)
}

function Save-Capture([IntPtr]$Hwnd, [string]$Path, [int[]]$ExpectedRgb, [int]$ActiveTab, [bool]$Wide = $false) {
    if ($NoScreenshots) { return }
    [GpuiSmoke]::RequireForeground($Hwnd)
    $rect = [GpuiSmoke]::ScreenClient($Hwnd)
    $area = [GpuiSmoke]::WorkArea($Hwnd)
    if ($rect.Left -lt $area.Left -or $rect.Top -lt $area.Top -or $rect.Right -gt $area.Right -or $rect.Bottom -gt $area.Bottom) {
        throw 'Client exceeds monitor work area. Increase the desktop resolution or rerun with -NoScreenshots.'
    }
    $dpi = [GpuiSmoke]::GetDpiForWindow($Hwnd)
    $swatchX = [int](130 * $dpi / 96)
    $swatchY = [int](235 * $dpi / 96)
    $bitmap = [Drawing.Bitmap]::new(($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top))
    $badgeX = $bitmap.Width - [int](43 * $dpi / 96)
    $badgeY = [int](49 * $dpi / 96)
    $tabY = [int](130 * $dpi / 96)
    $expectedBadge = if ($Wide) { @(0x76, 0xAD, 0x64) } else { @(0x3B, 0x4B, 0x6A) }
    try {
        $canvas = [Drawing.Graphics]::FromImage($bitmap)
        try {
            $timer = [Diagnostics.Stopwatch]::StartNew()
            do {
                [GpuiSmoke]::RequireForeground($Hwnd)
                [void][GpuiSmoke]::DwmFlush()
                $canvas.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
                $color = $bitmap.GetPixel($swatchX, $swatchY)
                $badge = $bitmap.GetPixel($badgeX, $badgeY)
                $matched = (Test-Pixel $color $ExpectedRgb) -and (Test-Pixel $badge $expectedBadge)
                for ($index = 0; $index -lt 3; $index++) {
                    $tabX = [int]((248 + 100 * $index) * $dpi / 96)
                    $tabColor = $bitmap.GetPixel($tabX, $tabY)
                    $expectedTab = if ($index -eq $ActiveTab) { @(0x59, 0x7C, 0xBE) } else { @(0x24, 0x36, 0x50) }
                    $matched = $matched -and (Test-Pixel $tabColor $expectedTab)
                }
                if (!$matched) { Start-Sleep -Milliseconds 25 }
            } while (!$matched -and $timer.ElapsedMilliseconds -lt 4000)
        } finally { $canvas.Dispose() }
        $bitmap.Save($Path, [Drawing.Imaging.ImageFormat]::Png)
        if (!$matched) { throw "Expected visible GPUI state, tab $ActiveTab and wide=$Wide. Got swatch $color and badge $badge; see $Path." }
    } finally { $bitmap.Dispose() }
}

function Find-RehearsalWindow([string]$Installation, [string]$Exe = 'schedule-fixture.exe') {
    $expected = Join-Path $Installation $Exe
    foreach ($process in @(Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($Exe)) -ErrorAction SilentlyContinue)) {
        if ($process.Path -ne $expected) { continue }
        $window = [GpuiSmoke]::Find($process.Id, 'MPEI GPUI Schedule', '')
        if ($window -ne [IntPtr]::Zero) {
            return [pscustomobject]@{ Handle = $window; ProcessId = $process.Id }
        }
    }
}

function Test-RehearsalOffer([IntPtr]$Window, [switch]$Declined) {
    [GpuiSmoke]::RequireForeground($Window)
    [void][GpuiSmoke]::DwmFlush()
    $rect = [GpuiSmoke]::ScreenClient($Window)
    $dpi = [GpuiSmoke]::GetDpiForWindow($Window)
    $bitmap = [Drawing.Bitmap]::new(1, 1)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $points = @(
            @{ X = 664; Color = @(41, 57, 80); Button = $true },
            @{ X = 701; Color = @(24, 35, 56) },
            @{ X = 744; Color = @(41, 57, 80); Button = $true },
            @{ X = 797; Color = @(24, 35, 56) }
        )
        if ($Declined) { $points = @(@{ X = 701; Color = @(41, 57, 80); Button = $true }) }
        foreach ($point in $points) {
            $x = $rect.Left + [int]($point.X * $dpi / 96)
            $y = $rect.Top + [int](101 * $dpi / 96)
            $graphics.CopyFromScreen($x, $y, 0, 0, $bitmap.Size)
            $actual = $bitmap.GetPixel(0, 0)
            # A stationary pointer can already be over a control when a new
            # window opens in the same position. Hover is a painted button too.
            if (!(Test-Pixel $actual $point.Color) -and
                !($point.Button -and (Test-Pixel $actual @(65, 88, 121)))) { return $false }
        }
        return $true
    } finally { $graphics.Dispose(); $bitmap.Dispose() }
}

function Save-NativeFrame([IntPtr]$Window, [string]$Path) {
    [GpuiSmoke]::RequireForeground($Window)
    [void][GpuiSmoke]::DwmFlush()
    $rect = [GpuiSmoke]::ScreenClient($Window)
    $bitmap = [Drawing.Bitmap]::new(($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top))
    try {
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        try { $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size) }
        finally { $graphics.Dispose() }
        $bitmap.Save($Path, [Drawing.Imaging.ImageFormat]::Png)
    } finally { $bitmap.Dispose() }
}

function Test-RestoredSchedulePaint([IntPtr]$Window) {
    [void][GpuiSmoke]::DwmFlush()
    $rect = [GpuiSmoke]::ScreenClient($Window)
    $dpi = [GpuiSmoke]::GetDpiForWindow($Window)
    $bit = [Drawing.Bitmap]::new(1, 1)
    $graphics = [Drawing.Graphics]::FromImage($bit)
    try {
        foreach ($sample in @(@{ X = 165; Y = 253 }, @{ X = 178; Y = 286 })) {
            $x = $rect.Left + [int]($sample.X * $dpi / 96)
            $y = $rect.Top + [int]($sample.Y * $dpi / 96)
            $graphics.CopyFromScreen($x, $y, 0, 0, $bit.Size)
            if (!(Test-Pixel ($bit.GetPixel(0, 0)) @(36, 59, 85))) { return $false }
        }
        return $true
    } finally { $graphics.Dispose(); $bit.Dispose() }
}

# Same public presentation and storage as release, with fictional wire data.
function Invoke-WireCache {
    if (!$Schedule -or $WireSchedule -or $BaselineExecutable -or $NoScreenshots) {
        throw 'Use -WireCache with -Schedule and screenshots.'
    }
    foreach ($phase in @('online', 'offline')) {
        $trace = Join-Path $evidence "$phase.trace"
        $info = [Diagnostics.ProcessStartInfo]::new($gpuiPath)
        $info.Arguments = '--schedule-wire-test'
        $info.UseShellExecute = $false
        $info.EnvironmentVariables['LOCALAPPDATA'] = $scratch
        $info.EnvironmentVariables['MPEI_GPUI_TRACE'] = $trace
        $info.EnvironmentVariables['MPEI_GPUI_WIRE_CACHE_TEST'] = $phase
        $proc = [Diagnostics.Process]::Start($info)
        $hwnd = [IntPtr]::Zero
        try {
            $hwnd = Wait-Smoke $proc {
                $window = [GpuiSmoke]::Find($proc.Id, $Title, '')
                if ($window -ne [IntPtr]::Zero) { $window }
            } 'Missing public Schedule replay window.'
            [GpuiSmoke]::Place($hwnd, 800, 650)
            [GpuiSmoke]::BringFront($hwnd, $proc.Id)
            if ($phase -eq 'online') {
                [void](Wait-Smoke $proc { (Last-Trace $trace 'render ') -like 'render *' } 'Schedule did not render.')
                [GpuiSmoke]::Key($hwnd, 0x30)
                [GpuiSmoke]::Key($hwnd, 0x31)
                [void](Wait-Smoke $proc { (Last-Trace $trace 'completion ') -eq 'completion all true "01"' } 'Synthetic group not found.')
                [GpuiSmoke]::Key($hwnd, 0x0D)
                [void](Wait-Smoke $proc { (Last-Trace $trace 'public-week ') -eq 'public-week 701 2026-10-05 ready' } 'Synthetic week did not load.')
                [GpuiSmoke]::Key($hwnd, 0x22)
                [void](Wait-Smoke $proc { (Last-Trace $trace 'public-week ') -eq 'public-week 701 2026-10-12 ready' } 'The upcoming week did not load.')
                [GpuiSmoke]::Key($hwnd, 0x24)
                [GpuiSmoke]::Key($hwnd, 0x21)
                [void](Wait-Smoke $proc { (Last-Trace $trace 'public-week ') -eq 'public-week 701 2026-09-28 ready' } 'The historical week did not load.')
            } else {
                [void](Wait-Smoke $proc { (Last-Trace $trace 'public-week ') -eq 'public-week 701 2026-10-05 error' } 'Startup did not experience the synthetic outage.')
                if (@(Read-Trace $trace) -notcontains 'public-week 701 2026-10-05 cache') { throw 'No timetable was restored from disk.' }
                [GpuiSmoke]::Key($hwnd, 0x28)
                [GpuiSmoke]::Key($hwnd, 0x0D)
                [void](Wait-Smoke $proc {
                    $state = Last-Trace $trace 'state '
                    $state -like 'state schedule 2026-10-05 1:09:20 *' -and $state -notlike '* closed'
                } 'Cached timetable could not open a lesson after restart.')
                Save-NativeFrame $hwnd (Join-Path $evidence 'schedule-reopened-offline.png')
                [GpuiSmoke]::Key($hwnd, 0x21)
                [void](Wait-Smoke $proc { (Last-Trace $trace 'public-week ') -eq 'public-week 701 2026-09-28 cache' } 'The historical week was not restored from disk.')
                [GpuiSmoke]::Key($hwnd, 0x28)
                [GpuiSmoke]::Key($hwnd, 0x0D)
                [void](Wait-Smoke $proc {
                    $state = Last-Trace $trace 'state '
                    $state -like 'state schedule 2026-09-28 1:09:20 *' -and $state -notlike '* closed'
                } 'The cached historical lesson did not open.')
                Save-NativeFrame $hwnd (Join-Path $evidence 'schedule-historical-offline.png')
                if (@(Read-Trace $trace) -contains 'public-week 701 2026-09-28 error') { throw 'Opening the historical cache made a redundant request.' }
                [GpuiSmoke]::ControlKey($hwnd, 0x52, $false) # Ctrl+R
                [void](Wait-Smoke $proc { (Last-Trace $trace 'public-week ') -eq 'public-week 701 2026-09-28 error' } 'Manual refresh did not request the open historical week.')
                [void](Wait-Smoke $proc {
                    $state = Last-Trace $trace 'state '
                    $state -like 'state schedule 2026-09-28 1:09:20 *' -and $state -notlike '* closed'
                } 'Failed manual refresh lost the open lesson.')
                Save-NativeFrame $hwnd (Join-Path $evidence 'schedule-manual-refresh-offline.png')
                [GpuiSmoke]::Key($hwnd, 0x21)
                [void](Wait-Smoke $proc { (Last-Trace $trace 'public-week ') -eq 'public-week 701 2026-09-21 error' } 'A never-viewed week did not request its timetable.')
                [GpuiSmoke]::Key($hwnd, 0x24)
                [GpuiSmoke]::Key($hwnd, 0x22)
                [void](Wait-Smoke $proc { (Last-Trace $trace 'public-week ') -eq 'public-week 701 2026-10-12 cache' } 'No upcoming timetable was restored from disk.')
                [GpuiSmoke]::Key($hwnd, 0x28)
                [GpuiSmoke]::Key($hwnd, 0x0D)
                [void](Wait-Smoke $proc {
                    $state = Last-Trace $trace 'state '
                    $state -like 'state schedule 2026-10-12 1:11:10 *' -and $state -notlike '* closed'
                } 'The cached upcoming lesson did not open.')
                # A displaced current-week reply can finish just after this error.
                # Match the requested week, not the last event from any request.
                [void](Wait-Smoke $proc { @(Read-Trace $trace) -ccontains 'public-week 701 2026-10-12 error' } 'The upcoming week did not refresh automatically.')
                [void](Wait-Smoke $proc {
                    $state = Last-Trace $trace 'state '
                    $state -like 'state schedule 2026-10-12 1:11:10 *' -and $state -notlike '* closed'
                } 'Failed refresh lost the upcoming lesson.')
                Save-NativeFrame $hwnd (Join-Path $evidence 'schedule-upcoming-offline.png')
            }
            if (![GpuiSmoke]::PostMessage($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) -or
                !$proc.WaitForExit(5000) -or $proc.ExitCode -ne 0) { throw 'Schedule did not close cleanly.' }
        } finally {
            if (!$proc.HasExited) { $proc.Kill(); $proc.WaitForExit() }
            $proc.Dispose()
        }
    }
}

function Invoke-ReleaseUpdateReplay {
    if (!$Schedule -or !$UpdateCandidate -or $UpdateSupervisor -or $BaselineExecutable) {
        throw 'Supply the two actual GPUI executables and the offline release assets.'
    }
    $candidate = (Resolve-Path -LiteralPath $UpdateCandidate).ProviderPath
    $feed = (Resolve-Path -LiteralPath $ReleaseReplay).ProviderPath
    $originalHash = (Get-FileHash -LiteralPath $gpuiPath -Algorithm SHA256).Hash
    $candidateHash = (Get-FileHash -LiteralPath $candidate -Algorithm SHA256).Hash
    if ($candidateHash -eq $originalHash) { throw 'Expected two distinct app builds.' }
    if ([GpuiSmoke]::Find(0, $Title, '') -ne [IntPtr]::Zero) {
        throw 'Close all other GPUI Schedule windows before the rehearsal.'
    }
    foreach ($case in @('invalid', 'signed', 'rollback', 'blocked')) {
        $root = (New-Item -ItemType Directory -Path (Join-Path $scratch $case)).FullName
        $program = Join-Path $root 'MPEI-Lite-Win.exe'
        Copy-Item -LiteralPath $gpuiPath -Destination $program
        $assets = Join-Path $root 'feed'
        Copy-Item -LiteralPath $feed -Destination $assets -Recurse
        if ($case -eq 'invalid') { [IO.File]::WriteAllText((Join-Path $assets 'update.json.sig'), 'invalid') }
        if ($case -eq 'rollback') { [IO.File]::WriteAllText((Join-Path $assets 'abort-2026.12.07.2'), '') }
        $trace = Join-Path $evidence "$case.trace"
        $info = [Diagnostics.ProcessStartInfo]::new($program)
        $info.Arguments = ('--mpei-update-test "{0}"' -f $assets)
        $info.UseShellExecute = $false
        $info.EnvironmentVariables['MPEI_GPUI_TRACE'] = $trace
        $proc = [Diagnostics.Process]::Start($info)
        $lock = $null
        $replacement = $null
        $hwnd = [IntPtr]::Zero
        try {
            $hwnd = Wait-Smoke $proc {
                $window = [GpuiSmoke]::Find($proc.Id, $Title, '')
                if ($window -ne [IntPtr]::Zero) { $window }
            } 'Missing release Schedule window.'
            [GpuiSmoke]::Place($hwnd, 800, 650)
            [GpuiSmoke]::BringFront($hwnd, $proc.Id)
            [GpuiSmoke]::NeutralCursor($hwnd)
            if ($case -eq 'invalid') {
                [void](Wait-Smoke $proc { @(Read-Trace $trace) -contains 'app-update unreadable' } 'Invalid signature was not rejected.')
                if ((Get-FileHash -LiteralPath $program).Hash -ne $originalHash) { throw 'Unapproved image changed.' }
                continue
            }
            [void](Wait-Smoke $proc { @(Read-Trace $trace) -contains 'app-update offered 2026.12.07.2' } 'The signed release was not offered.')
            [GpuiSmoke]::Key($hwnd, 0x30)
            [GpuiSmoke]::Key($hwnd, 0x31)
            [void](Wait-Smoke $proc { @(Read-Trace $trace) -contains 'completion all true "01"' } 'Could not find the fixture group.')
            [GpuiSmoke]::Key($hwnd, 0x0D)
            [void](Wait-Smoke $proc { @(Read-Trace $trace) -contains 'public-week 701 2026-10-05 ready' } 'No selected timetable.')
            [void](Wait-Smoke $proc { Test-RehearsalOffer $hwnd } 'Consent controls not visible.')
            Save-NativeFrame $hwnd (Join-Path $evidence "$case-offer.png")
            [GpuiSmoke]::Click($hwnd, 665, 108)
            [GpuiSmoke]::NeutralCursor($hwnd)
            [void](Wait-Smoke $proc { @(Read-Trace $trace) -contains 'app-update declined' } 'No explicit decline.')
            if ((Get-FileHash -LiteralPath $program).Hash -ne $originalHash) { throw 'Declined image changed.' }
            [GpuiSmoke]::ControlKey($hwnd, 0x55, $false)
            [void](Wait-Smoke $proc {
                @(Read-Trace $trace | Where-Object { $_ -eq 'app-update offered 2026.12.07.2' }).Count -eq 2
            } 'No new verified offer after decline.')
            [void](Wait-Smoke $proc { Test-RehearsalOffer $hwnd } 'Consent controls not repainted.')
            if ($case -eq 'blocked') {
                $lock = [IO.File]::Open($program, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
            }
            [GpuiSmoke]::Click($hwnd, 745, 108)
            if (!$proc.WaitForExit(20000) -or $proc.ExitCode -ne 0) { throw 'The old app did not exit after handoff.' }
            $restart = [Diagnostics.Stopwatch]::StartNew()
            do {
                $window = Find-RehearsalWindow $root 'MPEI-Lite-Win.exe'
                if ($window) { break }
                Start-Sleep -Milliseconds 50
            } while ($restart.ElapsedMilliseconds -lt 25000)
            if (!$window -or $window.ProcessId -eq $proc.Id) { throw 'No new Schedule process after consent.' }
            $replacement = Get-Process -Id $window.ProcessId
            $hwnd = $window.Handle
            $expected = if ($case -eq 'signed') { $candidateHash } else { $originalHash }
            $version = if ($case -eq 'signed') { '2026.12.07.2' } else { '2026.12.07.1' }
            [void](Wait-Smoke $replacement { @(Read-Trace $trace) -contains "app-update window $version" } 'Wrong launched version.')
            if ((Get-FileHash -LiteralPath $program).Hash -ne $expected) { throw 'Wrong installed executable after restart.' }
            [void](Wait-Smoke $replacement { @(Read-Trace $trace) -contains 'public-week 701 2026-10-05 ready' } 'Timetable selection was not restored.')
            [void](Wait-Smoke $replacement {
                !(Get-ChildItem -LiteralPath $root -Force | Where-Object { $_.Name -like '.mpei-update-*' })
            } 'Completed update stage was not cleaned.')
            [GpuiSmoke]::Place($hwnd, 800, 650)
            [GpuiSmoke]::BringFront($hwnd, $replacement.Id)
            [void](Wait-Smoke $replacement { Test-RestoredSchedulePaint $hwnd } 'Restored timetable did not visibly paint.')
            Save-NativeFrame $hwnd (Join-Path $evidence "$case-restarted.png")
            "$case $version $expected"
        } finally {
            if ($lock) { $lock.Dispose() }
            $live = if ($replacement) { $replacement } else { $proc }
            if (!$live.HasExited) {
                if ($hwnd -ne [IntPtr]::Zero) { [void][GpuiSmoke]::PostMessage($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) }
                if (!$live.WaitForExit(5000)) { $live.Kill(); $live.WaitForExit() }
            }
            $proc.Dispose()
            if ($replacement) { $replacement.Dispose() }
        }
    }
}

function Invoke-ScheduleUpdateRehearsal {
    Add-Type -AssemblyName System.Drawing
    $supervisor = (Resolve-Path -LiteralPath $UpdateSupervisor).ProviderPath
    $candidate = (Resolve-Path -LiteralPath $UpdateCandidate).ProviderPath
    $oldDigest = (Get-FileHash -LiteralPath $gpuiPath -Algorithm SHA256).Hash
    $newDigest = (Get-FileHash -LiteralPath $candidate -Algorithm SHA256).Hash
    $group = -join ([char[]]@(0x422, 0x415, 0x421, 0x422, 0x2d, 0x30, 0x31))
    foreach ($scenario in @('bad-signature', 'signed', 'fail-launch', 'blocked-replacement')) {
        $log = Join-Path $evidence "$scenario.log"
        $errorLog = Join-Path $evidence "$scenario.stderr.log"
        $arguments = '"' + $gpuiPath + '" "' + $candidate + '" ' + $scenario
        $controller = Start-Process -FilePath $supervisor -ArgumentList $arguments -PassThru `
            -RedirectStandardOutput $log -RedirectStandardError $errorLog
        # Keep a process handle from startup so WaitForExit can read a reliable
        # native exit code after a fast successful rehearsal.
        [void]$controller.Handle
        $installation = $null
        $window = $null
        $trace = $null
        try {
            $line = Wait-Smoke $controller { Last-Trace $log 'rehearsal-ready ' } 'No disposable installation.'
            $installation = $line.Substring('rehearsal-ready '.Length)
            $program = Join-Path $installation 'schedule-fixture.exe'
            $trace = Join-Path $installation 'old.trace'
            $window = Wait-Smoke $controller { Find-RehearsalWindow $installation } 'Old Schedule window missing.'
            [GpuiSmoke]::Place($window.Handle, 800, 650)
            [GpuiSmoke]::BringFront($window.Handle, $window.ProcessId)
            [GpuiSmoke]::NeutralCursor($window.Handle)
            if ($scenario -eq 'bad-signature') {
                [GpuiSmoke]::ControlKey($window.Handle, 0x55, $false)
                [void](Wait-Smoke $controller { (Last-Trace $trace 'app-update ') -eq 'app-update rejected' } 'Bad signature was not rejected.')
                if ((Test-Path -LiteralPath (Join-Path $installation 'approval')) -or
                    (Get-FileHash -LiteralPath $program -Algorithm SHA256).Hash -ne $oldDigest) {
                    throw 'The old executable changed without consent.'
                }
            } else {
                [GpuiSmoke]::Key($window.Handle, 0x30)
                [GpuiSmoke]::Key($window.Handle, 0x31)
                [void](Wait-Smoke $controller { (Last-Trace $trace 'search ') -like 'search schedule open all ready "01"*' } 'Fixture group was not found.')
                [GpuiSmoke]::ControlKey($window.Handle, 0x44, $false)
                [GpuiSmoke]::Key($window.Handle, 0x0D)
                [void](Wait-Smoke $controller { (Last-Trace $trace 'profile ') -like "*selected=$group" } 'Fixture selection was not saved.')
                [GpuiSmoke]::ControlKey($window.Handle, 0x55, $false)
                [void](Wait-Smoke $controller { (Last-Trace $trace 'app-update ') -eq 'app-update offered 2026.12.07.2' } 'No verified offer.')
                [void](Wait-Smoke $controller { Test-RehearsalOffer $window.Handle } 'The offer controls did not paint.')
                Save-NativeFrame $window.Handle (Join-Path $evidence "$scenario-offer.png")
                [GpuiSmoke]::Click($window.Handle, 665, 108)
                [GpuiSmoke]::NeutralCursor($window.Handle)
                [void](Wait-Smoke $controller { (Last-Trace $trace 'app-update ') -eq 'app-update declined' } 'Decline did not reach the Schedule window.')
                [void](Wait-Smoke $controller { Test-RehearsalOffer $window.Handle -Declined } 'The declined offer did not disappear.')
                if ((Test-Path -LiteralPath (Join-Path $installation 'approval')) -or
                    (Get-FileHash -LiteralPath $program -Algorithm SHA256).Hash -ne $oldDigest) {
                    throw 'Decline did not leave the old executable intact.'
                }
                [GpuiSmoke]::ControlKey($window.Handle, 0x55, $false)
                [void](Wait-Smoke $controller { (Last-Trace $trace 'app-update ') -eq 'app-update offered 2026.12.07.2' } 'No verified re-check.')
                [void](Wait-Smoke $controller { Test-RehearsalOffer $window.Handle } 'The rechecked offer controls did not paint.')
                [GpuiSmoke]::Click($window.Handle, 745, 108)
                $verdict = switch ($scenario) {
                    'signed' { 'installed 2026.12.07.2' }
                    'blocked-replacement' { 'blocked 2026.12.07.1' }
                    default { 'restored 2026.12.07.1' }
                }
                [void](Wait-Smoke $controller { @(Read-Trace $log) -contains $verdict } 'No verified restart outcome.' 30000)
                if (@(Read-Trace $log) -notcontains 'old-exited 2026.12.07.1') { throw 'No original process exit evidence.' }
                $expectedDigest = if ($scenario -eq 'signed') { $newDigest } else { $oldDigest }
                if ((Get-FileHash -LiteralPath $program -Algorithm SHA256).Hash -ne $expectedDigest) { throw 'Wrong installed executable.' }
                $restartedTrace = Join-Path $installation $(if ($scenario -eq 'signed') { 'new.trace' } else { 'restored.trace' })
                $profileLine = Last-Trace $restartedTrace 'profile '
                if (!$profileLine -or !$profileLine.Contains("favorites=[$group]") -or !$profileLine.EndsWith("selected=$group")) {
                    throw 'The Schedule profile did not survive the restart.'
                }
                Copy-Item -LiteralPath $restartedTrace -Destination (Join-Path $evidence "$scenario-restarted.trace")
                $oldProcessId = $window.ProcessId
                $window = Wait-Smoke $controller { Find-RehearsalWindow $installation } 'Restarted Schedule window missing.'
                if ($window.ProcessId -eq $oldProcessId) { throw 'The original process is still running.' }
                [GpuiSmoke]::BringFront($window.Handle, $window.ProcessId)
                if ($scenario -eq 'blocked-replacement') {
                    if (@(Read-Trace $log) -notcontains 'held Windows executable sharing lock') {
                        throw 'No real Windows sharing lock in the denial scenario.'
                    }
                    $reopened = @(Read-Trace $restartedTrace)
                    if ($reopened -notcontains 'app-update replacement blocked' -or
                        @($reopened -eq 'app-update window 2026.12.07.1').Count -ne 1 -or
                        (Test-Path -LiteralPath (Join-Path $installation 'new.trace')) -or
                        (Test-Path -LiteralPath (Join-Path $installation 'approval'))) {
                        throw 'The old window did not reopen once with a cleared update and a blocked notice.'
                    }
                    Save-NativeFrame $window.Handle (Join-Path $evidence 'blocked-replacement-reopened.png')
                }
            }
            Copy-Item -LiteralPath $trace -Destination (Join-Path $evidence "$scenario-old.trace")
            [GpuiSmoke]::ControlKey($window.Handle, 0x51, $false)
            if (!$controller.WaitForExit(10000)) { throw "Rehearsal did not exit: $scenario." }
            if ($null -eq $controller.ExitCode -or $controller.ExitCode -ne 0) {
                throw "Rehearsal failed: $scenario (exit $($controller.ExitCode))."
            }
            if ($scenario -eq 'bad-signature' -and @(Read-Trace $log) -notcontains 'unchanged 2026.12.07.1') {
                throw 'No unchanged result after signature rejection.'
            }
        } catch {
            if ($window) {
                try { Save-NativeFrame $window.Handle (Join-Path $evidence "$scenario-failure.png") }
                catch { Write-Warning "Could not capture the failed rehearsal frame: $_" }
            }
            if ($trace -and (Test-Path -LiteralPath $trace)) {
                Copy-Item -LiteralPath $trace -Destination (Join-Path $evidence "$scenario-failure.trace")
            }
            throw
        } finally {
            if (!$controller.HasExited) {
                if ($installation) {
                    $window = Find-RehearsalWindow $installation
                    if ($window) { [void][GpuiSmoke]::PostMessage($window.Handle, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) }
                }
                if (!$controller.WaitForExit(3000)) { $controller.Kill() }
            }
            $controller.Dispose()
        }
    }
    'Hosted Windows GPUI in-app update, consent, restart, rollback and blocked replacement passed.'
}

function Invoke-PortableSchedule {
    Add-Type -AssemblyName System.Drawing
    $folderName = (-join ([char[]]@(0x41C, 0x42D, 0x418))) + ' Portable Test'
    $folder = (New-Item -Path (Join-Path $scratch $folderName) -ItemType Directory).FullName
    # The fixture only accepts a named direct child of the process temp root.
    # Keep both the temp root and profile separate from the installation.
    $profile = (New-Item -Path (Join-Path $scratch 'mpei-gpui-profile.portable') -ItemType Directory).FullName
    $exe = Join-Path $folder 'MPEI-Lite-GPUI.exe'
    Copy-Item -LiteralPath $gpuiPath -Destination $exe
    $digest = (Get-FileHash -LiteralPath $gpuiPath -Algorithm SHA256).Hash
    if (@(Get-ChildItem -LiteralPath $folder -Force).Count -ne 1 -or
        (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $digest) {
        throw 'Standalone folder must start with just the unchanged executable.'
    }
    "$digest  MPEI-Lite-GPUI.exe" | Set-Content -LiteralPath (Join-Path $evidence 'executable.sha256') -Encoding Ascii

    $group = -join ([char[]]@(0x422, 0x415, 0x421, 0x422, 0x2d, 0x30, 0x31))
    foreach ($phase in @('first', 'restored')) {
        $trace = Join-Path $evidence "$phase.trace"
        Remove-Item -LiteralPath $trace -ErrorAction SilentlyContinue
        $start = [Diagnostics.ProcessStartInfo]::new($exe)
        $start.UseShellExecute = $false
        $start.WorkingDirectory = $folder
        $start.EnvironmentVariables['PATH'] = "$env:SystemRoot\System32;$env:SystemRoot"
        $start.EnvironmentVariables['TEMP'] = $scratch
        $start.EnvironmentVariables['TMP'] = $scratch
        $start.EnvironmentVariables['LOCALAPPDATA'] = $profile
        $start.EnvironmentVariables['MPEI_GPUI_PROFILE_DIR'] = $profile
        $start.EnvironmentVariables['MPEI_GPUI_TRACE'] = $trace
        [void]$start.EnvironmentVariables.Remove('MPEI_GPUI_WEEK_SMOKE')
        $process = [Diagnostics.Process]::Start($start)
        $window = [IntPtr]::Zero
        try {
            $window = Wait-Smoke $process {
                $handle = [GpuiSmoke]::Find($process.Id, $Title, $null)
                if ($handle -ne [IntPtr]::Zero) { $handle }
            } 'Standalone executable never showed its own Schedule window.'
            [GpuiSmoke]::Place($window, 800, 650)
            [GpuiSmoke]::BringFront($window, $process.Id)
            [void](Wait-Smoke $process { @(Read-Trace $trace) -contains 'render 800 650 compact' } 'Standalone window did not render.')
            if ($phase -eq 'first') {
                [void](Wait-Smoke $process {
                    (Last-Trace $trace 'profile ') -eq 'profile favorites=[] recent=[] selected=-'
                } 'The standalone profile did not start empty.')
                Save-NativeFrame $window (Join-Path $evidence 'first-search.png')
                [GpuiSmoke]::Key($window, 0x30)
                [GpuiSmoke]::Key($window, 0x31)
                [void](Wait-Smoke $process {
                    (Last-Trace $trace 'search ') -like 'search schedule open all ready "01"*'
                } 'No result for the fixture group.')
                [GpuiSmoke]::ControlKey($window, 0x44, $false)
                [GpuiSmoke]::Key($window, 0x0D)
            }
            [void](Wait-Smoke $process {
                (Last-Trace $trace 'profile ') -eq "profile favorites=[$group] recent=[$group] selected=$group" -and
                    (Last-Trace $trace 'search ') -like 'search schedule closed *'
            } 'The standalone timetable or its favorite was not restored.')
            # The normal startup path must not use the test updater, even if its
            # rehearsal shortcut reaches this window.
            [GpuiSmoke]::ControlKey($window, 0x55, $false)
            Save-NativeFrame $window (Join-Path $evidence "$phase-timetable.png")
            [GpuiSmoke]::ControlKey($window, 0x51, $false)
            if (!$process.WaitForExit(10000) -or $process.ExitCode -ne 0) { throw 'Standalone client did not quit cleanly.' }
            if (@(Read-Trace $trace) -match '^app-update ') { throw 'Normal mode exposed the test updater.' }
            if (!(Test-Path -LiteralPath (Join-Path $profile 'profile.json') -PathType Leaf)) {
                throw 'Standalone client did not write the isolated fixture profile.'
            }
        } finally {
            if (!$process.HasExited) { $process.Kill(); $process.WaitForExit() }
            $process.Dispose()
        }
    }
    if (@(Get-ChildItem -LiteralPath $folder -Force).Count -ne 1 -or
        (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $digest) {
        throw 'The standalone installation was changed by normal startup.'
    }
    'Standalone Windows GPUI reopened the saved synthetic timetable.'
}

function Measure-Launch([string]$Exe, [string]$Kind, [int]$Trial) {
    $prefix = Join-Path $evidence "$Kind-$Trial"
    $trace = "$prefix.trace"
    if (Test-Path -LiteralPath $trace) { Remove-Item -LiteralPath $trace }
    $info = [Diagnostics.ProcessStartInfo]::new($Exe)
    $info.UseShellExecute = $false
    $info.WorkingDirectory = Split-Path -Parent $Exe
    if ($WireSchedule) { $info.Arguments = '--schedule-wire-test' }
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.EnvironmentVariables['LOCALAPPDATA'] = (New-Item -ItemType Directory -Path (Join-Path $scratch "$Kind-$Trial")).FullName
    if ($CompareSchedule) {
        $info.EnvironmentVariables['APPDATA'] = $info.EnvironmentVariables['LOCALAPPDATA']
        [void]$info.EnvironmentVariables.Remove('MPEI_GPUI_PROFILE_DIR')
        [void]$info.EnvironmentVariables.Remove('MPEI_GPUI_WEEK_SMOKE')
        # No credentials or real service calls in this unused-profile benchmark.
        $info.EnvironmentVariables['HTTPS_PROXY'] = 'http://127.0.0.1:9'
        $info.EnvironmentVariables['HTTP_PROXY'] = 'http://127.0.0.1:9'
        $info.EnvironmentVariables['NO_PROXY'] = ''
    }
    if ($Kind -eq 'gpui') {
        $info.EnvironmentVariables['MPEI_GPUI_TRACE'] = $trace
    } else {
        [void]$info.EnvironmentVariables.Remove('MPEI_GPUI_TRACE')
        [void]$info.EnvironmentVariables.Remove('MPEI_WEBVIEW_SYNTHETIC')
        # No live service requests from the otherwise untouched Win32 shell.
        $info.EnvironmentVariables['HTTPS_PROXY'] = 'http://127.0.0.1:9'
        $info.EnvironmentVariables['HTTP_PROXY'] = 'http://127.0.0.1:9'
        $info.EnvironmentVariables['NO_PROXY'] = ''
        if ([GpuiSmoke]::Find(0, $null, 'MPEI.Lite.Win.Main') -ne [IntPtr]::Zero) {
            throw 'Close your existing MPEI Lite Win instance before running the baseline.'
        }
    }

    $timer = [Diagnostics.Stopwatch]::StartNew()
    $proc = [Diagnostics.Process]::Start($info)
    if (!$proc) { throw "Could not start $Kind trial $Trial." }
    $stdout = $proc.StandardOutput.ReadToEndAsync()
    $stderr = $proc.StandardError.ReadToEndAsync()
    $hwnd = [IntPtr]::Zero
    try {
        $hwnd = Wait-Smoke $proc {
            $window = if ($Kind -eq 'gpui') {
                [GpuiSmoke]::Find($proc.Id, $Title, $null)
            } else {
                [GpuiSmoke]::Find($proc.Id, $null, 'MPEI.Lite.Win.Main')
            }
            if ($window -ne [IntPtr]::Zero) { $window }
        } "$Kind never showed its own window."
        $windowMs = [math]::Round($timer.Elapsed.TotalMilliseconds, 2)
        $renderMs = $null
        if ($Kind -eq 'gpui') {
            [void](Wait-Smoke $proc {
                $line = Last-Trace $trace 'render '
                if ($Schedule) { $line -match '^render [1-9]\d* [1-9]\d* (compact|wide)$' }
                else { $line -match '^render\s+[1-9]\d*(?:\.\d+)?\s+[1-9]\d*(?:\.\d+)?$' }
            } 'No real GPUI render event.')
            $renderMs = [math]::Round($timer.Elapsed.TotalMilliseconds, 2)
        }
        $dpi = [GpuiSmoke]::GetDpiForWindow($hwnd)
        if ($ExpectedDpi -ne 0 -and $ExpectedDpi -ne $dpi) {
            throw "Expected $ExpectedDpi DPI; $Kind window reported $dpi."
        }
        $idle = [Diagnostics.Stopwatch]::StartNew()
        $cpuStart = $proc.TotalProcessorTime.TotalMilliseconds
        Start-Sleep -Seconds $IdleSeconds
        $proc.Refresh()
        if ($proc.HasExited) { throw "$Kind exited before the idle measurement completed." }
        $cpu = $proc.TotalProcessorTime.TotalMilliseconds - $cpuStart
        $work = [GpuiSmoke]::WorkArea($hwnd)
        $metrics = [ordered]@{
            trial = $Trial
            dpi = $dpi
            monitor_work_area_px = @(($work.Right - $work.Left), ($work.Bottom - $work.Top))
            startup_to_visible_window_ms = $windowMs
            startup_to_render_trace_ms = $renderMs
            idle_wall_ms = [math]::Round($idle.Elapsed.TotalMilliseconds, 2)
            idle_cpu_ms = [math]::Round($cpu, 2)
            working_set_bytes = $proc.WorkingSet64
            private_working_set_bytes = [GpuiSmoke]::PrivateWorkingSet($proc.Handle)
            private_committed_bytes = $proc.PrivateMemorySize64
        }
        if ($MeasureSettledIdle) {
            # Keep the same process open, without input. Exclude start-up and the
            # warmup from the second CPU delta; never compare cumulative CPU.
            $warmup = [Diagnostics.Stopwatch]::StartNew()
            Start-Sleep -Seconds 8
            $proc.Refresh()
            if ($proc.HasExited) { throw "$Kind exited during the settled warmup." }
            $settledCpuStart = $proc.TotalProcessorTime.TotalMilliseconds
            $metrics['settled_warmup_ms'] = [math]::Round($warmup.Elapsed.TotalMilliseconds, 2)
            $settled = [Diagnostics.Stopwatch]::StartNew()
            Start-Sleep -Seconds 10
            $proc.Refresh()
            if ($proc.HasExited) { throw "$Kind exited during the settled sample." }
            $metrics['settled_cpu_ms'] = [math]::Round(
                $proc.TotalProcessorTime.TotalMilliseconds - $settledCpuStart, 2)
            $metrics['settled_wall_ms'] = [math]::Round($settled.Elapsed.TotalMilliseconds, 2)
            $remaining = if ($Kind -eq 'gpui') {
                [GpuiSmoke]::Find($proc.Id, $Title, $null)
            } else {
                [GpuiSmoke]::Find($proc.Id, $null, 'MPEI.Lite.Win.Main')
            }
            if ($remaining -ne $hwnd) { throw "$Kind did not keep its original window open." }
        }
        if ($WireSchedule) {
            [GpuiSmoke]::BringFront($hwnd, $proc.Id)
            [GpuiSmoke]::Key($hwnd, 0x30)
            [GpuiSmoke]::Key($hwnd, 0x31)
            [void](Wait-Smoke $proc { (Last-Trace $trace 'completion ') -eq 'completion all true "01"' } 'The replayed group was not found.')
            [GpuiSmoke]::Key($hwnd, 0x0D)
            [void](Wait-Smoke $proc { (Last-Trace $trace 'public-week ') -eq 'public-week 701 2026-10-05 ready' } 'The current week did not load.')
            [GpuiSmoke]::Key($hwnd, 0x22)
            [void](Wait-Smoke $proc { (Last-Trace $trace 'public-week ') -eq 'public-week 701 2026-10-12 ready' } 'The next week did not load.')
            [GpuiSmoke]::Key($hwnd, 0x28)
            [GpuiSmoke]::Key($hwnd, 0x0D)
            [void](Wait-Smoke $proc {
                $state = Last-Trace $trace 'state '
                $state -like 'state schedule 2026-10-12 1:11:10 *' -and $state -notlike '* closed'
            } 'The next week did not have an open lesson from the replay.')
        } elseif (!$CompareSchedule -and $Kind -eq 'gpui' -and $Trial -eq 1 -and $Schedule) {
            [GpuiSmoke]::BringFront($hwnd, $proc.Id)
            [void](Wait-Smoke $proc { (Last-Trace $trace 'search ') -like 'search schedule open all idle *' } 'The synthetic Schedule did not start in search.')
            [GpuiSmoke]::Key($hwnd, 0x30) # 0
            [GpuiSmoke]::Key($hwnd, 0x31) # 1
            [void](Wait-Smoke $proc { (Last-Trace $trace 'search ') -like 'search schedule open all ready "01"*' } 'The search editor did not find the fixture group.')
            [GpuiSmoke]::Key($hwnd, 0x0D) # Return opens the group timetable
            [void](Wait-Smoke $proc { (Last-Trace $trace 'state ') -eq 'state schedule 2026-10-05 none closed' } 'Return did not open the fixture group.')
            [GpuiSmoke]::Key($hwnd, 0x22) # Page Down
            [void](Wait-Smoke $proc { (Last-Trace $trace 'state ') -eq 'state schedule 2026-10-12 none closed' } 'Page Down did not advance the timetable.')
            [GpuiSmoke]::Key($hwnd, 0x24) # Home
            [void](Wait-Smoke $proc { (Last-Trace $trace 'state ') -eq 'state schedule 2026-10-05 none closed' } 'Home did not restore the synthetic current week.')
            [GpuiSmoke]::Key($hwnd, 0x28) # Down selects the first populated slot
            [void](Wait-Smoke $proc { (Last-Trace $trace 'state ') -eq 'state schedule 2026-10-05 1:09:05 closed' } 'Down did not select the first populated slot.')
            [GpuiSmoke]::Key($hwnd, 0x0D) # Return opens its details
            [void](Wait-Smoke $proc { (Last-Trace $trace 'state ') -like 'state schedule 2026-10-05 1:09:05 *' -and (Last-Trace $trace 'state ') -notlike '* closed' } 'Enter did not open the selected lesson.')
            [GpuiSmoke]::ControlKey($hwnd, 0x32, $false)
            [void](Wait-Smoke $proc { (Last-Trace $trace 'state ') -like 'state bars 2026-10-05 1:09:05 *' } 'Ctrl+2 did not switch service.')
            [GpuiSmoke]::ControlKey($hwnd, 0x31, $false)
            [void](Wait-Smoke $proc { (Last-Trace $trace 'state ') -like 'state schedule 2026-10-05 1:09:05 *' -and (Last-Trace $trace 'state ') -notlike '* closed' } 'Ctrl+1 did not restore the lesson.')
        } elseif (!$CompareSchedule -and $Kind -eq 'gpui' -and $Trial -eq 1) {
            [GpuiSmoke]::Place($hwnd, 0, 0)
            [GpuiSmoke]::BringFront($hwnd, $proc.Id)
            Save-Capture $hwnd (Join-Path $evidence 'gpui-before.png') @(0x42, 0x60, 0xB8) 0
            [GpuiSmoke]::Click($hwnd, 110, 112)
            [void](Wait-Smoke $proc { @(Read-Trace $trace) -match '^click\s+1$' } 'The real mouse click did not reach GPUI.')
            Save-Capture $hwnd (Join-Path $evidence 'gpui-clicked.png') @(0x19, 0x75, 0x57) 0
            [GpuiSmoke]::Key($hwnd, 0x4B) # K virtual key; no Shift
            [void](Wait-Smoke $proc { @(Read-Trace $trace) -cmatch '^key\s+k$' } 'The real K key did not reach GPUI; use an English keyboard layout.')
            Save-Capture $hwnd (Join-Path $evidence 'gpui-keyboard.png') @(0xAE, 0x5E, 0x19) 0
            [GpuiSmoke]::ControlKey($hwnd, 0x32, $false) # Ctrl+2
            [void](Wait-Smoke $proc { (Last-Trace $trace 'tab ') -eq 'tab bars clicks 0 keys -' } 'Ctrl+2 did not select empty BARS.')
            Save-Capture $hwnd (Join-Path $evidence 'gpui-bars.png') @(0x42, 0x60, 0xB8) 1
            [GpuiSmoke]::Click($hwnd, 110, 112)
            [void](Wait-Smoke $proc { @(Read-Trace $trace | Where-Object { $_ -eq 'click 1' }).Count -eq 2 } 'BARS counter did not change independently.')
            Save-Capture $hwnd (Join-Path $evidence 'gpui-bars-clicked.png') @(0x19, 0x75, 0x57) 1

            [GpuiSmoke]::ControlKey($hwnd, 0x09, $false) # Ctrl+Tab
            [void](Wait-Smoke $proc { (Last-Trace $trace 'tab ') -eq 'tab mail clicks 0 keys -' } 'Ctrl+Tab did not select empty Mail.')
            Save-Capture $hwnd (Join-Path $evidence 'gpui-mail.png') @(0x42, 0x60, 0xB8) 2
            [GpuiSmoke]::ControlKey($hwnd, 0x09, $false)
            [void](Wait-Smoke $proc { (Last-Trace $trace 'tab ') -eq 'tab schedule clicks 1 keys k' } 'Ctrl+Tab did not wrap to Schedule and restore its state.')
            Save-Capture $hwnd (Join-Path $evidence 'gpui-schedule-return.png') @(0xAE, 0x5E, 0x19) 0
            [GpuiSmoke]::ControlKey($hwnd, 0x09, $true) # Ctrl+Shift+Tab
            [void](Wait-Smoke $proc { (Last-Trace $trace 'tab ') -eq 'tab mail clicks 0 keys -' } 'Ctrl+Shift+Tab did not wrap to Mail.')
            Save-Capture $hwnd (Join-Path $evidence 'gpui-mail-reverse.png') @(0x42, 0x60, 0xB8) 2

            [GpuiSmoke]::ControlKey($hwnd, 0x31, $false) # Ctrl+1
            [void](Wait-Smoke $proc { (Last-Trace $trace 'tab ') -eq 'tab schedule clicks 1 keys k' } 'Ctrl+1 did not select Schedule.')
            Save-Capture $hwnd (Join-Path $evidence 'gpui-schedule-direct.png') @(0xAE, 0x5E, 0x19) 0
            [GpuiSmoke]::ControlKey($hwnd, 0x33, $false) # Ctrl+3
            [void](Wait-Smoke $proc { (Last-Trace $trace 'tab ') -eq 'tab mail clicks 0 keys -' } 'Ctrl+3 did not select Mail.')
            Save-Capture $hwnd (Join-Path $evidence 'gpui-mail-direct.png') @(0x42, 0x60, 0xB8) 2
            [GpuiSmoke]::Click($hwnd, 387, 112)
            [void](Wait-Smoke $proc { (Last-Trace $trace 'tab ') -eq 'tab bars clicks 1 keys -' } 'Mouse did not select BARS and restore its counter.')
            Save-Capture $hwnd (Join-Path $evidence 'gpui-bars-mouse.png') @(0x19, 0x75, 0x57) 1
            [GpuiSmoke]::ControlKey($hwnd, 0x31, $false)
            [void](Wait-Smoke $proc { (Last-Trace $trace 'tab ') -eq 'tab schedule clicks 1 keys k' } 'Schedule state was not retained.')
            Save-Capture $hwnd (Join-Path $evidence 'gpui-schedule-restored.png') @(0xAE, 0x5E, 0x19) 0

            [GpuiSmoke]::Place($hwnd, 760, 510)
            [void](Wait-Smoke $proc {
                $line = Last-Trace $trace 'render '
                if ($line -match '^render\s+([0-9.]+)\s+([0-9.]+)$') {
                    [double]::Parse($Matches[1], [Globalization.CultureInfo]::InvariantCulture) -ge 750 -and
                        [double]::Parse($Matches[2], [Globalization.CultureInfo]::InvariantCulture) -ge 500
                }
            } 'GPUI did not render a resized layout of at least 750 by 500.')
            $final = [GpuiSmoke]::ScreenClient($hwnd)
            $metrics['resized_client_px'] = @(($final.Right - $final.Left), ($final.Bottom - $final.Top))
            Save-Capture $hwnd (Join-Path $evidence 'gpui-after.png') @(0xAE, 0x5E, 0x19) 0 $true

            [GpuiSmoke]::Place($hwnd, 560, 360)
            [void](Wait-Smoke $proc {
                $line = Last-Trace $trace 'render '
                if ($line -match '^render\s+([0-9.]+)\s+([0-9.]+)$') {
                    $width = [double]::Parse($Matches[1], [Globalization.CultureInfo]::InvariantCulture)
                    $width -ge 540 -and $width -lt 750
                }
            } 'GPUI did not render a compact layout again.')
            Save-Capture $hwnd (Join-Path $evidence 'gpui-compact-again.png') @(0xAE, 0x5E, 0x19) 0
        }
        $metrics
    } finally {
        if (!$proc.HasExited) {
            if ($hwnd -ne [IntPtr]::Zero) {
                [void][GpuiSmoke]::PostMessage($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) # WM_CLOSE
            }
            if (!$proc.WaitForExit(5000)) { $proc.Kill(); $proc.WaitForExit() }
        }
        [IO.File]::WriteAllText("$prefix.stdout.log", $stdout.GetAwaiter().GetResult())
        [IO.File]::WriteAllText("$prefix.stderr.log", $stderr.GetAwaiter().GetResult())
        $proc.Dispose()
    }
}

try {
    if ($WireSchedule -and (!$Schedule -or $baselinePath -or $Samples -ne 1 -or
        $PortableSchedule -or $UpdateSupervisor -or $UpdateCandidate -or $CompareSchedule -or !$NoScreenshots)) {
        throw 'Use -WireSchedule with only -Schedule, -Samples 1 and -NoScreenshots.'
    }
    if ($MeasureSettledIdle -and !$CompareSchedule) {
        throw 'Use -MeasureSettledIdle only with the paired -CompareSchedule run.'
    }
    if ($CompareSchedule -and (!$Schedule -or !$baselinePath -or $Samples -lt 5 -or
        $PortableSchedule -or $UpdateSupervisor -or $UpdateCandidate)) {
        throw 'Use -CompareSchedule with -Schedule, a Win32 baseline and at least five pairs.'
    }
    if ($PortableSchedule) {
        if ($UpdateSupervisor -or $UpdateCandidate -or $BaselineExecutable) {
            throw 'The standalone rehearsal accepts only the Schedule executable.'
        }
        Invoke-PortableSchedule
        return
    }
    if ($WireCache) {
        Invoke-WireCache
        return
    }
    if ($ReleaseReplay) {
        Invoke-ReleaseUpdateReplay
        return
    }
    if ($UpdateSupervisor -or $UpdateCandidate) {
        if (!$UpdateSupervisor -or !$UpdateCandidate) { throw 'Supply both rehearsal executables.' }
        Invoke-ScheduleUpdateRehearsal
        return
    }
    $os = Get-CimInstance -ClassName Win32_OperatingSystem
    $video = @(Get-CimInstance -ClassName Win32_VideoController | Select-Object Name, DriverVersion, VideoProcessor)
    $info = [ordered]@{
        platform = [ordered]@{
            os = $os.Caption
            version = $os.Version
            build = $os.BuildNumber
            os_architecture = $os.OSArchitecture
            server = ($os.ProductType -ne 1)
            runner_image = $env:ImageOS
            runner_image_version = $env:ImageVersion
            video_adapters_reported_by_wmi = $video
        }
        caveat = 'Windows Server runner results do not establish Windows 10 desktop compatibility or laptop performance. The adapter list does not prove which GPU/backend GPUI selected.'
        sampling = 'Sequential launches with normal OS caching and empty isolated app data; first launch may be colder. Visible window is shared across executables; the render trace is GPUI-only. Memory counters are process-only, not GPU memory.'
        gpui_release_exe_bytes = (Get-Item -LiteralPath $gpuiPath).Length
        baseline_release_exe_bytes = if ($baselinePath) { (Get-Item -LiteralPath $baselinePath).Length } else { $null }
        gpui = @()
        baseline = @()
    }
    if ($CompareSchedule) {
        $info['comparison'] = 'schedule-first-run-paired'
        $info['gpui_sha256'] = (Get-FileHash -LiteralPath $gpuiPath -Algorithm SHA256).Hash
        $info['baseline_sha256'] = (Get-FileHash -LiteralPath $baselinePath -Algorithm SHA256).Hash
        $info['launch_order'] = @()
        if ($MeasureSettledIdle) { $info['logical_processors'] = [Environment]::ProcessorCount }
    }
    $metricsPath = Join-Path $evidence 'windows-metrics.json'
    for ($i = 1; $i -le $Samples; $i++) {
        if ($CompareSchedule -and $i % 2 -eq 0) {
            $info.baseline += Measure-Launch $baselinePath baseline $i
            $info.gpui += Measure-Launch $gpuiPath gpui $i
            $info.launch_order += 'baseline-first'
        } else {
            $info.gpui += Measure-Launch $gpuiPath gpui $i
            if ($baselinePath) { $info.baseline += Measure-Launch $baselinePath baseline $i }
            if ($CompareSchedule) { $info.launch_order += 'gpui-first' }
        }
        $info | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $metricsPath -Encoding UTF8
    }
    Get-Content -LiteralPath $metricsPath -Raw
} finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force
}

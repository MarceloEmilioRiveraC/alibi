# Opens a program and drives its window with posted messages, so the real mouse and keyboard
# are never touched. Steps, separated by ";":
#   wait 3 | cpu 3 (measures that many seconds) | shot C:\a.png | film 1 C:\frame- (a second of pictures) | down 200 300 | up 200 300 | text hello | key enter | click 200 300 (points, inside the window) | rclick 200 300 | drag 200 300 400 300 | chord ctrl+shift+k
# Run with Windows PowerShell 5.1.
param([string]$Exe, [string]$Arguments = '', [string]$Steps, [switch]$Attach)
Add-Type -ReferencedAssemblies System.Drawing @'
using System; using System.Drawing; using System.Runtime.InteropServices;
public static class Win {
  [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int how);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  struct R { public int L, T, Rt, B; }
  public static int Left(IntPtr h) { R r; GetWindowRect(h, out r); return r.L; }
  public static void Save(IntPtr h, string p) {
    R r; GetWindowRect(h, out r);
    using (var b = new Bitmap(r.Rt - r.L, r.B - r.T)) {
      using (var g = Graphics.FromImage(b)) { var dc = g.GetHdc(); PrintWindow(h, dc, 2); g.ReleaseHdc(dc); }
      b.Save(p);
    }
  }
  // As many pictures as it can take, kept in memory and saved after, named by their millisecond.
  public static void Film(IntPtr h, double seconds, string prefix) {
    var seen = new System.Collections.Generic.List<Tuple<long, Bitmap>>(); var t = System.Diagnostics.Stopwatch.StartNew();
    while (t.Elapsed.TotalSeconds < seconds) {
      R r; GetWindowRect(h, out r); var b = new Bitmap(r.Rt - r.L, r.B - r.T, System.Drawing.Imaging.PixelFormat.Format24bppRgb);
      using (var g = Graphics.FromImage(b)) { var dc = g.GetHdc(); PrintWindow(h, dc, 2); g.ReleaseHdc(dc); }
      seen.Add(Tuple.Create(t.ElapsedMilliseconds, b));
    }
    foreach (var f in seen) { f.Item2.Save(prefix + f.Item1.ToString("00000") + ".png"); f.Item2.Dispose(); }
  }
  public static void Press(IntPtr h, int x, int y, bool down) {
    double s = GetDpiForWindow(h) / 96.0; var at = (IntPtr)(((int)(y * s) << 16) | (int)(x * s));
    PostMessage(h, 0x200, IntPtr.Zero, at); PostMessage(h, down ? 0x201u : 0x202u, (IntPtr)(down ? 1 : 0), at);
  }
  public static void Key(IntPtr h, int vk) {
    PostMessage(h, 0x100, (IntPtr)vk, (IntPtr)1); PostMessage(h, 0x101, (IntPtr)vk, (IntPtr)0xC0000001);
  }
  public static void Hold(IntPtr h, int vk, int times) {
    for (int i = 0; i < times; i++) { PostMessage(h, 0x100, (IntPtr)vk, (IntPtr)(i == 0 ? 1 : 0x40000001)); System.Threading.Thread.Sleep(100); }
    PostMessage(h, 0x101, (IntPtr)vk, (IntPtr)0xC0000001);
  }
  public static void Char(IntPtr h, char c) { PostMessage(h, 0x102, (IntPtr)c, (IntPtr)1); }
  [DllImport("user32.dll")] static extern bool AttachThreadInput(uint a, uint b, bool on);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, IntPtr p);
  [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
  [DllImport("user32.dll")] static extern bool GetKeyboardState(byte[] s);
  [DllImport("user32.dll")] static extern bool SetKeyboardState(byte[] s);
  // Only the program sees the keys that are held: the real keyboard stays as it is.
  public static void Chord(IntPtr h, int vk, int[] held) {
    uint me = GetCurrentThreadId(), it = GetWindowThreadProcessId(h, IntPtr.Zero);
    AttachThreadInput(me, it, true);
    var old = new byte[256]; GetKeyboardState(old); var s = (byte[])old.Clone();
    foreach (var m in held) s[m] = 0x80;
    SetKeyboardState(s); Key(h, vk); System.Threading.Thread.Sleep(350);
    SetKeyboardState(old); AttachThreadInput(me, it, false);
  }
  public static void Mouse(IntPtr h, uint what, int x, int y, int held) {
    double s = GetDpiForWindow(h) / 96.0; PostMessage(h, what, (IntPtr)held, (IntPtr)(((int)(y * s) << 16) | (int)(x * s)));
  }
  public static void Click(IntPtr h, int x, int y) {
    double s = GetDpiForWindow(h) / 96.0; var at = (IntPtr)(((int)(y * s) << 16) | (int)(x * s));
    PostMessage(h, 0x200, IntPtr.Zero, at); PostMessage(h, 0x201, (IntPtr)1, at); PostMessage(h, 0x202, IntPtr.Zero, at);
  }
}
'@
[void][Win]::SetProcessDPIAware()
$keys = @{ enter = 13; esc = 27; up = 38; down = 40; left = 37; right = 39; tab = 9; back = 8; f1 = 112; f6 = 117 }
$start = @{ FilePath = $Exe; WorkingDirectory = (Split-Path $PSScriptRoot); PassThru = $true }
if ($Arguments) { $start.ArgumentList = $Arguments }
$p = Start-Process @start
try {
  for ($i = 0; $i -lt 40 -and $p.MainWindowHandle -eq 0; $i++) { Start-Sleep -Milliseconds 250; $p.Refresh() }
  $h = $p.MainWindowHandle
  if ([Win]::Left($h) -gt -4000) { 'the window opened on the screen: stopping'; return }
  foreach ($step in $Steps -split ';') {
    $verb, $rest = $step.Trim() -split ' ', 2
    # Something minimised it: bring it back without giving it the keyboard.
    if ([Win]::IsIconic($h)) { [void][Win]::ShowWindow($h, 4); Start-Sleep -Milliseconds 400 }
    switch ($verb) {
      'cpu' {
        $p.Refresh(); $a = $p.TotalProcessorTime.TotalMilliseconds; Start-Sleep $rest
        $p.Refresh(); 'cpu of one core {0:n1}%' -f (($p.TotalProcessorTime.TotalMilliseconds - $a) / (10 * $rest))
      }
      'wait' { Start-Sleep -Milliseconds ([double]$rest * 1000) }
      'shot' { [Win]::Save($h, $rest) }
      'film' { $long, $prefix = $rest -split ' ', 2; [Win]::Film($h, [double]$long, $prefix) }
      { $_ -in 'down', 'up' } { $x, $y = $rest -split ' '; [Win]::Press($h, [int]$x, [int]$y, $verb -eq 'down') }
      # What a screen reader finds: "names" tells what can be pressed, "names all" prints it.
      'names' {
        Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
        $root = [Windows.Automation.AutomationElement]::FromHandle($h); $every = [Windows.Automation.Condition]::TrueCondition
        [void]$root.FindAll('Descendants', $every); Start-Sleep -Milliseconds 1500
        $found = $root.FindAll('Descendants', $every) | ForEach-Object { $_.Current }
        $press = $found | Where-Object { $_.ControlType.ProgrammaticName -match 'Button|Tab|List|CheckBox' }
        '{0} things, {1} can be pressed, {2} of those without a name' -f @($found).Count, @($press).Count, @($press | Where-Object { -not $_.Name }).Count
        if ($rest) { $found | ForEach-Object { '  {0}: {1}' -f ($_.ControlType.ProgrammaticName -replace 'ControlType.'), $_.Name } }
      }
      # Real keys where there is one without Shift, so that a shortcut in the way is seen.
      'text' { foreach ($c in $rest.ToCharArray()) { if ($c -cmatch '[a-z0-9 ]') { [Win]::Key($h, [int][char]([string]$c).ToUpper()[0]) } else { [Win]::Char($h, $c) } } }
      'key' { if ($keys[$rest]) { [Win]::Key($h, $keys[$rest]) } else { [Win]::Key($h, [int][char]$rest.ToUpper()[0]) } }
      'hold' { [Win]::Hold($h, [int][char]$rest.ToUpper()[0], 20) }
      'rclick' { $x, $y = $rest -split ' '; foreach ($m in 0x200, 0x204, 0x205) { [Win]::Mouse($h, $m, [int]$x, [int]$y, 0) } }
      'drag' {
        $a, $b, $x, $y = [int[]]($rest -split ' '); [Win]::Mouse($h, 0x200, $a, $b, 0); [Win]::Mouse($h, 0x201, $a, $b, 1)
        foreach ($i in 1..8) { Start-Sleep -Milliseconds 60; [Win]::Mouse($h, 0x200, [int]($a + ($x - $a) * $i / 8), [int]($b + ($y - $b) * $i / 8), 1) }
        [Win]::Mouse($h, 0x202, $x, $y, 0)
      }
      'chord' {
        $parts = $rest -split '\+'; $held = @(); if ($parts -contains 'ctrl') { $held += 17, 162 }; if ($parts -contains 'shift') { $held += 16, 160 }
        $last = $parts[-1]; $vk = if ($keys[$last]) { $keys[$last] } else { [int][char]$last.ToUpper()[0] }; [Win]::Chord($h, $vk, [int[]]$held)
      }
      'click' { $x, $y = $rest -split ' '; [Win]::Click($h, [int]$x, [int]$y) }
    }
    if ($p.HasExited) { "the program ended with code $($p.ExitCode)"; break }
  }
  $p.Refresh(); if (-not $p.HasExited) { 'memory {0:n0} MB' -f ($p.PrivateMemorySize64 / 1MB) }
} finally {
  if (-not $p.HasExited) { [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(4000)) { 'had to be killed'; $p.Kill() } }
}

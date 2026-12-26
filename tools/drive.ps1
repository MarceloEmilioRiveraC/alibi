# Opens a program and drives its window with posted messages, so the real mouse and keyboard
# are never touched. Steps, separated by ";":
#   wait 3 | cpu 3 (measures that many seconds) | shot C:\a.png | film 1 C:\frame- (a second of pictures) | down 200 300 | up 200 300 | text hello | key enter | click 200 300 (points, inside the window)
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
  public static void Char(IntPtr h, char c) { PostMessage(h, 0x102, (IntPtr)c, (IntPtr)1); }
  public static void Click(IntPtr h, int x, int y) {
    double s = GetDpiForWindow(h) / 96.0; var at = (IntPtr)(((int)(y * s) << 16) | (int)(x * s));
    PostMessage(h, 0x200, IntPtr.Zero, at); PostMessage(h, 0x201, (IntPtr)1, at); PostMessage(h, 0x202, IntPtr.Zero, at);
  }
}
'@
[void][Win]::SetProcessDPIAware()
$keys = @{ enter = 13; esc = 27; up = 38; down = 40; left = 37; right = 39; tab = 9; back = 8 }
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
      'text' { foreach ($c in $rest.ToCharArray()) { [Win]::Char($h, $c) } }
      'key' { if ($keys[$rest]) { [Win]::Key($h, $keys[$rest]) } else { [Win]::Key($h, [int][char]$rest.ToUpper()[0]) } }
      'click' { $x, $y = $rest -split ' '; [Win]::Click($h, [int]$x, [int]$y) }
    }
    if ($p.HasExited) { "the program ended with code $($p.ExitCode)"; break }
  }
  $p.Refresh(); if (-not $p.HasExited) { 'memory {0:n0} MB' -f ($p.PrivateMemorySize64 / 1MB) }
} finally {
  if (-not $p.HasExited) { [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(4000)) { 'had to be killed'; $p.Kill() } }
}

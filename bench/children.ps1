# Liste les fenêtres enfants (classe, rectangle, visibilité, styles) de la
# fenêtre principale d'un processus. Sert à déboguer l'affichage de la page.
param([Parameter(Mandatory)] [int] $ProcessId)

Add-Type @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class VelaTree {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    public delegate bool Proc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr p, Proc f, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetParent(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetLong(IntPtr h, int i);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    public static List<string> Dump(IntPtr root) {
        var lines = new List<string>();
        Action<IntPtr> add = h => {
            var sb = new StringBuilder(256); GetClassName(h, sb, 256);
            RECT r; GetWindowRect(h, out r); uint pid; GetWindowThreadProcessId(h, out pid);
            lines.Add(String.Format("{0,-10} parent={1,-10} pid={2,-6} vis={3,-5} {4}x{5} @{6},{7} style={8:X8} ex={9:X8} {10}",
                h, GetParent(h), pid, IsWindowVisible(h), r.R - r.L, r.B - r.T, r.L, r.T,
                GetLong(h, -16).ToInt64() & 0xFFFFFFFF, GetLong(h, -20).ToInt64() & 0xFFFFFFFF, sb));
        };
        add(root);
        EnumChildWindows(root, (h, l) => { add(h); return true; }, IntPtr.Zero);
        return lines;
    }
}
'@
[void][VelaTree]::SetProcessDPIAware()
$proc = Get-Process -Id $ProcessId
[VelaTree]::Dump($proc.MainWindowHandle)

<#
.SYNOPSIS
Roda um programa em uma área de trabalho separada do Windows, sem nada aparecer na tela.
A entrada e a saída passam direto, então o driver do GPUI funciona:
  'screenshot foto.png' | powershell -File infra\dev\headless.ps1 target\debug\salve.exe
#>
param(
    [Parameter(Mandatory)][string]$Program,
    [string]$Arguments = ''
)
$ErrorActionPreference = 'Stop'
$env:GPUI_KIT_DRIVER = 'stdin'

Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

public static class Headless
{
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct Startup
    {
        public int Size; public string Reserved, Desktop, Title;
        public int X, Y, Width, Height, Columns, Rows, Fill, Flags;
        public short Show, Reserved2Size;
        public IntPtr Reserved2, Input, Output, Error;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Started { public IntPtr Process, Thread; public int ProcessId, ThreadId; }

    [DllImport("user32", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr CreateDesktopW(string name, IntPtr device, IntPtr mode, int flags, uint access, IntPtr security);
    [DllImport("user32")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcessW(string program, StringBuilder command, IntPtr a, IntPtr b, bool inherit,
        int flags, IntPtr environment, string directory, ref Startup startup, out Started started);
    [DllImport("kernel32")] static extern IntPtr GetStdHandle(int which);
    [DllImport("kernel32")] static extern bool SetHandleInformation(IntPtr handle, int mask, int flags);
    [DllImport("kernel32")] static extern int WaitForSingleObject(IntPtr handle, int timeout);
    [DllImport("kernel32")] static extern bool GetExitCodeProcess(IntPtr process, out int code);

    public static int Run(string program, string arguments, string directory)
    {
        string name = "salve-" + Guid.NewGuid().ToString("N");
        IntPtr desktop = CreateDesktopW(name, IntPtr.Zero, IntPtr.Zero, 0, 0x10000000, IntPtr.Zero);
        if (desktop == IntPtr.Zero) throw new Win32Exception();
        try
        {
            var startup = new Startup { Desktop = "WinSta0\\" + name, Flags = 0x100 };
            startup.Size = Marshal.SizeOf(startup);
            startup.Input = GetStdHandle(-10); startup.Output = GetStdHandle(-11); startup.Error = GetStdHandle(-12);
            foreach (var handle in new[] { startup.Input, startup.Output, startup.Error }) SetHandleInformation(handle, 1, 1);
            Started started;
            var command = new StringBuilder("\"" + program + "\" " + arguments);
            if (!CreateProcessW(program, command, IntPtr.Zero, IntPtr.Zero, true, 0, IntPtr.Zero, directory, ref startup, out started))
                throw new Win32Exception();
            WaitForSingleObject(started.Process, -1);
            int code;
            GetExitCodeProcess(started.Process, out code);
            return code;
        }
        finally { CloseDesktop(desktop); }
    }
}
'@
exit [Headless]::Run((Resolve-Path -LiteralPath $Program).Path, $Arguments, (Get-Location).Path)

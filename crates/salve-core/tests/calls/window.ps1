# A 720p synthetic source. A nearly transparent, click-through window keeps drawing
# without taking focus. Windows may suspend capture for windows entirely off screen.
param([string]$Title = 'salve-rtc-window', [int]$OwnerId = 0)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing -TypeDefinition @'
using System;
using System.Drawing;
using System.Windows.Forms;

public sealed class TestSource : Form
{
    private readonly Timer clock = new Timer { Interval = 50 };
    private int frame;
    protected override CreateParams CreateParams {
        get {
            var cp = base.CreateParams;
            cp.ExStyle |= 0x08000000 | 0x00000020; // WS_EX_NOACTIVATE | WS_EX_TRANSPARENT
            return cp;
        }
    }
    protected override bool ShowWithoutActivation { get { return true; } }
    public TestSource(string title)
    {
        Text = title;
        DoubleBuffered = true;
        ShowInTaskbar = false;
        FormBorderStyle = FormBorderStyle.None;
        StartPosition = FormStartPosition.Manual;
        ClientSize = new Size(1280,720);
        var bounds = SystemInformation.VirtualScreen;
        Opacity = 0.005;
        Location = new Point(bounds.Left, bounds.Top);
        clock.Tick += (sender, args) => { ++frame; Invalidate(); };
        clock.Start();
    }
    protected override void OnPaint(PaintEventArgs args)
    {
        var canvas = args.Graphics;
        canvas.Clear(Color.Magenta);
        canvas.FillRectangle(frame % 16 < 8 ? Brushes.Cyan : Brushes.Lime, 824, 223, 272, 274);
        canvas.DrawString(frame.ToString(), Font, Brushes.Black, 32, 32);
    }
    protected override void Dispose(bool disposing)
    {
        if (disposing) clock.Dispose();
        base.Dispose(disposing);
    }
}
'@
# An abrupt exit of the test runner must not leave a transparent window behind.
$form = [TestSource]::new($Title)
try {
    if ($OwnerId) {
        try { $owner = [Diagnostics.Process]::GetProcessById($OwnerId) }
        catch [ArgumentException] { return }
        $watch = [System.Windows.Forms.Timer]::new()
        $watch.Interval = 1000
        $watch.add_Tick({ if ($owner.HasExited) { $form.Close() } })
        $watch.Start()
    }
    [System.Windows.Forms.Application]::Run($form)
} finally {
    if ($watch) { $watch.Dispose() }
    if ($owner) { $owner.Dispose() }
    $form.Dispose()
}

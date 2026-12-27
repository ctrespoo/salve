# Janela de teste para transmitir: fundo magenta e um contador que muda. Fica fora da tela, sem
# botão na barra e sem tomar o foco; a captura a pega do mesmo jeito. A área de trabalho escondida do
# `infra/dev/headless.ps1` não serve: a captura de tela do Windows não funciona nela.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -ReferencedAssemblies System.Windows.Forms, System.Drawing -TypeDefinition @'
public class OffscreenForm : System.Windows.Forms.Form
{
    protected override bool ShowWithoutActivation { get { return true; } }
}
'@
$form = New-Object OffscreenForm
$form.Text = 'salve-rtc-window'
$form.ShowInTaskbar = $false
$form.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
$form.Location = New-Object System.Drawing.Point(-4000, -4000)
$form.ClientSize = New-Object System.Drawing.Size(640, 360)
$form.BackColor = [System.Drawing.Color]::Magenta
$label = New-Object System.Windows.Forms.Label
$label.Location = New-Object System.Drawing.Point(10, 10)
$label.AutoSize = $true
$form.Controls.Add($label)
$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = 50
$timer.Add_Tick({ $label.Text = [string][DateTime]::Now.Ticks })
$timer.Start()
[System.Windows.Forms.Application]::Run($form)

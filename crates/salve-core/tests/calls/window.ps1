# Janela de teste para transmitir: fundo magenta e um contador que muda.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$form = New-Object System.Windows.Forms.Form
$form.Text = 'salve-rtc-window'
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
[void]$form.ShowDialog()

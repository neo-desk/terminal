# Throwaway: drives NeoTerm on GitHub's Windows machine.
$ErrorActionPreference = 'Stop'
$neo = "$env:RUNNER_TEMP\neo\bin\neo.exe"
$state = Join-Path $env:APPDATA 'Neo\updates'
$warning = Join-Path $state 'neo-terminal.warning'
$waiting = Join-Path $state 'neo-terminal.waiting'
$shots = Join-Path $env:RUNNER_TEMP 'shots'
New-Item -ItemType Directory -Force $shots | Out-Null
New-Item -ItemType Directory -Force .\wintest-shots | Out-Null
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
function Shot($name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $bmp.Save((Join-Path $shots "$name.png"))
}
$fails = 0
function Check($what, $ok) {
  if ($ok) { Write-Host "PASS $what" } else { Write-Host "FAIL $what"; $script:fails++ }
}
function Says { if (Test-Path $warning) { (Get-Content $warning -Raw).Trim() } else { $null } }
function Terms { @(Get-Process neo-terminal -ErrorAction SilentlyContinue) }
function TypeIn($text) { & $neo run terminal.type "$text`r" }
function Tree {
  $all = @(Get-CimInstance Win32_Process)
  $ids = @((Terms).Id)
  $grew = $true
  while ($grew) { $grew = $false; foreach ($p in $all) { if ($ids -contains $p.ParentProcessId -and -not ($ids -contains $p.ProcessId)) { $ids += $p.ProcessId; $grew = $true } } }
  $all | Where-Object { $ids -contains $_.ProcessId } | Format-Table ProcessId, ParentProcessId, Name, CreationDate -AutoSize | Out-String | Write-Host
}

Start-Process .\target\debug\neo-terminal.exe
Start-Sleep 25
$first = Terms
Check "NeoTerm is running" ($first.Count -eq 1)
Tree
Shot '1-at-prompt'
Check "at the prompt it warns of a restart: $(Says)" ((Says) -like 'On Windows, NeoTerm*')

TypeIn 'ping -n 45 127.0.0.1'
Start-Sleep 6
Tree
Shot '2-ping-running'
Check "with ping running it no longer warns, since it waits instead" ($null -eq (Says))
& $neo run terminal.updates.restart
Start-Sleep 3
$why = if (Test-Path $waiting) { (Get-Content $waiting -Raw).Trim() } else { $null }
Check "a restart asked for waits: '$why'" ($why -eq 'the command running in the terminal finishes')
Check "and NeoTerm is still the same process" ((Terms).Id -contains $first[0].Id)

Start-Sleep 50
Tree
Shot '3-after-ping'
Check "once ping ended, it did not restart by itself" ((Terms).Id -contains $first[0].Id)
Check "it no longer waits" (-not (Test-Path $waiting))
Check "and warns again, for a press to restart: $(Says)" ((Says) -like 'On Windows, NeoTerm*')
& $neo run terminal.updates.restart
Start-Sleep 20
$second = Terms
Check "NeoToolbox's restart, after its own warning, restarts it at once" ($second.Count -ge 1 -and -not ($second.Id -contains $first[0].Id))
Shot '3b-restarted'

TypeIn 'notepad'
Start-Sleep 8
Tree
Check "the restarted NeoTerm listens for neo, so notepad was typed into it" (@(Get-Process notepad -ErrorAction SilentlyContinue).Count -ge 1)
Check "a window program it opened does not hold a restart, so it warns: $(Says)" ((Says) -like 'On Windows, NeoTerm*')
Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force

TypeIn 'cmd /c ping -n 20 127.0.0.1'
Start-Sleep 6
Tree
Check "a program started through cmd is seen" ($null -eq (Says))
Start-Sleep 20
Check "and when it ends the warning is back" ((Says) -like 'On Windows, NeoTerm*')

TypeIn 'Start-Sleep 30'
Start-Sleep 6
Shot '4-start-sleep'
Check "PowerShell's own Start-Sleep can't be seen, so it warns (known limit): $(Says)" ((Says) -like 'On Windows, NeoTerm*')

Terms | Stop-Process -Force
# Pictures go on a branch of their own, since artifacts can't be fetched from where they are read.
Copy-Item $shots\*.png .\wintest-shots\ -ErrorAction SilentlyContinue
if ($fails -gt 0) { throw "$fails checks failed" }

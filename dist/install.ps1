# installs SkySight as a skill. Works on any Windows machine that has Microsoft Edge or Chrome.
#   powershell -ExecutionPolicy Bypass -File install.ps1 [-SkillsDir "C:\Users\you\.hermes\skills\productivity"]
# Copies skysight.exe next to a rendered SKILL.md (the template with this machine's path filled in).
param([string]$SkillsDir = (Join-Path $env:USERPROFILE '.hermes\skills\productivity'), [string]$PathDir = (Join-Path $env:USERPROFILE '.hermes\bin'))
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$dest = Join-Path $SkillsDir 'skysight'
$bin = Join-Path $dest 'bin'
New-Item -ItemType Directory -Force $bin | Out-Null
Copy-Item (Join-Path $here 'skysight.exe') (Join-Path $bin 'skysight.exe') -Force
$exe = (Join-Path $bin 'skysight.exe').Replace('\', '/')
(Get-Content (Join-Path $here 'SKILL.template.md') -Raw).Replace('{{SKYSIGHT_EXE}}', $exe) | Set-Content (Join-Path $dest 'SKILL.md') -Encoding UTF8
# Also put it on PATH so the bare command `skysight` works: copy next to hermes.exe when that folder is on PATH.
$onPath = ($env:PATH -split ';' | ForEach-Object { $_.TrimEnd('\') })
if ((Test-Path $PathDir) -and ($onPath -contains $PathDir.TrimEnd('\'))) {
    Copy-Item (Join-Path $here 'skysight.exe') (Join-Path $PathDir 'skysight.exe') -Force
    Write-Host "Also copied to $PathDir (on PATH): you can type  skysight"
} else {
    Write-Host "Note: $PathDir is not on PATH, so use the full path above, or add a folder with skysight.exe to PATH."
}
Write-Host "Installed to $dest"
Write-Host "Try:  $exe open <folder-with-an-index.html>"

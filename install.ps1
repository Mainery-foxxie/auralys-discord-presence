$ErrorActionPreference = 'Stop'
$packageRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$sourceExe = Join-Path $packageRoot 'auralys-discord-presence.exe'
if (-not (Test-Path -LiteralPath $sourceExe -PathType Leaf)) { throw 'Extract the release archive before installing.' }
$installDir = Join-Path $env:LOCALAPPDATA 'AuralysDiscordPresence'
$targetExe = Join-Path $installDir 'auralys-discord-presence.exe'
$oldPython = Join-Path $installDir 'presence.py'
$existing = @(Get-CimInstance Win32_Process | Where-Object {
    $_.ExecutablePath -eq $targetExe -or
    ($_.Name -in @('python.exe','pythonw.exe') -and $_.CommandLine -and $_.CommandLine.Contains($oldPython))
})
if ($existing.Count -gt 0) {
    & $sourceExe --stop
    foreach ($item in $existing) {
        $process = Get-Process -Id $item.ProcessId -ErrorAction SilentlyContinue
        if ($process -and -not $process.WaitForExit(15000)) { throw 'The previous helper did not stop.' }
    }
}
New-Item -ItemType Directory -Path $installDir -Force | Out-Null
if ([IO.Path]::GetFullPath($sourceExe) -ne [IO.Path]::GetFullPath($targetExe)) { Copy-Item -LiteralPath $sourceExe -Destination $targetExe -Force }
$programs = [Environment]::GetFolderPath('Programs')
$startup = [Environment]::GetFolderPath('Startup')
$specs = @(
    @{ Path = (Join-Path $programs 'Auralys Discord Presence.lnk'); Arguments = '' },
    @{ Path = (Join-Path $programs 'Stop Auralys Discord Presence.lnk'); Arguments = '--stop' },
    @{ Path = (Join-Path $startup 'Auralys Discord Presence.lnk'); Arguments = '' }
)
$links = New-Object -ComObject WScript.Shell
foreach ($spec in $specs) {
    $shortcut = $links.CreateShortcut($spec.Path)
    $shortcut.TargetPath = $targetExe
    $shortcut.Arguments = $spec.Arguments
    $shortcut.WorkingDirectory = $installDir
    $shortcut.Description = 'Show the current Auralys song in Discord'
    $shortcut.Save()
}
Start-Process -FilePath $targetExe -WorkingDirectory $installDir
Write-Output ('Installed: ' + $targetExe)

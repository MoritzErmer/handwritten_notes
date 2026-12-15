# Rnote updater for Windows.
#
# Looks up the newest GitHub release of this fork, and when it is newer than the
# installed build, downloads the installer and runs it silently. Downloading with
# PowerShell does not mark the file as "from the internet", so no SmartScreen
# warning appears. The installer is started only after Rnote has been closed, so
# unsaved documents are never lost.
#
# Usage:
#   rnote-update.ps1         manual check (shows "up to date" message too)
#   rnote-update.ps1 -Auto   check started by Rnote, silent unless an update exists

param(
    [switch]$Auto
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$Repo = 'MoritzErmer/handwritten_notes'
$AssetName = 'Rnote-Setup.exe'
$Title = 'Rnote Update'

Add-Type -AssemblyName System.Windows.Forms
[System.Windows.Forms.Application]::EnableVisualStyles()
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

function Show-Message([string]$Text, [string]$Buttons = 'OK', [string]$Icon = 'Information') {
    return [System.Windows.Forms.MessageBox]::Show($Text, $Title, $Buttons, $Icon)
}

# Only one updater at a time.
$mutex = New-Object System.Threading.Mutex($false, 'Local\RnoteUpdater')
if (-not $mutex.WaitOne(0)) { exit 0 }

try {
    $installDir = Split-Path -Parent $PSScriptRoot
    $exePath = Join-Path $PSScriptRoot 'rnote.exe'
    $buildFile = Join-Path $installDir 'build-info.txt'

    $installed = 0
    if (Test-Path $buildFile) {
        [int]::TryParse((Get-Content $buildFile -Raw).Trim(), [ref]$installed) | Out-Null
    }

    try {
        $release = Invoke-RestMethod -UseBasicParsing `
            -Uri "https://api.github.com/repos/$Repo/releases/latest" `
            -Headers @{ 'User-Agent' = 'rnote-updater'; 'Accept' = 'application/vnd.github+json' }
    } catch {
        if (-not $Auto) {
            Show-Message "Die Update-Suche ist fehlgeschlagen:`n$($_.Exception.Message)" 'OK' 'Warning' | Out-Null
        }
        exit 1
    }

    $latest = 0
    if ($release.tag_name -match '(\d+)$') { $latest = [int]$Matches[1] }
    $asset = $release.assets | Where-Object { $_.name -eq $AssetName } | Select-Object -First 1

    if ($latest -le $installed -or -not $asset) {
        if (-not $Auto) {
            Show-Message "Rnote ist aktuell (Build $installed)." | Out-Null
        }
        exit 0
    }

    $notes = "$($release.body)".Trim()
    if ($notes.Length -gt 600) { $notes = $notes.Substring(0, 600) + ' ...' }
    $question = "Eine neue Rnote-Version ist da: Build $latest (installiert: Build $installed).`n`n"
    if ($notes) { $question += "$notes`n`n" }
    $question += 'Jetzt herunterladen und installieren?'
    if ((Show-Message $question 'YesNo' 'Question') -ne 'Yes') { exit 0 }

    $setup = Join-Path $env:TEMP "Rnote-Setup-$latest.exe"
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $asset.browser_download_url -OutFile $setup `
            -Headers @{ 'User-Agent' = 'rnote-updater' }
    } catch {
        Show-Message "Der Download ist fehlgeschlagen:`n$($_.Exception.Message)" 'OK' 'Error' | Out-Null
        exit 1
    }

    # GitHub publishes a SHA-256 digest for release assets, check it when present.
    if ("$($asset.digest)" -match '^sha256:([0-9a-fA-F]{64})$') {
        $expected = $Matches[1]
        $actual = (Get-FileHash -Algorithm SHA256 $setup).Hash
        if ($actual -ne $expected) {
            Remove-Item $setup -Force -ErrorAction SilentlyContinue
            Show-Message 'Die heruntergeladene Datei ist beschädigt. Bitte später erneut versuchen.' 'OK' 'Error' | Out-Null
            exit 1
        }
    }

    # Wait until every Rnote window of this installation is closed.
    $running = @(Get-Process -Name 'rnote' -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and ($_.Path -ieq $exePath) })
    if ($running.Count -gt 0) {
        Show-Message ("Das Update ist heruntergeladen.`n`n" +
            'Speichere deine Notizen und schließe Rnote. Das Update wird danach automatisch ' +
            'installiert und Rnote neu gestartet.') | Out-Null
        $running | ForEach-Object { try { $_.WaitForExit() } catch {} }
        Start-Sleep -Seconds 1
    }

    # GLib's session bus (gdbus.exe) outlives Rnote and keeps files of the installation open.
    Get-Process -Name 'gdbus' -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith($installDir, [StringComparison]::OrdinalIgnoreCase) } |
        Stop-Process -Force -ErrorAction SilentlyContinue

    $log = Join-Path $env:TEMP 'rnote-update.log'
    $proc = Start-Process -FilePath $setup -PassThru -Wait `
        -ArgumentList '/SILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CLOSEAPPLICATIONS', "/LOG=`"$log`""

    if ($proc.ExitCode -ne 0) {
        # Fall back to the normal installer window, where problems are shown and can be retried.
        $answer = Show-Message ("Die automatische Installation ist fehlgeschlagen (Code $($proc.ExitCode)).`n" +
            "Protokoll: $log`n`nInstaller jetzt normal öffnen?") 'YesNo' 'Warning'
        if ($answer -eq 'Yes') {
            Start-Process -FilePath $setup
        } else {
            Remove-Item $setup -Force -ErrorAction SilentlyContinue
        }
        exit 1
    }
    Remove-Item $setup -Force -ErrorAction SilentlyContinue

    if (Test-Path $exePath) { Start-Process -FilePath $exePath }
} finally {
    $mutex.ReleaseMutex()
}

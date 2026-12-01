[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$before = Join-Path $State 'before.json'
$after = Join-Path $State 'after.json'
$dot = ' ' + [char]0xb7 + ' '
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--demo','--cols','100') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-storage-history',
        '--file',$before,'--compare-with',$after)
    if (!$opened.comparison) { throw 'Control did not report a storage history comparison' }
    $null = Wait-Until 'the paired viewer shows side-by-side charts, measured coverage and interval data' {
        $beforeRead = Find-Element "Before storage read rate history${dot}Peak 1.0 KiB/s"
        $afterRead = Find-Element "After storage read rate history${dot}Peak 8.0 KiB/s"
        $texts = @(Get-NativeTextLabels)
        $summary = $texts | Where-Object {
            $_.Contains("Before 1.0 KiB/s${dot}2 of 24 buckets measured") -and
                $_.Contains("After 8.0 KiB/s${dot}2 of 24 buckets measured") -and
                $_.Contains('Observed peak change +7.0 KiB/s')
        }
        $beforeRead -and $afterRead -and
            $beforeRead.Current.BoundingRectangle.Left -lt $afterRead.Current.BoundingRectangle.Left -and
            $summary -and
            (Find-Element ('Shared chart scale' + $dot + '0' + [char]0x2013 + '8.0 KiB/s')) -and
            (Find-Element "PID 42${dot}Start time 7 ticks") -and
            (Find-Element "PID 84${dot}Start time 71 ticks") -and
            (Find-Element "Before storage write rate history${dot}Peak 3.0 KiB/s") -and
            (Find-Element "After storage write rate history${dot}Peak 2.0 KiB/s") -and
            (Find-Element '5-second buckets aligned by age within each history') -and
            ($texts | Where-Object { $_.Contains("Read unavailable${dot}Write 0 B/s over 5.00 s") })
    }
    $save = 'Save reopenable process storage comparison' + [char]0x2026
    Invoke-Button (Wait-Until 'save the two-file comparison' { Find-Element $save $button -Visible })
    $archive = Join-Path $State 'portable pair.json'
    $dialog = Wait-OwnedDialog 'Save process storage I/O comparison'
    $null = Wait-Until 'enter the portable pair path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $archive) -or
            [FixtureDialog]::SetFilename($dialog, $archive, 'process-storage-comparison.json')
    }
    $null = Wait-Until 'save the two loaded histories' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the comparison archive is written' { [IO.File]::Exists($archive) }
    $pair = [IO.File]::ReadAllText($archive) | ConvertFrom-Json
    if ($pair.before.name -cne 'before.json' -or $pair.after.name -cne 'after.json' -or
        $pair.before.history.process.pid -ne 42 -or $pair.after.history.process.pid -ne 84) {
        throw 'The archive did not preserve the two saved histories in their displayed order'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}

[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profilePath = Join-Path $State 'profiles.json'
$profiles = ([IO.File]::ReadAllText($profilePath) | ConvertFrom-Json).profiles
$button = [System.Windows.Automation.ControlType]::Button
$before = $profiles.'reference-ssh'
$after = $profiles.'comparison-ssh'
$beforeLabel = "$($before.user)@$($before.host):$($before.port)"
$afterLabel = "$($after.user)@$($after.host):$($after.port)"
$sourceFile = [IO.File]::ReadAllText((Join-Path $State 'source-file'))
$currentFolder = [IO.File]::ReadAllText((Join-Path $State 'current-folder'))
$compare = 'Compare with window folder reference' + [char]0x2026

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Window-FolderAction([string]$Name) {
    Invoke-Button (Get-NativeMenuAction 'More folder actions' $Name -Submenu 'Window folder reference')
}

function Wait-FolderReport {
    $null = Wait-Until 'the report identifies both hosts at the same remote path' {
        $labels = Get-NativeTextLabels
        ($labels -like "Window folder reference  $beforeLabel* /shell directory") -and
            ($labels -like "Current folder  $afterLabel* /shell directory") -and
            (Find-Element 'Only in reference  1') -and (Find-Element 'Only in current folder  1')
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profilePath + '"'),'--profile','reference-ssh') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $source = ((Control @('list')).sessions | Where-Object label -eq 'reference-ssh').id
    $null = Control @('wait-for-text','--pane',"$source",'--timeout','15','src/trace.rs')
    Run-Palette 'Open files here'
    Invoke-SftpFolderAction ('Set folder as comparison reference' + [char]0x2026) -Comparison
    $null = Wait-Until 'reference inventory captured' {
        (Get-NativeTextLabels) -like 'Captured folder reference*entries'
    }
    Click 'Close folder reference'
    Window-FolderAction 'Pin folder reference'
    $null = Wait-Until 'the source snapshot is pinned' {
        (Get-NativeTextLabels) -like "Window folder reference  $beforeLabel* /shell directory"
    }
    [IO.File]::WriteAllText($sourceFile, 'live reference after capture')

    $target = (Control @('open','--profile','comparison-ssh','--activate')).pane
    Wait-Focus $target
    $null = Control @('wait-for-text','--pane',"$target",'--timeout','15','src/trace.rs')
    Run-Palette 'Open files here'
    Window-FolderAction $compare
    Wait-FolderReport

    Click 'Compare contents of config.txt'
    Click 'Compare text'
    $null = Wait-Until 'text from the two original connections is compared' {
        $item = Find-Element 'Text differences'
        if ($item) {
            $diff = $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
            $labels = Get-NativeTextLabels
            $diff.Contains('live reference after capture') -and $diff.Contains('current from second host') -and
                ($labels -like "Live reference  $beforeLabel* /shell directory/config.txt") -and
                ($labels -like "Current remote file  $afterLabel* /shell directory/config.txt")
        }
    }
    Click 'Back to comparison'
    Click 'Compare contents of config.txt'
    Click 'Compare SHA-256'
    $null = Wait-Until 'SHA-256 verifies the two original files' { Find-Element 'File contents differ' }
    Click 'Back to comparison'

    $exported = Join-Path $State 'window folder comparison.json'
    Click ('Save comparison as JSON' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save folder comparison as JSON'
    Enter-OpenDialogPath $dialog $exported
    $null = Wait-Until 'save the window folder report' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'publish the report with source provenance' {
        foreach ($label in Get-NativeTextLabels) {
            $prefix = 'Saved folder comparison to '
            if ($label.StartsWith($prefix) -and [FixtureDialog]::SameFile($exported, $label.Substring($prefix.Length))) {
                return $true
            }
        }
    }
    $report = [IO.File]::ReadAllText($exported) | ConvertFrom-Json
    $row = $report.differences | Where-Object path -ceq 'config.txt'
    if ($report.reference.ssh_destination -cnotlike "$beforeLabel*" -or
        $report.current.ssh_destination -cnotlike "$afterLabel*" -or
        $report.reference.path -cne '/shell directory' -or $report.current.path -cne '/shell directory' -or
        $row.reference.size_bytes -ne 3 -or $report.file_verifications[0].result -cne 'different') {
        throw 'The report did not preserve both SSH destinations and the captured metadata'
    }

    $null = Control @('close-pane','--pane',"$source")
    $null = Wait-Until 'the captured metadata stays available after the SSH source ends' {
        (Find-Element 'The reference connection ended. The captured folder metadata is still available.') -and
            !(Find-Element 'Compare contents of config.txt' $button)
    }
    [IO.File]::WriteAllText((Join-Path $currentFolder 'added-after-close.txt'), 'second host only')
    Click 'Compare again'
    $null = Wait-Until 'refresh scans the current host using the pinned metadata after disconnect' {
        (Find-Element 'Only in reference  1') -and (Find-Element 'Only in current folder  2') -and
            !(Find-Element 'Compare contents of config.txt' $button)
    }
    Click 'Close folder comparison'
    Window-FolderAction 'Clear window folder reference'
    $null = Wait-Until 'the cleared window reference is removed from the drawer' {
        !((Get-NativeTextLabels) -like 'Window folder reference  *')
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}

function Open-SavedFolderComparison([string]$Path) {
    $command = 'Open saved folder comparison' + [char]0x2026
    $edit = [System.Windows.Automation.ControlType]::Edit
    $retry = [Diagnostics.Stopwatch]::StartNew()
    Press-Key 0x76
    $field = Wait-Until 'the palette opens after the native report dialog closes' {
        $item = Find-Element 'Search commands' $edit
        if ($item) {
            if ($item.Current.HasKeyboardFocus) { return $item }
        } elseif ($retry.ElapsedMilliseconds -ge 300) {
            # The disappearing Close button can precede WinUI's Closed notification.
            Press-Key 0x76
            $retry.Restart()
        }
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($command)
    Invoke-PaletteResult $command
    $dialog = Wait-OwnedDialog 'Open saved folder comparison'
    Enter-OpenDialogPath $dialog $Path
    $null = Wait-Until 'open the saved folder report' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the report identifies the recorded endpoints offline' {
        $labels = Get-NativeTextLabels
        ($labels -like "Reference folder  $beforeLabel* /shell directory") -and
            ($labels -like "Current folder  $afterLabel* /shell directory")
    }
}

function Wait-SavedCheck {
    Select-NativeComboItem 'Folder comparison filter' 'SHA-256: Contents differ' -Close
    $null = Wait-Until 'the saved check shows both digests in the offline viewer' {
        $labels = Get-NativeTextLabels
        (Find-Element '1 paired file') -and
            ($labels -like "*Reference SHA-256  $($report.file_verifications[0].reference_sha256)*") -and
            ($labels -like "*Current SHA-256  $($report.file_verifications[0].current_sha256)*")
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profilePath + '"')) -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'offline-gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'offline control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = ((Control @('list')).sessions | Select-Object -First 1).id
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','lab>')
    Open-SavedFolderComparison $exported
    $null = Wait-Until 'the saved differences still reflect the earlier scan' {
        (Find-Element 'Only in reference  1') -and (Find-Element 'Only in current folder  1')
    }
    Select-NativeComboItem 'Folder comparison filter' 'Files with matching metadata' -Close
    $null = Wait-Until 'the matching file row was saved' {
        (Get-NativeTextLabels) -like 'Matching metadata*stable.txt*'
    }
    Wait-SavedCheck
    if ((Find-Element 'Show remote entry config.txt' $button) -or
        (Find-Element 'Compare contents of config.txt' $button) -or (Find-Element 'Compare again' $button)) {
        throw 'The saved report exposed a live folder action'
    }
    Click 'Close saved report'
    $null = Wait-Until 'the saved folder view closed' { !(Find-Element 'Close saved report' $button) }

    $legacy = Join-Path $State 'earlier folder comparison.json'
    $report.PSObject.Properties.Remove('matching_files')
    [IO.File]::WriteAllText($legacy, ($report | ConvertTo-Json -Depth 12))
    Open-SavedFolderComparison $legacy
    $null = Wait-Until 'the earlier report retains the differences and identifies its matching data' {
        (Find-Element 'This report was saved before matching-file rows were included.') -and
            (Find-Element 'Only in current folder  1')
    }
    Wait-SavedCheck
    Click 'Close saved report'
} catch {
    $failure = $_
    $reader = Open-PeerTraceReader (Join-Path $State 'offline-gui.log')
    try {
        $log = [Text.Encoding]::UTF8.GetString((Read-PeerTrace $reader))
    } finally { $reader.Dispose() }
    throw "$($failure.Exception.Message)$([char]10)$($failure.ScriptStackTrace)$([char]10)$log"
} finally {
    Close-FixtureApp $app
}

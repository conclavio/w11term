[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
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

function Window-FolderAction([string]$Name) {
    Invoke-Button (Get-NativeMenuAction 'More folder actions' $Name -Submenu 'Window folder reference')
}

function Review-PinnedFile {
    Invoke-SftpFolderAction ('Copy pinned file here' + [char]0x2026)
    $null = Wait-Until 'review both endpoints, exact paths and binary size' {
        $labels = Get-NativeTextLabels
        ($labels -like "From  $beforeLabel $dot * $dot /shell directory/source-only.txt") -and
            ($labels -like "To  $afterLabel $dot * $dot /shell directory/nested/source-only.txt") -and
            ($labels -contains "$sourceBytes bytes") -and
            (Find-Element 'Cancel' $button) -and (Find-Element 'Copy file' $button).Current.IsEnabled
    }
}

function Test-PinnedFileCopy {
    $sourceFolder = Split-Path -Parent $sourceFile
    $sourceBytes = (Get-Item -LiteralPath (Join-Path $sourceFolder 'source-only.txt')).Length
    $sourceTrace = Join-Path (Split-Path -Parent $sourceFolder) 'transfer-trace'
    $priorSource = [IO.File]::ReadAllText($sourceTrace)
    $priorTarget = [IO.File]::ReadAllText($targetTrace)
    $file = Join-Path $nested 'source-only.txt'

    $null = Control @('focus-pane','--pane',"$source")
    Wait-Focus $source
    $null = Wait-Until 'return to the original file drawer' { Find-Element $beforeLabel }
    Click 'source-only.txt'
    Invoke-SftpEntryAction 'Pin file for copy'
    $null = Wait-Until 'the original file is pinned' {
        Find-Element "Pinned for copy $dot /shell directory/source-only.txt"
    }
    $null = Control @('focus-pane','--pane',"$target")
    Wait-Focus $target
    $null = Wait-Until 'return to the second file drawer' { Find-Element $afterLabel }
    Click 'nested/'
    Click 'Open folder'
    $null = Wait-Until 'the second host lists the destination folder' { Find-Element 'config/' $button }

    Review-PinnedFile
    Click 'Cancel'
    $null = Wait-Until 'cancel leaves the destination open' {
        !(Find-Element 'Copy file' $button) -and (Find-Element 'config/' $button)
    }
    Review-PinnedFile
    if ([IO.File]::Exists($file) -or [IO.File]::ReadAllText($sourceTrace) -cne $priorSource -or
        [IO.File]::ReadAllText($targetTrace) -cne $priorTarget) {
        throw 'Pinning, reviewing or cancelling transferred file data before approval'
    }

    # A different writer wins the name after review but before approval.
    [IO.File]::WriteAllText($file, 'keep existing')
    Click 'Copy file'
    $null = Wait-Until 'the late collision is reported and the listing refreshes' {
        ((Get-NativeTextLabels) -like "Copy failed $dot *already exists*") -and (Find-Element 'source-only.txt' $button)
    }
    if ([IO.File]::ReadAllText($file) -cne 'keep existing' -or [IO.File]::ReadAllText($targetTrace) -cne $priorTarget) {
        throw 'The collision replaced a file or opened a destination for writing'
    }
    [IO.File]::Move($file, (Join-Path $peerRoot 'late-collision.txt'))
    Click 'Refresh'
    $null = Wait-Until 'the destination name is free' {
        (Find-Element 'config/' $button) -and !(Find-Element 'source-only.txt' $button)
    }

    Review-PinnedFile
    Click 'Copy file'
    $null = Wait-Until 'the copied file appears in the second drawer' {
        (Find-Element 'Copied /shell directory/nested/source-only.txt') -and
            (Find-Element 'source-only.txt' $button) -and [IO.File]::Exists($file)
    }
    Wait-Focus $target
    Invoke-SftpFolderAction 'Clear pinned file'
    $null = Wait-Until 'clear the file pin independently of the folder reference' { Find-Element 'File pin cleared' }
    $null = Control @('focus-pane','--pane',"$source")
    Wait-Focus $source
    $null = Wait-Until 'the original drawer drops its pin indicator' {
        (Find-Element $beforeLabel) -and (Find-Element 'source-only.txt' $button) -and
            !(Find-Element "Pinned for copy $dot /shell directory/source-only.txt")
    }
    $null = Control @('focus-pane','--pane',"$target")
    Wait-Focus $target
    $null = Wait-Until 'return to the copied file' { (Find-Element $afterLabel) -and (Find-Element 'source-only.txt' $button) }
    # Preserve the bytes for Rust and restore the compared tree.
    [IO.File]::Move($file, (Join-Path $peerRoot 'pinned-copy.bin'))
    Click 'Up'
    $null = Wait-Until 'return to the compared folder' { Find-Element 'current-only.txt' $button }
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
    # The first directory listing replaces the folder menu as the drawer opens.
    $null = Wait-Until 'the reference host listing in Files' {
        (Find-Element $beforeLabel) -and (Find-Element 'source-only.txt' $button)
    }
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
    $command = 'Compare SFTP folder with window reference' + [char]0x2026
    $listingTrace = Join-Path (Split-Path -Parent $currentFolder) 'listing-trace'
    [IO.File]::WriteAllText($listingTrace, '')
    Run-Palette $command -Enter
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $field = Wait-Until 'review both SSH hosts and the pinned folder before scanning' {
        $path = Find-Element 'Folder to compare'
        if ($path -and $path.GetCurrentPattern($value).Current.Value -ceq '/shell directory' -and
            ((Get-NativeTextLabels) -like "Window folder reference  $beforeLabel* /shell directory*Compare on  $afterLabel*")) {
            $path
        }
    }
    $field.GetCurrentPattern($value).SetValue('/shell directory/../')
    $null = Wait-Until 'refuse ambiguous scan roots' {
        !(Find-Element 'Compare folders' $button).Current.IsEnabled -and (Find-Element 'Use a folder path without . or .. components')
    }
    Click 'Cancel'
    $null = Wait-Until 'cancel back to the second shell' { !(Find-Element 'Folder to compare') }
    if ([IO.File]::ReadAllText($listingTrace) -cne '') {
        throw 'Comparison draft listed a remote folder before confirmation'
    }
    Run-PaletteAfterDialog $command
    Click 'Compare folders'
    Wait-FolderReport
    Click 'Close folder comparison'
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
    $dot = [char]0xb7
    $filter = Wait-Until 'change filter in the folder text comparison' { Find-Element 'Filter changed lines' }
    $filter.SetFocus()
    $null = Wait-Until 'the change filter owns Enter' { $filter.Current.HasKeyboardFocus }
    $null = Press-FocusedKey 13
    $null = Wait-Until 'folder text context starts on the reference' {
        Find-Element "1 of 2 $dot Removed line 1"
    }
    Click 'Next change'
    $null = Wait-Until 'folder text context selects the second host without another read' {
        $item = Find-Element 'Text differences'
        if (!$item -or !(Find-Element "2 of 2 $dot Added line 1")) { return }
        $diff = $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
        $diff.Contains('current from second host') -and !$diff.Contains('live reference after capture') -and
            !(Find-Element 'Next change' $button).Current.IsEnabled
    }
    Click ('Analyze' + [char]0x2026)
    $copy = Read-AnalysisField 'Diagnostic text preview'
    if (!$copy.Contains('current from second host') -or !$copy.Contains('Added line 1 with context') -or
        $copy -match 'live reference|config.txt|shell directory|127\.0\.0\.1') {
        throw "Unexpected context in folder comparison review: $copy"
    }
    Click 'Go back in active view'
    Wait-Focus $target
    $null = Wait-Until 'the selected change survived the trip to Analysis' {
        Find-Element "2 of 2 $dot Added line 1"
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

    $captured = Join-Path $State 'scripted folder comparison.json'
    $referenceGeneration = (Control @('inspect','--pane',"$source")).connection_generation
    $currentGeneration = (Control @('inspect','--pane',"$target")).connection_generation
    $captureArgs = @('compare-sftp-folders',
        '--reference-pane',"$source",'--reference-root','/shell directory',
        '--current-pane',"$target",'--current-root','/shell directory',
        '--current-connection-generation',"$currentGeneration",
        '--verify-sha256','config.txt','--verify-sha256','stable.txt','--timeout','15',
        '--output-file',$captured)
    $staleGeneration = $referenceGeneration + 1
    $stale = & $Cli --pid $app.Id @captureArgs --reference-connection-generation "$staleGeneration" | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $stale.ok -or $stale.error -cnotlike '*reference SSH connection*' -or
        (Test-Path -LiteralPath $captured)) {
        throw "A stale source generation should fail without publishing a report: $($stale.error)"
    }
    $captureArgs += @('--reference-connection-generation',"$referenceGeneration")
    $receipt = Control $captureArgs
    if ($receipt.reference.pane -ne $source -or $receipt.current.pane -ne $target -or
        $receipt.reference.connection_generation -ne $referenceGeneration -or
        $receipt.current.connection_generation -ne $currentGeneration -or $receipt.sha256_checks -ne 2) {
        throw 'The scripted comparison receipt did not identify the two captured connections'
    }
    Wait-Focus $target
    $capturedReport = [IO.File]::ReadAllText($captured) | ConvertFrom-Json
    $currentRow = $capturedReport.differences | Where-Object path -ceq 'config.txt'
    if ($capturedReport.reference.ssh_destination -cne $beforeLabel -or
        $capturedReport.current.ssh_destination -cne $afterLabel -or
        $currentRow.reference.size_bytes -ne (Get-Item -LiteralPath $sourceFile).Length -or
        $capturedReport.file_verifications[0].result -cne 'different' -or
        $capturedReport.file_verifications[1].result -cne 'match') {
        throw 'The scripted comparison omitted live metadata or the selected digests'
    }
    $check = & $Cli check-sftp-folder-comparison $captured --path-prefix stable.txt --require-matching-sha256 stable.txt | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $check.status -cne 'passed') {
        throw 'The offline checker could not confirm the captured matching digest'
    }
    $check = & $Cli check-sftp-folder-comparison $captured --path-prefix config.txt --max-changed-paths 1 --require-matching-sha256 config.txt | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or $check.required_sha256.'config.txt' -cne 'mismatch') {
        throw 'The offline checker did not report the captured digest mismatch'
    }
    $existing = & $Cli --pid $app.Id @captureArgs | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $existing.ok -or $existing.error -cnotlike '*already exists*') {
        throw 'The scripted comparison should refuse to overwrite a report'
    }
    $samePane = Join-Path $State 'same pane comparison.json'
    $samePaneArgs = @('compare-sftp-folders',
        '--reference-pane',"$target",'--reference-root','/shell directory',
        '--current-pane',"$target",'--current-root','/shell directory',
        '--timeout','15','--output-file',$samePane)
    $missing = & $Cli --pid $app.Id @samePaneArgs --verify-sha256 absent.txt | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $missing.ok -or $missing.error -cnotlike '*No regular file*absent.txt*' -or
        (Test-Path -LiteralPath $samePane)) {
        throw "A missing selected hash should prevent publication: $($missing.error)"
    }
    $samePaneReceipt = Control $samePaneArgs
    $samePaneReport = [IO.File]::ReadAllText($samePane) | ConvertFrom-Json
    if ($samePaneReceipt.reference.pane -ne $target -or $samePaneReceipt.current.pane -ne $target -or
        @($samePaneReport.differences).Count -ne 0 -or $samePaneReport.counts.matching -lt 2) {
        throw 'A single pane should be able to capture both folders'
    }

    $copyMissing = 'Copy missing file' + [char]0x2026
    $destination = Join-Path $currentFolder 'source-only.txt'
    $peerRoot = Split-Path -Parent $currentFolder
    $targetTrace = Join-Path $peerRoot 'transfer-trace'
    $priorTransfers = [IO.File]::ReadAllText($targetTrace)
    Click $copyMissing
    $null = Wait-Until 'review a single missing file before writing it' {
        (Find-Element 'Copy file' $button) -and (Find-Element 'Cancel copy' $button)
    }
    Click 'Cancel copy'
    $null = Wait-Until 'cancel returns to the unchanged comparison' {
        !(Find-Element 'Copy file' $button) -and (Find-Element $copyMissing $button)
    }
    Wait-FolderReport
    Click $copyMissing
    $null = Wait-Until 'review again before copying' { Find-Element 'Copy file' $button }
    if ([IO.File]::Exists($destination) -or [IO.File]::ReadAllText($targetTrace) -cne $priorTransfers) {
        throw 'Opening or cancelling the review accessed destination file data before approval'
    }
    Click 'Copy file'
    $null = Wait-Until 'the approved copy refreshes the live report' {
        ((Get-NativeTextLabels) -like 'Copied source-only.txt*') -and
            (Find-Element 'Only in reference  0') -and (Find-Element 'Only in current folder  1') -and
            !(Find-Element $copyMissing $button) -and [IO.File]::Exists($destination)
    }
    # Keep just one eligible row. Move the fixture's matching subtree outside the
    # comparison so the next scan sees two missing parents and a binary file.
    $nested = Join-Path $currentFolder 'nested'
    [IO.Directory]::Move($nested, (Join-Path $peerRoot 'original-nested'))
    Click 'Compare again'
    $null = Wait-Until 'only the nested subtree is missing' {
        (Find-Element 'Only in reference  3') -and (Find-Element $copyMissing $button).Current.IsEnabled
    }
    $priorTransfers = [IO.File]::ReadAllText($targetTrace)
    $mkdirTrace = Join-Path $peerRoot 'mkdir-trace'
    $approve = 'Create folders and copy'
    foreach ($choice in @('Cancel copy', $approve)) {
        Click $copyMissing
        $null = Wait-Until 'review each planned parent before copying the nested file' {
            (Find-Element "Create folder $dot nested") -and (Find-Element "Create folder $dot nested/config") -and
                (Find-Element $approve $button).Current.IsEnabled -and (Find-Element 'Cancel copy' $button) -and
                !(Find-Element 'Copy file' $button)
        }
        if ([IO.Directory]::Exists($nested) -or [IO.File]::ReadAllText($mkdirTrace) -cne '' -or
            [IO.File]::ReadAllText($targetTrace) -cne $priorTransfers) {
            throw 'Review or cancellation touched the destination before approval'
        }
        Click $choice
        if ($choice -ceq 'Cancel copy') {
            $null = Wait-Until 'cancel preserves the nested difference' {
                !(Find-Element $approve $button) -and (Find-Element 'Only in reference  3') -and
                    (Find-Element $copyMissing $button).Current.IsEnabled
            }
        }
    }
    $null = Wait-Until 'the nested copy refreshes the live report' {
        ((Get-NativeTextLabels) -like 'Copied nested/config/payload.bin*') -and
            (Find-Element 'Only in reference  0') -and !(Find-Element $copyMissing $button) -and
            [IO.File]::Exists((Join-Path $nested 'config/payload.bin'))
    }

    # Retain the approved bytes for Rust to verify and make the path missing again.
    [IO.File]::Move($destination, (Join-Path $peerRoot 'approved-copy.bin'))
    Click 'Compare again'
    Wait-FolderReport
    $null = Wait-Until 'a live source still allows copying the missing file' {
        (Find-Element $copyMissing $button).Current.IsEnabled
    }
    # The server may commit just before the user closes the dialog. Hold the
    # success reply until Files has actually processed the Close callback.
    $gate = Join-Path $peerRoot 'hold-rename-reply'
    [IO.File]::WriteAllText($gate, '')
    try {
        Click $copyMissing
        Click 'Copy file'
        $null = Wait-Until 'server published the file and is holding its reply' {
            [IO.File]::Exists($destination) -and (Find-Element 'Stop copy' $button)
        }
        Click 'Close folder comparison'
        $null = Wait-Until 'Files retains the pending result' {
            Find-Element ('Stopping copy' + [char]0x2026)
        }
    } finally {
        [IO.File]::Delete($gate)
    }
    $null = Wait-Until 'Files acknowledges the late success and refreshes the listing' {
        (Find-Element 'Copied /shell directory/source-only.txt') -and (Find-Element 'source-only.txt' $button)
    }
    [IO.File]::Move($destination, (Join-Path $peerRoot 'late-reply.bin'))
    Test-PinnedFileCopy
    Window-FolderAction $compare
    Wait-FolderReport
    $null = Control @('close-pane','--pane',"$source")
    $null = Wait-Until 'the captured metadata stays available after the SSH source ends' {
        $offer = Find-Element $copyMissing $button
        (Find-Element 'The reference connection ended. The captured folder metadata is still available.') -and
            !(Find-Element 'Compare contents of config.txt' $button) -and (!$offer -or !$offer.Current.IsEnabled)
    }
    [IO.File]::WriteAllText((Join-Path $currentFolder 'added-after-close.txt'), 'second host only')
    Click 'Compare again'
    $null = Wait-Until 'refresh scans the current host using the pinned metadata after disconnect' {
        $offer = Find-Element $copyMissing $button
        (Find-Element 'Only in reference  1') -and (Find-Element 'Only in current folder  2') -and
            !(Find-Element 'Compare contents of config.txt' $button) -and (!$offer -or !$offer.Current.IsEnabled)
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
    Run-PaletteAfterDialog $command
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

function Check-SavedFolderPolicy([string]$Path) {
    Click ('Check policy' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Open folder check policy'
    Enter-OpenDialogPath $dialog $Path
    $null = Wait-Until 'choose the saved policy' { [FixtureDialog]::ClickButton($dialog, 1) }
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
    $stablePolicy = Join-Path $State 'stable policy.json'
    $digestPolicy = Join-Path $State 'digest policy.json'
    Click ('New policy' + [char]0x2026)
    $edit = [System.Windows.Automation.ControlType]::Edit
    $field = Wait-Until 'policy path input is ready' {
        $item = Find-Element 'Included paths' $edit
        if ($item -and $item.Current.IsEnabled) { $item }
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('stable.txt')
    Click ('Save policy as' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save folder check policy'
    Enter-OpenDialogPath $dialog $stablePolicy
    $null = Wait-Until 'save the new offline policy' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the saved policy is applied to the offline report' {
        (Get-NativeTextLabels) -like 'Policy passed*stable policy.json'
    }
    $cliCheck = & $Cli check-sftp-folder-comparison $exported --policy $stablePolicy | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $cliCheck.status -cne 'passed' -or $cliCheck.observed_paths -ne 1) {
        throw 'The native policy should be usable by the offline CLI'
    }
    $null = & $Cli save-sftp-folder-check-policy --path-prefix config.txt --max-changed-paths 1 --require-matching-sha256 config.txt --output-file $digestPolicy
    if ($LASTEXITCODE -ne 0) { throw 'Could not save the required-digest policy' }
    Check-SavedFolderPolicy $digestPolicy
    $null = Wait-Until 'the required digest fails within the allowed change count' {
        (Get-NativeTextLabels) -like 'Policy exceeded*digest policy.json'
    }
    Click 'Show policy findings'
    $null = Wait-Until 'the saved SHA-256 mismatch identifies the file' {
        (Get-NativeTextLabels) -like 'SHA-256 differs*config.txt'
    }
    Click 'Back to folder comparison'
    $badPolicy = Join-Path $State 'invalid policy.json'
    [IO.File]::WriteAllText($badPolicy, '{}')
    Check-SavedFolderPolicy $badPolicy
    $null = Wait-Until 'an invalid policy reports the error and preserves the latest evaluation' {
        $labels = Get-NativeTextLabels
        ($labels -like 'Could not check the folder policy.*') -and
            ($labels -like 'Policy exceeded*digest policy.json')
    }
    Click 'Close saved report'
    $null = Wait-Until 'the saved folder view closed' { !(Find-Element 'Close saved report' $button) }

    $scoped = Join-Path $State 'scoped folder comparison.json'
    $scopeReport = [IO.File]::ReadAllText($exported) | ConvertFrom-Json
    $scopeReport.schema_version = 2
    $scopeReport | Add-Member -NotePropertyName inventory_scope -NotePropertyValue @{
        path_prefixes = @('stable.txt'); exclude_path_prefixes = @()
    }
    $scopeReport.differences = @()
    $scopeReport.matching_files = @($scopeReport.matching_files | Where-Object path -ceq 'stable.txt')
    $scopeReport.file_verifications = @()
    foreach ($property in $scopeReport.counts.PSObject.Properties) { $property.Value = 0 }
    $scopeReport.counts.matching = 1
    [IO.File]::WriteAllText($scoped, ($scopeReport | ConvertTo-Json -Depth 12))
    $fullPolicy = Join-Path $State 'whole folder policy.json'
    $null = & $Cli save-sftp-folder-check-policy --output-file $fullPolicy
    if ($LASTEXITCODE -ne 0) { throw 'Could not save the full-folder policy' }
    Open-SavedFolderComparison $scoped
    Check-SavedFolderPolicy $fullPolicy
    $null = Wait-Until 'a scoped report cannot prove the whole-folder policy' {
        (Get-NativeTextLabels) -like 'Policy inconclusive*whole folder policy.json'
    }
    Click 'Show policy findings'
    $null = Wait-Until 'the findings explain the missing coverage' {
        (Get-NativeTextLabels) -like 'The policy extends beyond the saved report*scope.'
    }
    Click 'Close saved report'
    $null = Wait-Until 'the scoped report closed' { !(Find-Element 'Close saved report' $button) }

    $legacy = Join-Path $State 'earlier folder comparison.json'
    $report.PSObject.Properties.Remove('matching_files')
    [IO.File]::WriteAllText($legacy, ($report | ConvertTo-Json -Depth 12))
    Open-SavedFolderComparison $legacy
    $null = Wait-Until 'the earlier report retains the differences and identifies its matching data' {
        (Find-Element 'This report was saved before matching-file rows were included.') -and
            (Find-Element 'Only in current folder  1')
    }
    Wait-SavedCheck
    Click ('Analyze page' + [char]0x2026)
    $copy = Read-AnalysisField 'Diagnostic text preview'
    if (!$copy.Contains('config.txt') -or !$copy.Contains('different contents') -or
        $copy -match 'stable.txt|shell directory|[a-fA-F0-9]{64}|127\.0\.0\.1' -or
        (Find-Element 'Close saved report' $button) -or (Find-Element 'Send reviewed request' $button)) {
        throw "Unexpected evidence from the saved report: $copy"
    }
    [IO.File]::WriteAllText($legacy, '{}')
    Click 'Go back in active view'
    $null = Wait-Until 'Back restores the captured report and digest filter without reopening the JSON' {
        (Find-Element '1 paired file') -and (Find-Element 'This report was saved before matching-file rows were included.') -and
            ((Get-NativeTextLabels) -like "*Current SHA-256  $($report.file_verifications[0].current_sha256)*")
    }
    Click 'Close saved report'
    $null = Wait-Until 'closing the restored report leaves the draft open' {
        !(Find-Element 'Close saved report' $button) -and ((Read-AnalysisField 'Diagnostic text preview') -ceq $copy) -and
            !(Find-Element 'Go back in active view' $button).Current.IsEnabled
    }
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

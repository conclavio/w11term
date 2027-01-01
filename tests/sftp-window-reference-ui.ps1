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
$beforeWire = [IO.File]::ReadAllText((Join-Path $State 'before-wire'))
$afterWire = [IO.File]::ReadAllText((Join-Path $State 'after-wire'))
$beforeFile = [IO.File]::ReadAllText((Join-Path $State 'before-file'))
$afterFile = [IO.File]::ReadAllText((Join-Path $State 'after-file'))

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Text-In([string]$Name, [string]$Text) {
    # A redraw can retire the document after Find-Element. A negative check
    # also needs a readable document before it can assert that text is absent.
    $snapshot = Wait-Until "readable comparison document '$Name'" {
        $body = Read-NativeDocumentText (Find-Element $Name)
        if ($null -ne $body) { return @{ Text = $body } }
    }
    $snapshot.Text.Contains($Text)
}

function Open-FilePreview([string]$ExpectedLine) {
    Run-Palette 'Open files here'
    Click 'config.txt'
    Invoke-SftpEntryAction ('Preview text' + [char]0x2026)
    $null = Wait-Until "file preview contains '$ExpectedLine'" { Text-In 'File contents' $ExpectedLine }
}

function Wait-WindowDifference {
    $null = Wait-Until 'the comparison identifies both captured files and their distinct SSH destinations' {
        $labels = Get-NativeTextLabels
        ($labels -like "Reference  $beforeLabel* /shell directory/config.txt") -and
            ($labels -like "Current preview  $afterLabel* /shell directory/config.txt") -and
            (Text-In 'Text differences' 'pinned on first host') -and
            (Text-In 'Text differences' 'live on second host') -and
            !(Text-In 'Text differences' 'changed on the first host')
    }
}

function Set-ChangeFilter([string]$Query) {
    $field = Wait-Until 'a filter for the captured changes' { Find-Element 'Filter changed lines' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
}

function Enter-Change {
    $field = Wait-Until 'change filter' { Find-Element 'Filter changed lines' }
    $field.SetFocus()
    $null = Wait-Until 'change filter owns Enter' { $field.Current.HasKeyboardFocus }
    $null = Press-FocusedKey 13
}

function Wait-ReferenceDraft([string]$TargetName = 'config.txt', [switch]$Conflict) {
    $statusId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-editor-status')
    $null = Wait-Until 'the complete pinned file in the editable draft with its status' {
        try {
            $status = (Find-NativeFixtureElement $statusId).Current.Name
            if ($Conflict) {
                if ($status -notlike '*remote file changed*') { return }
            } elseif ($status -cnotlike '*/shell directory/config.txt*' -or
                      $status -cnotlike "*/shell directory/$TargetName*") { return }
            $field = Find-Element 'File text' ([System.Windows.Automation.ControlType]::Edit)
            if (!$field -or !$field.Current.IsEnabled) { return }
            $inputValue = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current
            !$inputValue.IsReadOnly -and
                $inputValue.Value.Replace("`r`n", "`n").Replace("`r", "`n") -ceq "header`npinned on first host`n"
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Clear-ReferenceDraft {
    Click ('Discard draft' + [char]0x2026)
    Click 'Discard draft'
    $null = Wait-Until 'draft discarded and drawer available' {
        !(Find-Element 'Close editor' $button) -and !(Find-Element 'Resume draft' $button) -and
            (Find-Element 'Close files' $button)
    }
}

function Wait-PinnedReference {
    $null = Wait-Until 'the Files drawer identifies the pinned window reference' {
        foreach ($label in (Get-NativeTextLabels) -like "Window reference  $beforeLabel* /shell directory/config.txt") {
            $item = Find-Element $label
            if ($item -and $item.Current.AutomationId -eq 'sftp-window-reference') { return $true }
        }
    }
}

function Save-Comparison([string]$Title, [string]$Path) {
    $dialog = Wait-OwnedDialog $Title
    Enter-OpenDialogPath $dialog $Path
    $null = Wait-Until 'confirm the comparison export' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until "comparison saved to $Path" {
        $prefix = 'Saved comparison to '
        foreach ($label in Get-NativeTextLabels) {
            if ($label.StartsWith($prefix, [StringComparison]::Ordinal) -and
                [FixtureDialog]::SameFile($Path, $label.Substring($prefix.Length))) { return $true }
        }
    }
}

$exported = Join-Path $State 'window differences.txt'
$archive = Join-Path $State 'captured files.w11diff'
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profilePath + '"'),'--profile','reference-ssh') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $source = ((Control @('list')).sessions | Where-Object label -eq 'reference-ssh').id
    $null = Control @('wait-for-text','--pane',"$source",'--timeout','15','src/trace.rs')
    Open-FilePreview 'pinned on first host'
    Click 'Set as window reference'
    $null = Wait-Until 'the source preview identifies the window reference' {
        (Get-NativeTextLabels) -like "Window reference  $beforeLabel* /shell directory/config.txt"
    }
    [IO.File]::WriteAllText($beforeFile, 'changed on the first host')
    Click 'Close preview'
    Wait-PinnedReference
    $target = (Control @('open','--profile','comparison-ssh','--activate')).pane
    Wait-Focus $target
    $null = Control @('wait-for-text','--pane',"$target",'--timeout','15','src/trace.rs')
    $null = Control @('close-pane','--pane',"$source")
    $compare = 'Compare SFTP file with window reference' + [char]0x2026
    $beforeReview = [IO.File]::ReadAllText($afterWire)
    $listingTrace = Join-Path (Split-Path -Parent $afterWire) 'listing-trace'
    [IO.File]::WriteAllText($listingTrace, '')
    Run-Palette $compare -Enter
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $field = Wait-Until 'review both hosts and the original file path before comparing' {
        $path = Find-Element 'File to compare'
        if ($path -and $path.GetCurrentPattern($value).Current.Value -ceq '/shell directory/config.txt' -and
            ((Get-NativeTextLabels) -like "Reference  $beforeLabel* /shell directory/config.txt*Compare on  $afterLabel*") -and
            !(Find-Element 'Open at line')) { $path }
    }
    $field.GetCurrentPattern($value).SetValue('/shell directory/')
    $null = Wait-Until 'refuse a directory in place of the target file' {
        !(Find-Element 'Compare files' $button).Current.IsEnabled -and (Find-Element 'Include the filename')
    }
    Click 'Cancel'
    $null = Wait-Until 'cancel back to the second shell' { !(Find-Element 'File to compare') }
    if ([IO.File]::ReadAllText($afterWire) -cne $beforeReview -or [IO.File]::ReadAllText($listingTrace) -cne '') {
        throw 'Comparison draft opened a remote file or folder before confirmation'
    }
    Run-PaletteAfterDialog $compare
    Click 'Compare files'
    Wait-WindowDifference
    Click 'Close preview'
    Wait-PinnedReference
    $alternate = Join-Path (Split-Path -Parent $afterFile) 'alternate config.txt'
    [IO.File]::WriteAllText($alternate, 'different configuration path')
    Run-PaletteAfterDialog $compare
    $field = Wait-Until 'offer a comparison in the current drawer' { Find-Element 'File to compare' }
    $field.GetCurrentPattern($value).SetValue('alternate config.txt')
    Click 'Compare files'
    $null = Wait-Until 'compare the reviewed relative path with the original capture' {
        ((Get-NativeTextLabels) -like "Current preview  $afterLabel* /shell directory/alternate config.txt") -and
            (Text-In 'Text differences' 'different configuration path') -and
            (Text-In 'Text differences' 'pinned on first host')
    }
    [IO.File]::WriteAllBytes($alternate, [byte[]]@(255, 254))
    Click 'Compare again'
    $null = Wait-Until 'an unreadable target retains the previous comparison' {
        ((Get-NativeTextLabels) -like 'Showing the previous comparison.*') -and
            (Text-In 'Text differences' 'different configuration path')
    }
    [IO.File]::WriteAllText($alternate, 'deployed second version')
    Click 'Compare again'
    $null = Wait-Until 'refresh only the current file and clear the error after retry' {
        (Text-In 'Text differences' 'deployed second version') -and
            (Text-In 'Text differences' 'pinned on first host') -and
            !(Text-In 'Text differences' 'different configuration path') -and
            !((Get-NativeTextLabels) -like 'Showing the previous comparison.*')
    }
    Click 'Return to preview'
    $null = Wait-Until 'the preview follows the successful comparison' {
        Text-In 'File contents' 'deployed second version'
    }
    $wireAtDraft = [IO.File]::ReadAllText($afterWire)
    Click 'Compare with window reference'
    Click 'Use reference as draft'
    Wait-ReferenceDraft 'alternate config.txt'
    Clear-ReferenceDraft
    if ([IO.File]::ReadAllText($afterWire) -cne $wireAtDraft -or
        [IO.File]::ReadAllText($alternate) -cne 'deployed second version') {
        throw 'Preparing and discarding a draft contacted the target or changed its file'
    }
    Wait-PinnedReference
    Click 'Close files'
    $null = Wait-Until 'close the directly compared file listing' { !(Find-Element 'Close files' $button) }
    Run-Palette 'Open files here'
    Wait-PinnedReference
    Click 'config.txt'
    Invoke-SftpEntryAction ('Compare with window reference' + [char]0x2026)
    Wait-WindowDifference
    if (Text-In 'Text differences' 'captured past the preview limit') {
        throw 'The fixture did not exceed the preview line limit'
    }
    $dash = [char]0x2013
    $dot = [char]0xb7
    $null = Wait-Until 'show the first page without a backwards action' {
        (Find-Element "Changes 1$($dash)256 of 523") -and
            !(Find-Element 'Previous change page' $button).Current.IsEnabled -and
            !(Text-In 'Text differences' 'additional setting 520')
    }
    Click 'Next change page'
    $null = Wait-Until 'reach a changed line beyond the first 256' {
        (Find-Element "Changes 257$($dash)512 of 523") -and
            (Text-In 'Text differences' "+ Current line 257 $dot additional setting 254 [LF]")
    }
    Enter-Change
    $null = Wait-Until 'context starts at the current page' {
        Find-Element "257 of 523 $dot + Current line 257"
    }
    Click 'Previous change'
    $null = Wait-Until 'step across a page boundary' { Find-Element "256 of 523 $dot + Current line 256" }
    Click 'All changes'
    $null = Wait-Until 'return to the page containing the selected change' { Find-Element "Changes 1$($dash)256 of 523" }
    Click 'Last change page'
    $null = Wait-Until 'reach the final setting and stop at the page boundary' {
        (Find-Element "Changes 513$($dash)523 of 523") -and
            (Text-In 'Text differences' "+ Current line 523 $dot additional setting 520 [LF]") -and
            !(Find-Element 'Next change page' $button).Current.IsEnabled
    }
    $afterBytes = [IO.File]::ReadAllBytes($afterFile)
    $wireAtExport = [IO.File]::ReadAllText($afterWire)
    Set-ChangeFilter 'header'
    $null = Wait-Until 'unchanged context is not a match' {
        (Find-Element 'No matching changed lines') -and !(Find-Element 'Show context' $button).Current.IsEnabled
    }
    Set-ChangeFilter 'CAPTURED past the preview limit'
    $null = Wait-Until 'search scans the complete text behind clipped lines' {
        (Find-Element '1 of 523 changed lines match') -and (Text-In 'Text differences' '+ Current line 3')
    }
    Enter-Change
    $null = Wait-Until 'show the entire selected line' {
        Text-In 'Text differences' 'captured past the preview limit [LF]'
    }
    Set-ChangeFilter ''
    $null = Wait-Until 'clearing restores the last unfiltered page' { Find-Element "Changes 513$($dash)523 of 523" }
    Set-ChangeFilter 'pinned on first host'
    $null = Wait-Until 'filter to a removal before exporting both snapshots' {
        (Text-In 'Text differences' 'pinned on first host') -and !(Text-In 'Text differences' 'live on second host')
    }
    [IO.File]::WriteAllText($afterFile, 'changed on the second host')
    try {
        Click ('Save full differences' + [char]0x2026)
        Save-Comparison 'Save file comparison as text' $exported
        Click ('Save reopenable comparison' + [char]0x2026)
        Save-Comparison 'Save reopenable file comparison' $archive
    } finally {
        [IO.File]::WriteAllBytes($afterFile, $afterBytes)
    }
    $report = [IO.File]::ReadAllText($exported)
    $zone = Get-Content -LiteralPath $exported -Stream Zone.Identifier -Raw
    if (!$report.Contains("Reference  $beforeLabel") -or !$report.Contains("Current preview  $afterLabel") -or
        !$report.Contains('pinned on first host [CRLF]') -or !$report.Contains('live on second host [LF]') -or
        !$report.Contains((('x' * 2300) + 'captured past the preview limit [LF]')) -or
        $report.Contains('changed on the first host') -or $report.Contains('changed on the second host') -or
        !$zone.Contains('ZoneId=3') -or [IO.File]::ReadAllText($afterWire) -cne $wireAtExport) {
        throw 'The report did not preserve the full captured comparison and its source labels'
    }
    Click 'Return to preview'
    $null = Wait-Until 'the directly compared file is still available as a preview' {
        Text-In 'File contents' 'live on second host'
    }
    $beforeCapture = [IO.File]::ReadAllText($beforeWire)
    $afterCapture = [IO.File]::ReadAllText($afterWire)
    Click 'Compare with window reference'
    Wait-WindowDifference
    Set-ChangeFilter 'additional setting 520'
    $null = Wait-Until 'one matching line on the current host' { Find-Element '1 of 523 changed lines match' }
    Enter-Change
    Click 'Go to source line'
    $null = Wait-Until 'the line in the captured file with a way back' {
        (Find-Element 'Source line 523') -and (Find-Element 'Back to comparison' $button) -and
            (Find-Element 'additional setting 520').Current.AutomationId -eq 'sftp-preview-match-line'
    }
    Click 'Back to comparison'
    $null = Wait-Until 'restore the filtered context without contacting either host' {
        (Find-Element '1 of 523 changed lines match') -and (Find-Element 'Go to source line' $button) -and
            (Find-Element "1 of 1 $dot + Current line 523") -and
            (Text-In 'Text differences' "$([char]0x25b6) 523 $dot additional setting 520 [LF]")
    }
    if ([IO.File]::ReadAllText($beforeWire) -cne $beforeCapture -or
        [IO.File]::ReadAllText($afterWire) -cne $afterCapture) {
        throw 'Comparing the captured previews contacted SSH'
    }
    # The filter only shows a line from the target. The draft must contain the full source.
    Click 'Use reference as draft'
    Wait-ReferenceDraft
    if ([IO.File]::ReadAllText($afterWire) -cne $afterCapture) { throw 'Opening the draft contacted SSH' }
    $peerText = [Text.Encoding]::UTF8.GetString($afterBytes).Replace('live on second host', 'peer on second host')
    try {
        [IO.File]::WriteAllText($afterFile, $peerText)
        Click 'Save'
        Wait-ReferenceDraft -Conflict
        if ([IO.File]::ReadAllText($afterFile) -cne $peerText) {
            throw 'A stale reference draft replaced the concurrent edit'
        }
        Clear-ReferenceDraft
    } finally {
        [IO.File]::WriteAllBytes($afterFile, $afterBytes)
    }
    Click ('Find files' + [char]0x2026)
    Wait-PinnedReference
    $query = Wait-Until 'filename search query' { Find-Element 'Filename contains' }
    $query.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('config.txt')
    Click 'Search'
    $searchAction = 'Compare /shell directory/config.txt with window reference'
    Click $searchAction
    Wait-WindowDifference
    Click 'Close preview'
    Click 'Clear window reference'
    $null = Wait-Until 'clearing removes comparison actions and leaves the search result' {
        !(Find-Element $searchAction $button) -and
            (Find-Element 'Preview text /shell directory/config.txt' $button)
    }
    Click 'Preview text /shell directory/config.txt'
    Click 'Set as window reference'
    Click 'Compare with window reference'
    $null = Wait-Until 'comparison uses the new reference in the same preview' {
        Find-Element 'The current preview matches the reference.'
    }
    if ([IO.File]::ReadAllText($beforeWire) -cne $beforeCapture) {
        throw 'Direct comparisons read the first host again'
    }
} finally {
    Close-FixtureApp $app
}

$beforeOffline = [IO.File]::ReadAllText($beforeWire)
$afterOffline = [IO.File]::ReadAllText($afterWire)
$offlineReport = Join-Path $State 'offline differences.txt'
$app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profilePath + '"')) -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'offline-gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'offline control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = ((Control @('list')).sessions | Select-Object -First 1).id
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','lab>')
    Run-Palette ('Open saved file comparison' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Open saved file comparison'
    Enter-OpenDialogPath $dialog $archive
    $null = Wait-Until 'open the saved comparison' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-WindowDifference
    if (Find-Element 'Use reference as draft' $button) { throw 'An offline diff offered a remote edit' }
    if ((Find-Element 'Use first capture as pane text reference' $button) -or
        (Find-Element 'Use second capture as pane text reference' $button)) {
        throw 'An SFTP comparison must not offer pane reference actions'
    }
    $mark = [char]0x25b6
    $dot = [char]0xb7
    Enter-Change
    $null = Wait-Until 'the offline reference includes its unchanged header' {
        (Find-Element "1 of 523 $dot Removed line 2") -and
            (Text-In 'Text differences' "1 $dot header [CRLF]") -and
            (Text-In 'Text differences' "$mark 2 $dot pinned on first host [CRLF]") -and
            !(Find-Element 'Previous change' $button).Current.IsEnabled
    }
    Enter-Change
    $null = Wait-Until 'navigate to the other archived snapshot' {
        (Find-Element "2 of 523 $dot Added line 2") -and
            (Text-In 'Text differences' "$mark 2 $dot live on second host [LF]") -and
            !(Text-In 'Text differences' 'pinned on first host')
    }
    Click ('Save full differences' + [char]0x2026)
    Save-Comparison 'Save file comparison as text' $offlineReport
    Click 'All changes'
    Wait-WindowDifference
    Click 'Last change page'
    $null = Wait-Until 'recover the last page offline' {
        Text-In 'Text differences' "Added line 523 $dot additional setting 520 [LF]"
    }
    Click 'Previous change page'
    $null = Wait-Until 'recover a middle page offline' { Find-Element "Changes 257$($dash)512 of 523" }
    Click 'First change page'
    Wait-WindowDifference
    Set-ChangeFilter 'setting 520'
    $null = Wait-Until 'filter a reopened comparison across all pages without SSH' {
        (Find-Element '1 of 523 changed lines match') -and (Text-In 'Text differences' 'Added line 523')
    }
    Click 'Close comparison'
    $null = Wait-Until 'the offline comparison closed' { !(Find-Element 'Close comparison' $button) }
    $offlineBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($offlineReport))
    $onlineBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($exported))
    if ($offlineBytes -cne $onlineBytes -or
        [IO.File]::ReadAllText($beforeWire) -cne $beforeOffline -or
        [IO.File]::ReadAllText($afterWire) -cne $afterOffline) {
        throw 'Offline review did not reproduce the same differences without SSH'
    }
} finally {
    Close-FixtureApp $app
}

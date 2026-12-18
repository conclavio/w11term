[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_EXPORT_SMOKE_DIR = Join-Path $State 'exports'
[void][IO.Directory]::CreateDirectory($env:W11TERM_EXPORT_SMOKE_DIR)
$profiles = Join-Path $State 'profiles.json'
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$combo = [System.Windows.Automation.ControlType]::ComboBox
$value = [System.Windows.Automation.ValuePattern]::Pattern
$expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$selection = [System.Windows.Automation.SelectionPattern]::Pattern
$dot = [char]0xb7
$dash = [char]0x2013
$reference = '/shell directory/archive'
$current = '/shell directory/live'
$baseline = Join-Path $State 'folder baseline.w11folder'

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Wait-Range([int]$First, [int]$Last, [int]$Total) {
    $range = if ($Total -eq 1) { '1 difference' } else { "Showing $First$dash$Last of $Total differences" }
    $null = Wait-Until $range { Find-Element $range }
}

function Set-Query([string]$Query) {
    $field = Wait-Until 'relative path filter' { Find-Element 'Filter relative paths' $edit }
    $field.GetCurrentPattern($value).SetValue($Query)
}

function Select-DifferenceType([string]$Name) {
    $filter = 'Folder comparison filter'
    Select-NativeComboItem $filter $Name
    $null = Wait-Until "the folder comparison uses '$Name'" {
        try {
            $field = Find-Element $filter $combo
            if (!$field) { return }
            $selected = $field.GetCurrentPattern($selection).Current.GetSelection()
            if ($selected.Count -ne 1 -or $selected[0].Current.Name -cne $Name) { return }
            $popup = $field.GetCurrentPattern($expand)
            if ($popup.Current.ExpandCollapseState -eq 'Expanded') {
                $popup.Collapse()
            } else {
                return $true
            }
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            # Changing the filter can replace the popup during layout.
        }
    }
}

function File-Digest([string]$Path) {
    $hasher = [Security.Cryptography.SHA256]::Create()
    try { -join ($hasher.ComputeHash([IO.File]::ReadAllBytes($Path)) | ForEach-Object { $_.ToString('x2') }) }
    finally { $hasher.Dispose() }
}

function Test-ComparisonExport {
    $save = 'Save comparison as JSON' + [char]0x2026
    $output = Join-Path $env:W11TERM_EXPORT_SMOKE_DIR 'sftp-folder-comparison.json'
    $null = Wait-Until 'the comparison export button is visible' { Find-Element $save $button -Visible }
    Click $save
    $dialog = Wait-Until 'owned comparison Save dialog' { Find-OwnedDialog 'Save folder comparison as JSON' }
    $suggested = Get-ExportSuggestion $dialog 'sftp-folder-comparison.json'
    $null = Wait-Until 'cancel the comparison save' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'the comparison is ready to export again' {
        $item = Find-Element $save $button
        $item -and $item.Current.IsEnabled
    }
    if ([IO.File]::Exists((Join-Path $env:W11TERM_EXPORT_SMOKE_DIR $suggested))) { throw 'Cancel created a comparison export' }
    Click $save
    $dialog = Wait-Until 'owned comparison Save dialog reopened' { Find-OwnedDialog 'Save folder comparison as JSON' }
    Set-ExportFixtureName $dialog 'sftp-folder-comparison.json'
    $null = Wait-Until 'save the comparison JSON' { [FixtureDialog]::ClickButton($dialog, 1) }
    $prefix = 'Saved folder comparison to '
    $published = Wait-Until 'an export status inside the comparison dialog confirms publication' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $byId = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-folder-comparison-export-status')
        $status = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $byId)
        if ($status -and $status.Current.Name.StartsWith('Could not save folder comparison.')) {
            throw $status.Current.Name
        }
        if ($status -and $status.Current.Name.StartsWith($prefix)) {
            $status.Current.Name.Substring($prefix.Length)
        }
    }
    # The shell picker can expand a short temporary-directory path to its long spelling.
    if (![IO.File]::Exists($output) -or ![IO.File]::Exists($published)) {
        throw "Expected the saved export at '$output'. The dialog reported '$published'"
    }
    $encoding = [Text.UTF8Encoding]::new($false, $true)
    $json = [IO.File]::ReadAllText($output, $encoding)
    if ([IO.File]::ReadAllText($published, $encoding) -cne $json) {
        throw "The export status refers to a different file: '$published'"
    }
    $report = $json | ConvertFrom-Json
    $modified = $report.differences | Where-Object path -ceq 'nested/data.txt'
    $later = $report.differences | Where-Object path -ceq 'bulk-239.txt'
    $check = $report.file_verifications | Where-Object path -ceq 'same-metadata.txt'
    $matchingCheck = $report.file_verifications | Where-Object path -ceq 'same-other.txt'
    $referenceHash = File-Digest (Join-Path $fixture 'shell directory/archive/same-metadata.txt')
    $currentHash = File-Digest (Join-Path $fixture 'shell directory/live/same-metadata.txt')
    if ($report.schema_version -ne 1 -or $report.ssh.host -cne '127.0.0.1' -or $report.ssh.port -le 0 -or
        $report.ssh.user -cne 'test' -or $report.reference.path -cne $reference -or $report.reference.origin -cne 'remote' -or
        $report.current.path -cne $current -or $report.current.origin -cne 'remote' -or $report.differences.Count -ne 244 -or
        $report.counts.current_only -ne 241 -or $report.counts.needs_inspection -ne 1 -or
        $modified.change -cne 'metadata_changed' -or $modified.reference.size_bytes -ne 3 -or $modified.current.size_bytes -ne 8 -or
        $later.change -cne 'current_only' -or $null -ne $later.reference -or $later.current.kind -cne 'file' -or
        $report.file_verifications.Count -ne 2 -or $check.result -cne 'different' -or
        $check.completed_at_unix_seconds -le 0 -or $check.reference_sha256 -cne $referenceHash -or
        $check.current_sha256 -cne $currentHash -or $matchingCheck.result -cne 'match' -or
        $matchingCheck.reference_sha256 -cne $matchingCheck.current_sha256) {
        throw 'Export did not preserve the complete comparison and the pinned metadata'
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $paneId = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$paneId",'--timeout','15','src/trace.rs')
    $connection = ((Control @('list')).sessions | Where-Object id -eq $paneId).connection_generation
    Run-Palette 'Open files here'
    Click 'archive/'
    Click 'Open folder'
    Invoke-SftpFolderAction ('Set folder as comparison reference' + [char]0x2026) -Comparison
    $null = Wait-Until 'the reference inventory is captured' {
        Find-Element "Captured folder reference $dot 7 entries"
    }
    Click 'Close folder reference'
    $null = Wait-Until 'the folder reference is visible in the drawer' {
        (Find-Element "Folder reference  $reference") -and !(Find-Element 'Close folder reference' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'shell directory/archive/nested/data.txt'), 'current!', [Text.UTF8Encoding]::new($false))
    Invoke-SftpFolderAction ('Save folder reference' + [char]0x2026) -Comparison
    $dialog = Wait-OwnedDialog 'Save folder reference'
    Enter-OpenDialogPath $dialog $baseline
    $null = Wait-Until 'accept the baseline destination' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'publish the folder reference' {
        foreach ($label in Get-NativeTextLabels) {
            $prefix = 'Saved folder reference to '
            if ($label.StartsWith($prefix) -and [FixtureDialog]::SameFile($baseline, $label.Substring($prefix.Length))) {
                return $true
            }
        }
    }

    Click 'Back'
    Click 'live/'
    Click 'Open folder'
    Invoke-SftpFolderAction ('Compare folder with reference' + [char]0x2026) -Comparison
    $null = Wait-Until 'a comparison identifies both folders and the expected counts' {
        (Find-Element "Reference folder  $reference") -and (Find-Element $current) -and
            (Find-Element 'Only in reference  1') -and (Find-Element 'Only in current folder  241') -and
            (Find-Element 'File metadata changed  1') -and (Find-Element 'Needs inspection  1')
    }
    Wait-Range 1 40 244
    Click 'Next differences'
    Wait-Range 41 80 244
    Click 'Previous differences'
    Wait-Range 1 40 244
    Set-Query 'NESTED/DATA.TXT'
    Wait-Range 1 1 1
    $null = Wait-Until 'the changed nested file shows the pinned and current sizes' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $text = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
            [System.Windows.Automation.ControlType]::Text)
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $text) | Where-Object {
            $name = $_.Current.Name
            $name.StartsWith("File metadata changed $dot nested/data.txt") -and
                $name.Contains('Reference  File  3 bytes') -and $name.Contains('Current  File  8 bytes')
        }
    }
    Select-DifferenceType 'Needs inspection'
    $null = Wait-Until 'the path and change filters are intersected' {
        Find-Element 'No differences match these filters.'
    }
    Set-Query ''
    Wait-Range 1 1 1
    Select-DifferenceType 'Files with matching metadata'
    $null = Wait-Until 'the matching-files view excludes the matching directory' {
        (Find-Element "Showing 1${dash}3 of 3 files with matching metadata") -and
            (Find-Element 'Show remote entry same-metadata.txt' $button)
    }
    Set-Query 'no-such-match'
    $null = Wait-Until 'the query can hide matching files' {
        Find-Element 'No files with matching metadata fit the path filter.'
    }
    Set-Query 'SAME-METADATA'
    Click 'Compare contents of same-metadata.txt'
    Click 'Compare text'
    $null = Wait-Until 'the live text diff reads both sides with matching metadata' {
        $item = Find-Element 'Text differences'
        if ($item) {
            $contents = $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
            $contents.Contains('old') -and $contents.Contains('new')
        }
    }
    $fileArchive = Join-Path $State 'folder file differences.w11diff'
    Click ('Save reopenable comparison' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save reopenable file comparison'
    Enter-OpenDialogPath $dialog $fileArchive
    $null = Wait-Until 'confirm the file comparison archive' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the file comparison archive is saved' {
        foreach ($label in Get-NativeTextLabels) {
            $prefix = 'Saved comparison to '
            if ($label.StartsWith($prefix) -and [FixtureDialog]::SameFile($fileArchive, $label.Substring($prefix.Length))) {
                return $true
            }
        }
    }
    $fileComparison = [IO.File]::ReadAllText($fileArchive) | ConvertFrom-Json
    if ($fileComparison.before.text -cne 'old' -or $fileComparison.after.text -cne 'new' -or
        $fileComparison.before.label -cnotlike 'Live reference  test@127.0.0.1:* /shell directory/archive/same-metadata.txt' -or
        $fileComparison.after.label -cnotlike 'Current remote file  test@127.0.0.1:* /shell directory/live/same-metadata.txt') {
        throw 'The exported file comparison did not preserve both live text captures and source labels'
    }
    Click 'Back to comparison'
    $null = Wait-Until 'return from text preserves the matching-file filter and query' {
        $query = Find-Element 'Filter relative paths' $edit
        $query -and $query.GetCurrentPattern($value).Current.Value -ceq 'SAME-METADATA' -and
            (Find-Element '1 file with matching metadata')
    }
    Click 'Compare contents of same-metadata.txt'
    Click 'Compare SHA-256'
    $null = Wait-Until 'SHA-256 finds different content despite matching metadata' {
        $relative = Find-Element 'Relative file path' $edit
        $relative -and $relative.GetCurrentPattern($value).Current.Value -ceq 'same-metadata.txt' -and
            (Find-Element 'File contents differ')
    }
    Click 'Back to comparison'
    $null = Wait-Until 'return restores the matching-file filter and query' {
        $query = Find-Element 'Filter relative paths' $edit
        $query -and $query.GetCurrentPattern($value).Current.Value -ceq 'SAME-METADATA' -and
            (Find-Element '1 file with matching metadata') -and
            (Find-Element 'Last SHA-256 check found different contents')
    }
    Set-Query ''
    $null = Wait-Until 'the page batch includes all three matching rows' {
        Find-Element "Showing 1${dash}3 of 3 files with matching metadata"
    }
    $missing = Join-Path $fixture 'shell directory/live/same-missing.txt'
    [IO.File]::Delete($missing)
    Click ('Verify files on this page' + [char]0x2026)
    Click 'Start page verification'
    $null = Wait-Until 'page verification reports a match, a difference, and a failed file' {
        (Find-Element 'Page verification complete') -and
            (Find-Element 'Processed 3 of 3 files') -and
            (Find-Element "1 matched $dot 1 differed $dot 1 failed")
    }
    Click 'Back to comparison'
    $null = Wait-Until 'the batch stores its completed checks in the report' {
        (Find-Element 'Last SHA-256 check found matching contents') -and
            (Find-Element 'Last SHA-256 check found different contents')
    }
    Select-DifferenceType 'SHA-256: Contents differ'
    $null = Wait-Until 'the different-contents filter finds the verified mismatch' {
        (Find-Element '1 paired file') -and (Find-Element 'Compare contents of same-metadata.txt' $button) -and
            !(Find-Element 'Compare contents of same-other.txt' $button)
    }
    Select-DifferenceType 'SHA-256: Contents match'
    $null = Wait-Until 'the matching-contents filter finds the verified match' {
        (Find-Element '1 paired file') -and (Find-Element 'Compare contents of same-other.txt' $button) -and
            !(Find-Element 'Compare contents of same-metadata.txt' $button)
    }
    Set-Query 'SAME-'
    Select-DifferenceType 'SHA-256: Unchecked paired files'
    $null = Wait-Until 'an unsuccessful check remains in the filtered unchecked files' {
        (Find-Element '1 paired file') -and (Find-Element 'Compare contents of same-missing.txt' $button) -and
            !(Find-Element 'Compare contents of same-other.txt' $button)
    }
    Set-Query ''
    [IO.File]::WriteAllBytes($missing, [Text.Encoding]::ASCII.GetBytes('same'))
    [IO.File]::SetLastWriteTimeUtc($missing, [DateTimeOffset]::FromUnixTimeSeconds(1700000100).UtcDateTime)
    Test-ComparisonExport
    Select-DifferenceType 'Needs inspection'
    Wait-Range 1 1 1
    $hold = Join-Path $fixture 'hold-opendir'
    [IO.File]::WriteAllText($hold, "$current/nested")
    try {
        Click 'Compare again'
        $null = Wait-Until 'the refreshed comparison is scanning the directory' {
            Test-Path -LiteralPath (Join-Path $fixture 'opendir-paused')
        }
    } finally {
        [IO.File]::Delete($hold)
    }
    Wait-Range 1 1 1
    Select-DifferenceType 'Files with matching metadata'
    $null = Wait-Until 'the refreshed report has three matching files' { Find-Element "Showing 1${dash}3 of 3 files with matching metadata" }
    if (Find-Element 'Last SHA-256 check found different contents') {
        throw 'A prior check was carried into the refreshed report'
    }
    Select-DifferenceType 'All differences'
    Wait-Range 1 40 244
    Set-Query 'removed.txt'
    Wait-Range 1 1 1
    if (Find-Element 'Show remote entry removed.txt' $button) {
        throw 'The report offered to reveal a reference-only file'
    }
    Set-Query 'nested/data.txt'
    Wait-Range 1 1 1
    $remoteFile = Join-Path $fixture 'shell directory/live/nested/data.txt'
    [IO.File]::Delete($remoteFile)
    Click 'Show remote entry nested/data.txt'
    $null = Wait-Until 'a missing entry leaves the comparison open with an error' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $byId = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-comparison-reveal-status')
        $status = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $byId)
        $status -and $status.Current.Name.StartsWith('Could not show remote entry.') -and
            $status.Current.Name.Contains('The remote entry is no longer available') -and
            (Find-Element 'Close folder comparison' $button)
    }
    [IO.File]::WriteAllText($remoteFile, 'current!', [Text.UTF8Encoding]::new($false))
    Click 'Show remote entry nested/data.txt'
    $null = Wait-Until 'the drawer shows the containing folder and has the file selected' {
        $preview = Find-Element 'Selected entry actions' $button
        !(Find-Element 'Close folder comparison' $button) -and (Find-Element "$current/nested") -and
            (Find-Element 'data.txt' $button) -and $preview -and $preview.Current.IsEnabled
    }
    Click 'Back'
    $null = Wait-Until 'Back reaches the folder that was compared, with the reference still available' {
        (Find-Element $current) -and (Find-Element "Folder reference  $reference")
    }
    Invoke-SftpFolderAction 'Clear folder reference' -Comparison
    $null = Wait-Until 'comparison actions are removed' {
        !(Find-Element "Folder reference  $reference")
    }
    $missingReference = Get-SftpFolderAction ('Compare folder with reference' + [char]0x2026) -Comparison -AllowDisabled
    if ($missingReference.Current.IsEnabled) { throw 'Compare is enabled without a folder reference' }
    Press-Key 0x1b
    Press-Key 0x1b
    $session = (Control @('list')).sessions[0]
    if ($session.id -ne $paneId -or $session.connection_generation -ne $connection) {
        throw 'Comparing folders changed the SSH connection'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}

function Open-Baseline([string]$Path) {
    Invoke-SftpFolderAction ('Open saved folder reference' + [char]0x2026) -Comparison
    $dialog = Wait-OwnedDialog 'Open saved folder reference'
    Enter-OpenDialogPath $dialog $Path
    $null = Wait-Until 'accept the saved folder reference' { [FixtureDialog]::ClickButton($dialog, 1) }
}

$listingTrace = Join-Path $fixture 'listing-trace'
$referenceScans = @([IO.File]::ReadAllLines($listingTrace) -like "OPENDIR $reference*")
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'reopened-gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe on the new connection' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15','src/trace.rs')
    Run-Palette 'Open files here'
    Click 'live/'
    Click 'Open folder'
    Open-Baseline $baseline
    $label = "Saved folder reference  $reference"
    $null = Wait-Until 'loaded baseline in a new connection' { Find-Element $label }

    $bad = Join-Path $State 'invalid.w11folder'
    [IO.File]::WriteAllText($bad, 'invalid reference')
    Open-Baseline $bad
    $null = Wait-Until 'invalid archive keeps the loaded baseline' {
        (Find-Element $label) -and ((Get-NativeTextLabels) -like '*Invalid saved folder reference*')
    }

    Invoke-SftpFolderAction ('Compare folder with reference' + [char]0x2026) -Comparison
    $null = Wait-Until 'the saved reference and source are identified on the new connection' {
        (Find-Element $label) -and (Find-Element 'Compares live folder metadata with the saved reference.') -and
            ((Get-NativeTextLabels) -like 'test@127.0.0.1:*Saved *')
    }
    Wait-Range 1 40 244
    Set-Query 'nested/data.txt'
    Wait-Range 1 1 1
    $null = Wait-Until 'the saved inventory preserves the size before the old source changed' {
        foreach ($label in Get-NativeTextLabels) {
            if ($label.StartsWith("File metadata changed $dot nested/data.txt") -and
                $label.Contains('Reference  File  3 bytes') -and $label.Contains('Current  File  8 bytes')) {
                return $true
            }
        }
    }
    if ((Find-Element ('Compare file contents' + [char]0x2026) $button) -or
        (Find-Element ('Verify files on this page' + [char]0x2026) $button) -or
        (Find-Element 'Compare contents of nested/data.txt' $button)) {
        throw 'The saved metadata reference offered to verify current bytes as historical contents'
    }
    if (@([IO.File]::ReadAllLines($listingTrace) -like "OPENDIR $reference*").Count -ne $referenceScans.Count) {
        throw 'Comparing against the saved reference listed the original folder again'
    }
    Click 'Close folder comparison'
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}

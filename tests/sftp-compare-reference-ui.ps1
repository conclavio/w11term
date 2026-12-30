[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$button = [System.Windows.Automation.ControlType]::Button
$textPattern = [System.Windows.Automation.TextPattern]::Pattern
$reference = '/shell directory/archive/config.txt'
$current = '/shell directory/live/config.txt'
$identical = '/shell directory/live/matching.txt'
$referenceLabel = "Comparison reference  $reference"

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Close-Preview {
    Click 'Close preview'
    $null = Wait-Until 'the preview closed' { !(Find-Element 'Close preview' $button) }
}
function Wait-Reference {
    $null = Wait-Until 'the pinned reference path is displayed' {
        $item = Find-Element $referenceLabel
        $item -and $item.Current.AutomationId -eq 'sftp-comparison-reference'
    }
}
function Wait-Difference {
    $field = Wait-Until 'remote text differences' {
        $item = Find-Element 'Text differences'
        if ($item -and $item.Current.AutomationId -eq 'sftp-text-differences') { $item }
    }
    $lines = $field.GetCurrentPattern($textPattern).DocumentRange.GetText(-1)
    $dot = [char]0xb7
    $removed = [char]0x2212
    if (!$lines.Contains("$removed Reference line 2 $dot pinned [CRLF]") -or
            !$lines.Contains("+ Current line 2 $dot live [LF]") -or
            $lines.Contains('archive changed')) {
        throw "Changed lines were routed to the wrong snapshot or side. Displayed: $lines"
    }
    $null = Wait-Until 'comparison names both remote paths' {
        (Find-Element "Reference  $reference") -and (Find-Element "Current preview  $current")
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $paneId = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$paneId",'--timeout','15','src/trace.rs')
    $pane = (Control @('list')).sessions | Where-Object id -eq $paneId
    Run-Palette 'Open files here'
    Click 'archive/'
    Click 'Open folder'
    Click 'config.txt'
    Invoke-SftpEntryAction ('Preview text' + [char]0x2026)
    Click 'Set as comparison reference'
    Wait-Reference
    $null = Wait-Until 'pinning returns to the file list' { !(Find-Element 'Close preview' $button) }
    $archive = Join-Path $fixture 'shell directory/archive/config.txt'
    [IO.File]::WriteAllText($archive, 'archive changed', [Text.UTF8Encoding]::new($false))

    Click 'Back'
    Click 'live/'
    Click 'Open folder'
    Wait-Reference
    Click 'config.txt'
    Invoke-SftpEntryAction ('Compare selected with reference' + [char]0x2026)
    Wait-Difference
    $mark = [char]0x25b6
    $dot = [char]0xb7
    Click 'Show context'
    $null = Wait-Until 'step into the captured reference with its original line endings' {
        $field = Find-Element 'Text differences'
        if (!$field -or !(Find-Element "1 of 2 $dot $([char]0x2212) Reference line 2")) { return }
        $text = $field.GetCurrentPattern($textPattern).DocumentRange.GetText(-1)
        $text.Contains("1 $dot header [CRLF]") -and $text.Contains("$mark 2 $dot pinned [CRLF]") -and
            $text.Contains("3 $dot footer [CRLF]") -and !$text.Contains('archive changed') -and
            !(Find-Element 'Previous change' $button).Current.IsEnabled
    }
    if (Find-Element 'Go to source line' $button) { throw 'Reference line opened in the current file' }
    Click 'Next change'
    $null = Wait-Until 'step into the captured current text and stop at the last previewed change' {
        $field = Find-Element 'Text differences'
        (Find-Element "2 of 2 $dot + Current line 2") -and $field -and
            $field.GetCurrentPattern($textPattern).DocumentRange.GetText(-1).Contains("$mark 2 $dot live [LF]") -and
            !(Find-Element 'Next change' $button).Current.IsEnabled
    }
    Click 'Previous change'
    $null = Wait-Until 'go back to the first captured change' { Find-Element "1 of 2 $dot $([char]0x2212) Reference line 2" }
    Click 'All changes'
    Wait-Difference
    Click 'Return to preview'
    $null = Wait-Until 'the second file can be read in its normal preview' {
        $field = Find-Element 'File contents'
        $field -and $field.GetCurrentPattern($textPattern).DocumentRange.GetText(-1).Contains('live')
    }
    Click 'Compare with reference'
    Wait-Difference
    Click 'Return to preview'
    $livePath = Join-Path $fixture 'shell directory/live/config.txt'
    [IO.File]::WriteAllBytes($livePath, [byte[]]@(255, 254))
    Click 'Check for changes'
    $null = Wait-Until 'failed reread keeps the original preview available for retry' {
        $body = Read-NativeDocumentText (Find-Element 'File contents')
        $retry = Find-Element 'Check for changes' $button
        $body -and $body.Contains('live') -and $retry -and $retry.Current.IsEnabled -and
            ((Get-NativeTextLabels) -like 'Could not check for changes*')
    }
    [IO.File]::WriteAllText($livePath, "header`r`ndeployed`nfooter`r`n", [Text.UTF8Encoding]::new($false))
    Click 'Check for changes'
    $null = Wait-Until 'same-file comparison uses the pre-failure preview, not the pinned file' {
        $body = Read-NativeDocumentText (Find-Element 'Text differences')
        $body -and $body.Contains("$([char]0x2212) Reference line 2 $dot live [LF]") -and
            $body.Contains("+ Current line 2 $dot deployed [LF]") -and !$body.Contains('pinned') -and
            !((Get-NativeTextLabels) -like 'Could not check for changes*')
    }
    [IO.File]::WriteAllText($livePath, "header`r`nreloaded`nfooter`r`n", [Text.UTF8Encoding]::new($false))
    Click 'Since last read'
    $null = Wait-Until 'compare with the last successful read instead of the initial snapshot' {
        $body = Read-NativeDocumentText (Find-Element 'Text differences')
        $body -and $body.Contains("$([char]0x2212) Reference line 2 $dot deployed [LF]") -and
            $body.Contains("+ Current line 2 $dot reloaded [LF]") -and !$body.Contains('live')
    }
    Click 'Return to preview'
    $null = Wait-Until 'successful check updates the captured file' {
        $body = Read-NativeDocumentText (Find-Element 'File contents')
        $body -and $body.Contains('reloaded')
    }
    Click 'Compare with reference'
    $null = Wait-Until 'the pane reference is still the original archive snapshot' {
        $body = Read-NativeDocumentText (Find-Element 'Text differences')
        $body -and $body.Contains("$([char]0x2212) Reference line 2 $dot pinned [CRLF]") -and
            $body.Contains("+ Current line 2 $dot reloaded [LF]") -and (Find-Element "Reference  $reference")
    }
    if (Find-Element 'Since last read' $button) { throw 'A pane reference must remain fixed' }
    Close-Preview

    Click ('Find files' + [char]0x2026)
    Wait-Reference
    $query = Wait-Until 'filename search query' { Find-Element 'Filename contains' }
    $query.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('matching.txt')
    Click 'Search'
    $compareResult = "Compare $identical with reference"
    Click $compareResult
    $null = Wait-Until 'search result matches the pinned snapshot' {
        Find-Element 'The current preview matches the reference.'
    }
    if (Find-Element 'Show context' $button) { throw 'Identical files exposed change navigation' }
    Close-Preview
    Click 'Clear comparison reference'
    $null = Wait-Until 'clearing the reference removes comparisons but leaves results open' {
        !(Find-Element $referenceLabel) -and !(Find-Element $compareResult $button) -and
            (Find-Element "Preview text $identical" $button)
    }
    $active = (Control @('list')).sessions[0]
    if ($active.id -ne $pane.id -or $active.connection_generation -ne $pane.connection_generation) {
        throw 'Comparing remote files changed the SSH session'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}

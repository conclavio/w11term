[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $b = Find-Element $Name $button
        if ($b -and $b.Current.IsEnabled) { $b }
    })
}
function Wait-Bytes([int]$First, [int]$Last, [string]$Hex, [string]$Ascii, [switch]$Matched, [int]$Size = 515) {
    $summary = "Bytes $First" + [char]0x2013 + "$Last of $Size"
    if ($Matched) { $summary += ' ' + [char]0xb7 + ' Match at 0x' + $First.ToString('X') }
    $null = Wait-Until "$summary with selectable hex and ASCII columns" {
        if (!(Find-Element $summary)) { return }
        $dump = Find-Element 'File bytes'
        if (!$dump -or $dump.Current.AutomationId -ne 'sftp-byte-dump') { return }
        $text = Read-NativeDocumentText $dump
        if (!$text) { return }
        $lines = @($text.TrimEnd() -split '[\r\n]+')
        $row = $lines[0] -replace '[ \t]+', ' '
        $lines.Count -eq [Math]::Ceiling(($Last - $First + 1) / 8) -and
            $row -cmatch ('^0*' + $First.ToString('X8') + '\b') -and
            $row.Contains($Hex) -and $row.Contains($Ascii)
    }
    if (Find-Element 'Edit' $button) { throw 'The byte preview exposed an editor' }
}
function Set-ByteField([string]$Name, [string]$Text) {
    $field = Wait-Until "enabled '$Name' input" {
        $item = Find-Element $Name $edit
        if ($item -and $item.Current.IsEnabled) { $item }
    }
    $field.GetCurrentPattern($value).SetValue($Text)
    $null = Wait-Until "'$Text' entered in '$Name'" {
        $field = Find-Element $Name $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $Text
    }
}
function Go-Offset([string]$Offset) {
    Set-ByteField 'Byte offset' $Offset
    Click 'Go to byte offset'
}
function Wait-ComparedRows([switch]$All) {
    $null = Wait-Until "paired byte rows with absolute offsets (all: $All)" {
        $text = Read-NativeDocumentText (Find-Element 'Compared byte pages')
        if (!$text) { return }
        $rows = @($text.TrimEnd() -split '[\r\n]+' -replace '[ \t]+', ' ')
        if ($All) {
            if ($rows.Count -ne 4 -or
                $rows[0] -cne 'A 000001F3 F3 F4 F5 F6 F7 F8 F9 FA |........|' -or
                $rows[1] -cne 'B 000001F3 F3 F4 F5 F6 F7 F8 F9 FA |........|') { return }
        } elseif ($rows.Count -ne 2) { return }
        $rows[-2] -ceq 'A 000001FB FB FC FD FE FF 41 7E FF |.....A~.|' -and
            $rows[-1] -ceq 'B 000001FB FB FC FD FE FF 42 7E -- |.....B~ |'
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15','src/trace.rs')
    Run-Palette 'Open files here'
    Click 'sample.bin'
    Invoke-SftpEntryAction ('Preview bytes' + [char]0x2026)
    Wait-Bytes 0 255 '00 01 02 03 04 05 06 07' '........'
    Click 'Next byte page'
    Wait-Bytes 256 511 '00 01 02 03 04 05 06 07' '........'
    Click 'Last byte page'
    Wait-Bytes 512 514 '41 7E FF' 'A~.'
    Click 'Previous byte page'
    Wait-Bytes 256 511 '00 01 02 03 04 05 06 07' '........'
    Click 'First byte page'
    Wait-Bytes 0 255 '00 01 02 03 04 05 06 07' '........'

    Go-Offset '0x1FD'
    Wait-Bytes 509 514 'FD FE FF 41 7E FF' '...A~.'
    Go-Offset '515'
    $null = Wait-Until 'one past EOF rejected' {
        Find-Element 'Enter a decimal or 0x hexadecimal offset within this file.'
    }
    Wait-Bytes 509 514 'FD FE FF 41 7E FF' '...A~.'
    Go-Offset '65'
    Wait-Bytes 65 320 '41 42 43 44 45 46 47 48' 'ABCDEFGH'

    Click 'Search file bytes'
    Set-ByteField 'Find bytes' 'FE FF'
    Click 'Next byte match'
    Wait-Bytes 254 509 'FE FF 00 01 02 03 04 05' '........' -Matched
    Click 'Next byte match'
    Wait-Bytes 510 514 'FE FF 41 7E FF' '..A~.' -Matched
    Click 'Previous byte match'
    Wait-Bytes 254 509 'FE FF 00 01 02 03 04 05' '........' -Matched

    (Wait-CheckBox 'Find UTF-8 text' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-CheckBox 'Find UTF-8 text' ([System.Windows.Automation.ToggleState]::On)
    Set-ByteField 'Find bytes' 'A~'
    Click 'Next byte match'
    Wait-Bytes 512 514 '41 7E FF' 'A~.' -Matched
    Click 'Next byte match'
    $null = Wait-Until 'no implicit wrap at end of file' { Find-Element 'No match through the end of the file.' }
    Click 'Back to byte offsets'
    Click 'First byte page'
    Wait-Bytes 0 255 '00 01 02 03 04 05 06 07' '........'

    Go-Offset '499'
    Wait-Bytes 499 514 'F3 F4 F5 F6 F7 F8 F9 FA' '........'
    Click 'Pin byte page for this window'
    Click 'Compare pinned bytes'
    $null = Wait-Until 'pinned page matches itself' { Find-Element 'Identical byte pages' }
    Click 'Back to file bytes'
    Wait-Bytes 499 514 'F3 F4 F5 F6 F7 F8 F9 FA' '........'
    Click 'Close preview'

    Click 'changed.bin'
    Invoke-SftpEntryAction ('Preview bytes' + [char]0x2026)
    Click 'Search file bytes'
    Set-ByteField 'Find bytes' 'F3 F4 F5'
    Click 'Next byte match'
    Wait-Bytes 499 513 'F3 F4 F5 F6 F7 F8 F9 FA' '........' -Matched -Size 514
    Click 'Compare pinned bytes'
    $counts = '1 changed', '0 added', '1 removed' -join (' ' + [char]0xb7 + ' ')
    $null = Wait-Until 'changed and removed byte counts' { Find-Element $counts }
    $filter = Wait-CheckBox 'Changed byte rows only' ([System.Windows.Automation.ToggleState]::On)
    Wait-ComparedRows
    $filter.Toggle()
    Wait-ComparedRows -All
    Click 'Back to file bytes'
    Wait-Bytes 499 513 'F3 F4 F5 F6 F7 F8 F9 FA' '........' -Matched -Size 514
    $null = Wait-Until 'comparison preserves byte search' {
        $field = Find-Element 'Find bytes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'F3 F4 F5'
    }
    Click 'Clear pinned bytes'
    $null = Wait-Until 'reference released' {
        (Find-Element 'Pin byte page for this window' $button) -and !(Find-Element 'Compare pinned bytes' $button)
    }
    Click 'Close preview'

    Click ('Find files' + [char]0x2026)
    $query = Wait-Until 'filename search query' { Find-Element 'Filename contains' }
    $query.GetCurrentPattern($value).SetValue('empty.bin')
    Click 'Search'
    $searchAction = 'Preview bytes /shell directory/empty.bin'
    Click $searchAction
    $null = Wait-Until 'empty file preview' { Find-Element 'Empty file' }
    if (Find-Element 'Edit' $button) { throw 'The empty byte preview exposed an editor' }
    Click 'Close preview'
    $null = Wait-Until 'byte preview returns to search results' { Find-Element $searchAction $button }
    $current = (Control @('list')).sessions | Where-Object id -eq $pane.id
    if (!$current.active -or $current.connection_generation -ne $pane.connection_generation) {
        throw 'Byte preview changed the selected SSH connection'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}

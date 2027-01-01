[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_SFTP_PICKER_SMOKE_DIR = $State
$profiles = Join-Path $State 'profiles.json'
$config = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).profiles
$dot = ' ' + [char]0xb7 + ' '
$ellipsis = [char]0x2026
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Set-Field([string]$Name, [string]$Text) {
    $value = Wait-Until "editable '$Name'" {
        $item = Find-Element $Name $edit
        $provider = $null
        if ($item -and $item.TryGetCurrentPattern(
                [System.Windows.Automation.ValuePattern]::Pattern, [ref]$provider)) { $provider }
    }
    $value.SetValue($Text)
}

function Text-In([string]$Name, [string]$Text) {
    $item = Find-Element $Name
    if ($item) {
        $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains($Text)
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

function Remote-Path([string]$HostName) {
    Join-Path ([IO.File]::ReadAllText((Join-Path $State $HostName))) 'server.conf'
}
function Show-ComparedFile([string]$HostName) {
    $pane = ($sessions | Where-Object label -eq $HostName).id
    Click "Show in SSH Files$dot$($targets[$HostName])"
    Wait-Focus $pane
    $null = Wait-Until "file selected on $HostName without opening a preview" {
        (Find-Element 'server.conf' $button) -and (Find-Element 'Selected entry actions' $button).Current.IsEnabled -and
            !(Find-Element 'Close preview' $button)
    }
    Invoke-SftpEntryAction "Properties$ellipsis"
    $null = Wait-Until 'the compared file is the selected entry' { Text-In 'File properties' 'Path  /server.conf' }
    Click 'Close properties'
    $null = Wait-Until 'properties closed' { !(Find-Element 'Close properties' $button) }
    Click 'Close files'
    $null = Wait-Until 'file drawer closed' { !(Find-Element 'Close files' $button) }
    Run-Palette 'SSH host group'
}
function Compare-LocalText([string]$Path) {
    Invoke-NativeMenuAction 'Show comparison results' "Compare with local text file$ellipsis"
    $dialog = Wait-OwnedDialog 'Choose a local file to compare'
    $null = Wait-Until 'choose reference file' { [FixtureDialog]::SetFilename($dialog, $Path, '') }
    $null = Wait-Until 'accept reference file' { [FixtureDialog]::ClickButton($dialog, 1) }
}

$launch = @('--profiles',('"' + $profiles + '"'),'--profile','"Audit East"','--tab','"Audit West"',
    '--tab','"Audit North"','--tab','"Audit Missing"','--tab','"Audit Stale"','--tab','Witness','--cols','110','--rows','35')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $sessions = @((Control @('list')).sessions)
    $targets = @{}
    foreach ($session in $sessions) {
        $name = $session.label
        $port = $config.$name.port
        $targets[$name] = "$name$($dot)test@127.0.0.1:$port$($dot)Pane $($session.id)"
        $null = Control @('wait-for-text','--pane',"$($session.id)",'--timeout','15','ready')
    }
    Run-Palette 'SSH host group'
    Set-Field 'Group command' 'keep this draft'
    Click 'Select shown'
    foreach ($target in $targets.Values) { $null = Wait-CheckBox $target On }
    Set-Field 'Host filter' 'Audit'
    $null = Wait-Until 'filtered group' { Find-Element '1 selected host is hidden by the filter.' }
    Invoke-NativeMenuAction 'Roster actions' "Compare file$ellipsis"
    $null = Wait-Until 'review shows the filtered hosts' {
        (Find-Element 'Compare file across SSH hosts') -and (Find-Element $targets['Audit West']) -and
        (Find-Element $targets['Audit Stale']) -and !(Find-Element $targets['Witness'])
    }
    Set-Field 'Remote file path' '/etc/../server.conf'
    $null = Wait-Until 'invalid filename explained' {
        $item = Find-Element 'Compare on 5 hosts' $button
        $item -and !$item.Current.IsEnabled -and (Find-Element 'Enter an absolute path with a filename, such as /etc/hosts.')
    }
    Set-Field 'Remote file path' '/server.conf'
    $stale = $sessions | Where-Object label -eq 'Audit Stale'
    $null = Control @('send-text','--pane',"$($stale.id)",'--no-paste','--base64','BA==')
    $token = Wait-Until 'shell exits' { (Control @('events','--pane',"$($stale.id)")).restart_token }
    $null = Control @('restart','--pane',"$($stale.id)",'--exit-token',"$token")
    $null = Wait-Until 'replacement connection' {
        $current = (Control @('list')).sessions | Where-Object id -eq $stale.id
        $current.connection_generation -gt $stale.connection_generation
    }
    Click 'Compare on 5 hosts'
    $null = Wait-Until 'two versions, missing file and replaced connection' {
        (Find-Element "2 versions across 3 files$($dot)2 unavailable") -and
        (Find-Element "Version 1$dot$($targets['Audit East'])$($dot)12 bytes") -and
        (Find-Element "Version 2$dot$($targets['Audit West'])$($dot)11 bytes") -and
        (Find-Element "Version 1$dot$($targets['Audit North'])$($dot)12 bytes") -and
        (Find-Element "Unavailable$dot$($targets['Audit Stale'])$($dot)SSH connection changed")
    }
    foreach ($name in 'Audit Stale', 'Audit Missing') {
        if (Find-Element "Show in SSH Files$dot$($targets[$name])" $button) { throw "Offered a reveal for unavailable $name" }
    }
    Invoke-NativeMenuAction 'Show comparison results' 'Different from reference (1)'
    $null = Wait-Until 'show only readable hosts that differ from the reference' {
        !(Find-Element "Version 1$dot$($targets['Audit East'])$($dot)12 bytes") -and
        !(Find-Element "Unavailable$dot$($targets['Audit Stale'])$($dot)SSH connection changed") -and
        (Find-Element "Version 2$dot$($targets['Audit West'])$($dot)11 bytes") -and
        (Find-Element "2 versions across 3 files$($dot)2 unavailable")
    }
    [IO.File]::Copy((Remote-Path 'Audit East'), (Remote-Path 'Audit West'), $true)
    [IO.File]::Copy((Remote-Path 'Audit East'), (Remote-Path 'Audit Missing'))
    Show-ComparedFile 'Audit West'
    $null = Wait-Until 'return preserves the filtered report and its original snapshot' {
        (Find-Element "Version 2$dot$($targets['Audit West'])$($dot)11 bytes") -and
        !(Find-Element "Show in SSH Files$dot$($targets['Audit East'])" $button) -and
        (Find-Element 'Select only this host' $button)
    }
    Click 'View differences'
    $null = Wait-Until 'inspect the captured text after the file changes' {
        (Find-Element "Version 1$dot$($targets['Audit East'])$($dot)/server.conf") -and
        (Find-Element "Version 2$dot$($targets['Audit West'])$($dot)/server.conf") -and
        (Text-In 'Text differences' 'mode=stable') -and (Text-In 'Text differences' 'mode=debug')
    }
    Set-Field 'Filter changed lines' 'debug'
    $null = Wait-Until 'narrow the captured diff' { Find-Element '1 of 2 changed lines match' }
    Click 'Close comparison'
    $null = Wait-Until 'resume the group comparison' { !(Find-Element 'Close comparison' $button) }
    Select-NativeComboItem 'Reference host' "V2$dot$($targets['Audit West'])" -Close
    $null = Wait-Until 'report follows the new reference host' {
        (Find-Element "Version 1$dot$($targets['Audit North'])$($dot)12 bytes") -and
        !(Find-Element "Version 2$dot$($targets['Audit West'])$($dot)11 bytes")
    }
    Select-NativeComboItem 'Compare with' "V1$dot$($targets['Audit North'])" -Close
    Click 'View differences'
    $null = Wait-Until 'different pair using captured versions' {
        (Find-Element "Version 1$dot$($targets['Audit North'])$($dot)/server.conf") -and
        (Text-In 'Text differences' 'mode=debug')
    }
    $archive = Join-Path $State 'group.w11diff'
    Click "Save reopenable comparison$ellipsis"
    Save-Comparison 'Save reopenable file comparison' $archive
    $captured = [IO.File]::ReadAllText($archive) | ConvertFrom-Json
    if ($captured.before.text -cne "mode=debug`n" -or $captured.before.label -notlike '*Audit West*' -or
        $captured.after.text -cne "mode=stable`n" -or $captured.after.label -notlike '*Audit North*') {
        throw 'The exported snapshots did not preserve the selected captures'
    }
    Click 'Close comparison'
    $null = Wait-Until 'return to the report' { !(Find-Element 'Close comparison' $button) }
    $local = Join-Path $State 'approved config.txt'
    [IO.File]::WriteAllText($local, "mode=stable`n")
    Compare-LocalText $local
    $null = Wait-Until 'local reference checks the original snapshots' {
        (Find-Element "Local reference$($dot)approved config.txt") -and
        (Find-Element "2 match local file$($dot)1 different$($dot)2 unavailable")
    }
    Invoke-NativeMenuAction 'Show comparison results' 'Different from local file (1)'
    $null = Wait-Until 'only West differs from the reference' {
        $labels = (Get-NativeTextLabels) -join ' | '
        $labels.Contains("$($targets['Audit West'])$($dot)11 bytes$($dot)Differs from local file") -and
        !$labels.Contains('Matches local file') -and (Find-Element 'Select only this host' $button)
    }
    [IO.File]::WriteAllText($local, "mode=canary`n")
    Click 'View differences'
    $null = Wait-Until 'the selected file and remote content are frozen' {
        (Find-Element "Local reference$($dot)approved config.txt") -and
        (Find-Element "$($targets['Audit West'])$($dot)/server.conf") -and
        (Text-In 'Text differences' 'mode=stable') -and (Text-In 'Text differences' 'mode=debug') -and
        !(Text-In 'Text differences' 'mode=canary')
    }
    Click 'Close comparison'
    $null = Wait-Until 'return to the local check' { !(Find-Element 'Close comparison' $button) }
    $binary = Join-Path $State 'not text.bin'
    [IO.File]::WriteAllBytes($binary, [byte[]]@(65,0,66))
    Compare-LocalText $binary
    $null = Wait-Until 'binary input leaves the previous reference intact' {
        ((Get-NativeTextLabels) -join ' | ').Contains('NUL bytes') -and
        (Find-Element "2 match local file$($dot)1 different$($dot)2 unavailable")
    }
    Invoke-NativeMenuAction 'Show comparison results' "Save full report as JSON$ellipsis"
    $dialog = Wait-OwnedDialog 'Save SSH group file comparison as JSON'
    Set-ExportFixtureName $dialog 'ssh-group-files.json'
    $null = Wait-Until 'save text metadata' { [FixtureDialog]::ClickButton($dialog, 1) }
    $json = Join-Path $State 'ssh-group-files.json'
    $null = Wait-Until 'saved text comparison' { [IO.File]::Exists($json) }
    $raw = [IO.File]::ReadAllText($json)
    $report = $raw | ConvertFrom-Json
    if ($report.mode -ne 'text' -or $report.expected_sha256 -cne $report.hosts[0].current.sha256 -or
        $report.hosts[1].matches_expected -ne $false -or $report.hosts.Count -ne 5 -or
        $raw.Contains('approved config') -or $raw.Contains('mode=')) {
        throw 'Expected a digest-only report for all hosts'
    }
    $checked = & $Cli check-ssh-group-files $json | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or $checked.expectation_source -ne 'report' -or
        $checked.hosts[1].matches_expected -ne $false) { throw 'Offline text verification disagrees' }
    Invoke-NativeMenuAction 'Show comparison results' 'Clear local reference'
    $null = Wait-Until 'clearing restores the SSH pair' {
        Find-Element "2 versions across 3 files$($dot)2 unavailable"
    }
    Invoke-NativeMenuAction 'Show comparison results' 'Unavailable (2)'
    $null = Wait-Until 'unavailable hosts only' {
        (Find-Element "Unavailable$dot$($targets['Audit Stale'])$($dot)SSH connection changed") -and
        !(Find-Element "Version 1$dot$($targets['Audit North'])$($dot)12 bytes")
    }
    Click 'Select only these 2 hosts'
    $null = Wait-Until 'a reconnected pane prevents a partial selection' {
        Find-Element 'A filtered SSH connection changed or is unavailable. The roster selection was kept.'
    }
    Click 'Compare again'
    $null = Wait-Until 'refresh includes hidden hosts and retains the results filter' {
        (Find-Element "4 readable files match$($dot)1 unavailable") -and
        (Find-Element "Unavailable$dot$($targets['Audit Stale'])$($dot)SSH connection changed") -and
        !(Find-Element "Version 1$dot$($targets['Audit East'])$($dot)12 bytes$($dot)Unchanged")
    }
    Invoke-NativeMenuAction 'Show comparison results' 'All hosts (5)'
    $null = Wait-Until 'fresh read stays on reviewed connections' {
        (Find-Element "4 readable files match$($dot)1 unavailable") -and
        (Find-Element "Version 1$dot$($targets['Audit West'])$($dot)12 bytes$($dot)Changed since first check") -and
        (Find-Element "Version 1$dot$($targets['Audit East'])$($dot)12 bytes$($dot)Unchanged") -and
        (Find-Element "Version 1$dot$($targets['Audit Missing'])$($dot)12 bytes$($dot)Now readable") -and
        !(Find-Element 'View differences' $button)
    }
    Compare-LocalText $local
    $null = Wait-Until 'matching servers can all differ from the local file' {
        (Find-Element "0 match local file$($dot)4 different$($dot)1 unavailable") -and
        (Find-Element 'View differences' $button)
    }
    Select-NativeComboItem 'Compare with' "V1$dot$($targets['Audit North'])" -Close
    Click 'View differences'
    $null = Wait-Until 'inspect local comparison for any mismatched host' {
        (Find-Element "$($targets['Audit North'])$($dot)/server.conf") -and
        (Text-In 'Text differences' 'mode=canary') -and (Text-In 'Text differences' 'mode=stable')
    }
    Click 'Close comparison'
    $null = Wait-Until 'return to matching hosts' { !(Find-Element 'Close comparison' $button) }
    Invoke-NativeMenuAction 'Show comparison results' "Compare with saved report$ellipsis"
    $dialog = Wait-OwnedDialog 'Choose a saved SSH group file report'
    $null = Wait-Until 'choose the original metadata' { [FixtureDialog]::SetFilename($dialog, $json, '') }
    $null = Wait-Until 'accept the original metadata' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'saved fingerprints and a local reference stay independent' {
        $labels = (Get-NativeTextLabels) -join ' | '
        $labels.Contains("2 unchanged$($dot)1 changed$($dot)2 unverified") -and
        $labels.Contains("0 match local file$($dot)4 different$($dot)1 unavailable")
    }
    Invoke-NativeMenuAction 'Show comparison results' 'Clear local reference'
    Invoke-NativeMenuAction 'Show comparison results' 'Changed since saved report (1)'
    Click "View saved change on $($targets['Audit West'])"
    $null = Wait-Until 'inspect the saved version using only retained text' {
        (Find-Element "Matches saved version$dot$($targets['Audit West'])$($dot)/server.conf") -and
        (Find-Element "Latest check$dot$($targets['Audit West'])$($dot)/server.conf") -and
        (Text-In 'Text differences' 'mode=debug') -and (Text-In 'Text differences' 'mode=stable')
    }
    Click 'Close comparison'
    $null = Wait-Until 'return to the saved baseline' { !(Find-Element 'Close comparison' $button) }
    Invoke-NativeMenuAction 'Show comparison results' 'Unverified against saved report (2)'
    $null = Wait-Until 'the recovered host lacks a historical reading' {
        $labels = (Get-NativeTextLabels) -join ' | '
        $labels.Contains('Only readable now') -and $labels.Contains('Unavailable in both reports') -and
        !$labels.Contains('Differs from saved file')
    }
    Invoke-NativeMenuAction 'Show comparison results' 'Clear saved baseline'
    Invoke-NativeMenuAction 'Show comparison results' 'Changed since first check (2)'
    $null = Wait-Until 'the changed and newly readable files remain visible' {
        !(Find-Element "Version 1$dot$($targets['Audit East'])$($dot)12 bytes$($dot)Unchanged") -and
        (Find-Element "Version 1$dot$($targets['Audit Missing'])$($dot)12 bytes$($dot)Now readable") -and
        (Find-Element "View change on $($targets['Audit West'])" $button)
    }
    Click "View change on $($targets['Audit West'])"
    $null = Wait-Until 'same host before and after a rollout' {
        (Find-Element "First check$dot$($targets['Audit West'])$($dot)/server.conf") -and
        (Find-Element "Latest check$dot$($targets['Audit West'])$($dot)/server.conf") -and
        (Text-In 'Text differences' 'mode=debug') -and (Text-In 'Text differences' 'mode=stable')
    }
    Click 'Close comparison'
    $null = Wait-Until 'return to changes' { !(Find-Element 'Close comparison' $button) }
    $east = [IO.File]::ReadAllText((Join-Path $State 'Audit East'))
    $gate = Join-Path $east 'hold-transfer-read'
    $traces = @{}
    try {
        foreach ($name in @('Audit East', 'Audit West', 'Audit North', 'Audit Missing')) {
            $root = [IO.File]::ReadAllText((Join-Path $State $name))
            $traces[$name] = Open-PeerTraceReader (Join-Path $root 'transfer-trace')
        }
        [IO.File]::WriteAllText($gate, '')
        Click 'Compare again'
        $null = Wait-Until 'one refresh read is held while the other hosts finish' {
            foreach ($name in $traces.Keys) {
                $trace = [Text.Encoding]::UTF8.GetString((Read-PeerTrace $traces[$name]))
                if ($name -eq 'Audit East') {
                    if ($trace -notmatch '(?m)OPEN /server\.conf\r?\nREAD 0\r?\nREAD 12\s*\z') { return }
                } else {
                    $expected = if ($name -eq 'Audit Missing') { 2 } else { 3 }
                    if ([regex]::Matches($trace, '(?m)^CLOSE\r?$').Count -ne $expected) { return }
                }
            }
            return $true
        }
        Click 'Cancel comparison'
        $null = Wait-Until 'cancel keeps the last successful comparison' {
            Find-Element "4 readable files match$($dot)1 unavailable"
        }
        [IO.File]::Delete($gate)
        $null = Wait-Until 'cancelled handle closed and previous changes still available' {
            $trace = [Text.Encoding]::UTF8.GetString((Read-PeerTrace $traces['Audit East']))
            [regex]::Matches($trace, '(?m)^CLOSE\r?$').Count -eq 3 -and
                (Find-Element "View change on $($targets['Audit West'])" $button)
        }
    } finally {
        [IO.File]::Delete($gate)
        foreach ($reader in $traces.Values) { $reader.Dispose() }
    }
    Click 'Select only these 2 hosts'
    $null = Wait-CheckBox $targets['Audit West'] On
    $null = Wait-CheckBox $targets['Audit Missing'] On
    foreach ($name in @('Audit East', 'Audit North', 'Audit Stale')) {
        $null = Wait-CheckBox $targets[$name] Off
    }
    $null = Wait-Until 'the command draft stays in place' {
        $field = Find-Element 'Group command' $edit
        $field -and $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'keep this draft'
    }
    Set-Field 'Host filter' ''
    $null = Wait-CheckBox $targets['Witness'] Off
    Click 'Restore draft'
    $null = Wait-Until 'restore the original filter and previously hidden check' {
        Find-Element '1 selected host is hidden by the filter.'
    }
    Set-Field 'Host filter' ''
    foreach ($target in $targets.Values) { $null = Wait-CheckBox $target On }
    foreach ($name in @('Audit Missing', 'Audit Stale', 'Witness')) {
        (Wait-CheckBox $targets[$name] On).Toggle()
        $null = Wait-CheckBox $targets[$name] Off
    }
    [IO.File]::WriteAllText((Remote-Path 'Audit West'), "mode=debug`n")
    Invoke-NativeMenuAction 'Roster actions' "Compare file$ellipsis"
    Set-Field 'Remote file path' '/server.conf'
    (Wait-CheckBox 'Compare by SHA-256' Off).Toggle()
    $null = Wait-CheckBox 'Compare by SHA-256' On
    Click 'Compare on 3 hosts'
    Show-ComparedFile 'Audit East'
    Click 'Read text differences'
    $null = Wait-Until 'verify the text for the first distinct pair of hashes' {
        (Find-Element "$($targets['Audit East'])$($dot)/server.conf") -and
        (Find-Element "$($targets['Audit West'])$($dot)/server.conf") -and
        (Text-In 'Text differences' 'mode=stable') -and (Text-In 'Text differences' 'mode=debug')
    }
    Click 'Close comparison'
    $null = Wait-Until 'return to the digest report' { !(Find-Element 'Close comparison' $button) }
    [IO.File]::WriteAllText((Remote-Path 'Audit West'), "mode=other`n")
    Click 'Read text differences'
    $null = Wait-Until 'a same-size replacement is rejected and the report stays open' {
        ((Get-NativeTextLabels) -join ' | ').Contains('File changed since the SHA-256 check') -and
            !(Find-Element 'Close comparison' $button) -and (Find-Element 'Read text differences' $button)
    }
    [IO.File]::WriteAllText((Remote-Path 'Audit West'), "mode=debug`n")
    Select-NativeComboItem 'Reference host' "V1$dot$($targets['Audit North'])" -Close
    Click 'Read text differences'
    $null = Wait-Until 'only read the new reference and selected partner' {
        (Find-Element "$($targets['Audit North'])$($dot)/server.conf") -and
        (Find-Element "$($targets['Audit West'])$($dot)/server.conf") -and
        (Text-In 'Text differences' 'mode=stable') -and (Text-In 'Text differences' 'mode=debug')
    }
    Click 'Close comparison'
    $null = Wait-Until 'back to the digest report before replacing a login' { !(Find-Element 'Close comparison' $button) }
    $north = (Control @('list')).sessions | Where-Object label -eq 'Audit North'
    $null = Control @('disconnect-ssh-shell','--pane',"$($north.id)",'--connection-generation',"$($north.connection_generation)")
    $token = Wait-Until 'North is restartable' { (Control @('events','--pane',"$($north.id)")).restart_token }
    $null = Control @('restart','--pane',"$($north.id)",'--exit-token',"$token")
    $null = Control @('wait-ssh-connected','--pane',"$($north.id)",'--after-generation',"$($north.connection_generation)",'--timeout','15')
    Click "Show in SSH Files$dot$($targets['Audit North'])"
    $null = Wait-Until 'a replacement login cannot take over the captured file' {
        (Find-Element 'The original SSH connection is unavailable.') -and
        (Find-Element 'Read text differences' $button) -and !(Find-Element 'Close files' $button)
    }
} catch {
    $message = $_.Exception.Message + [Environment]::NewLine + $_.ScriptStackTrace
    try { $message += [Environment]::NewLine + ((Get-NativeTextLabels) -join ' | ') } catch {}
    throw $message
} finally {
    Close-FixtureApp $app
}

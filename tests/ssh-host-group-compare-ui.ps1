[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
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
    Invoke-NativeMenuAction 'Show comparison results' 'Different from reference (1)'
    $null = Wait-Until 'show only readable hosts that differ from the reference' {
        !(Find-Element "Version 1$dot$($targets['Audit East'])$($dot)12 bytes") -and
        !(Find-Element "Unavailable$dot$($targets['Audit Stale'])$($dot)SSH connection changed") -and
        (Find-Element "Version 2$dot$($targets['Audit West'])$($dot)11 bytes") -and
        (Find-Element "2 versions across 3 files$($dot)2 unavailable")
    }
    [IO.File]::Copy((Remote-Path 'Audit East'), (Remote-Path 'Audit West'), $true)
    [IO.File]::Copy((Remote-Path 'Audit East'), (Remote-Path 'Audit Missing'))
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
} catch {
    $message = $_.Exception.Message + [Environment]::NewLine + $_.ScriptStackTrace
    try { $message += [Environment]::NewLine + ((Get-NativeTextLabels) -join ' | ') } catch {}
    throw $message
} finally {
    Close-FixtureApp $app
}

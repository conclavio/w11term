param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$keymap.shortcuts.find_tab = 'F13'
$keymap.shortcuts.move_pane_to_existing_tab = 'F14'
$keymap.shortcuts.find_all_panes = 'F16'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'picker-address.txt'
$catalog = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$folder = Join-Path $State 'Picker Work'
$null = [IO.Directory]::CreateDirectory($folder)
# TEMP can contain 8.3 aliases on Windows runners. Keep the supplied cwd
# but expect the FileSystem provider's long spelling, as reported by the prompt.
$reportedFolder = (Get-Item -LiteralPath $folder).FullName
$shell = $catalog.profiles.'Palette PowerShell'
$shell | Add-Member NoteProperty powershell_integration $true
$shell | Add-Member NoteProperty cwd $folder
[IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 12))

function Report([string]$Request, [string]$Marker) {
    $null = Control @('send-text','--pane',"$ssh",'--no-paste',$Request)
    Wait-Text $ssh $Marker
}
function Pick-Folder([string]$Query, [string]$Path, [int]$Target) {
    Open-PickerQuery $Query
    $null = Wait-Until "only $Path matches" {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains($Path)
    }
    Press-Key 13
    $null = Wait-Until 'picker accepted' { !(Find-Element 'Find pane' ([System.Windows.Automation.ControlType]::Edit)) }
    Wait-Focus $Target
}
function Reject-Folder([string]$Query) {
    Open-PickerQuery $Query
    $null = Wait-Until "no result for $Query" {
        (Find-Element 'No matching panes') -and @(Get-PickerRows).Count -eq 0
    }
    Press-Key 27
    $null = Wait-Until 'picker dismissed' { !(Find-Element 'Find pane' ([System.Windows.Automation.ControlType]::Edit)) }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','144','--rows','32') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = (Wait-Until 'SSH shell' { Sessions | Where-Object ssh_transport_id -gt 0 }).id
    Wait-Text $ssh 'ready'
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Text $local 'Picker Work>'
    Wait-Focus $local
    $tabItem = [System.Windows.Automation.ControlType]::TabItem
    $dot = " $([char]0xb7) "
    $info = Sessions | Where-Object id -eq $ssh
    $null = Control @('rename-tab','--window',"$($info.window_id)",'--tab',"$($info.tab_id)",'--name','Build')
    $base = Wait-Until 'separate SSH and local folder details on the two tab headers' {
        $remote = Find-Element 'Build' $tabItem
        $shell = Find-Element 'Palette PowerShell' $tabItem
        if ($remote -and $shell -and $remote.Current.HelpText.Contains('test@127.0.0.1:') -and
            $shell.Current.HelpText.EndsWith("Folder$dot$reportedFolder", [StringComparison]::Ordinal)) { $remote.Current.HelpText }
    }
    Report 'report-current' 'current-reported'
    $null = Wait-Until 'the renamed background SSH tab shows the decoded folder' {
        (Find-Element 'Build' $tabItem).Current.HelpText -ceq "$base`nFolder$dot/srv/Pilot's Work"
    }
    Wait-Focus $local
    Open-PickerQuery '/srv/Pilot'
    $copy = Wait-Until 'an SSH result offers address copy' {
        $item = Find-Element 'Copy selected pane address' ([System.Windows.Automation.ControlType]::Button)
        if ($item -and $item.Current.IsEnabled -and @(Get-PickerRows).Count -eq 1) { $item }
    }
    Report 'report-foreign' 'foreign-reported'
    $null = Wait-Until 'a foreign-host report clears the previous folder in the background' {
        (Find-Element 'Build' $tabItem).Current.HelpText -ceq $base
    }
    Invoke-Button $copy
    $null = Wait-Until 'copy refreshes a stale result without leaving the search' {
        (Find-Element 'No matching panes') -and @(Get-PickerRows).Count -eq 0
    }
    if ([IO.File]::Exists($env:W11TERM_TEST_COPY_FILE)) { throw 'A stale folder result changed the clipboard' }
    Press-Key 27
    $null = Wait-Until 'stale search dismissed' { !(Find-Element 'Find pane' ([System.Windows.Automation.ControlType]::Edit)) }
    Reject-Folder '/srv/foreign'
    Report 'report-current-again' 'current-confirmed'
    Reject-Folder 'PowerShell /srv/'
    Wait-Focus $local
    Pick-Folder 'test@127.0.0.1 ^/srv/ Work$' "/srv/Pilot's Work" $ssh
    Pick-Folder 'ssh:here /srv/Pilot' "/srv/Pilot's Work" $ssh
    $peer = (Control @('open','--profile','palette-ssh')).pane
    Wait-Text $peer 'ready'
    Wait-Focus $ssh
    $null = Control @('focus-pane','--pane',"$peer")
    Wait-Focus $peer
    $null = Control @('focus-pane','--pane',"$ssh")
    Wait-Focus $ssh
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    Open-PickerQuery 'cwd:here'
    $field = Wait-PickerEditor 'Find pane' 'same-folder search'
    $null = Wait-Until 'only the reporting SSH pane is in this folder' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -match 'Tab 1 / pane 1'
    }
    $null = Control @('send-text','--pane',"$peer",'--no-paste','report-current')
    Wait-Text $peer 'current-reported'
    $null = Wait-Until 'another login joins the same folder without retyping' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 2 -and ($rows -join ' ') -match 'Tab 3 / pane 1'
    }
    $field.GetCurrentPattern($value).SetValue('is:recent cwd:here')
    $null = Wait-Until 'recent folder search excludes the current SSH pane' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -match 'Tab 3 / pane 1'
    }
    $null = Control @('send-text','--pane',"$peer",'--no-paste','report-foreign')
    $null = Wait-Until 'the peer leaves the recent folder results without typing' {
        (Find-Element 'No matching recent panes in this window') -and @(Get-PickerRows).Count -eq 0
    }
    $null = Control @('send-text','--pane',"$peer",'--no-paste','report-current')
    $null = Wait-Until 'the peer returns to the unchanged recent folder query' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -match 'Tab 3 / pane 1'
    }
    $field.GetCurrentPattern($value).SetValue('cwd:here ssh:here')
    $null = Wait-Until 'combining filters excludes the separate login' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -match 'Tab 1 / pane 1'
    }
    Press-Key 27
    Wait-Focus $ssh
    Press-Key 0x7d
    $field = Wait-PickerEditor 'Find destination pane' 'move to a tab in the same folder'
    $field.GetCurrentPattern($value).SetValue('cwd:here')
    $null = Wait-Until 'move excludes the source tab and unrelated PowerShell' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -match 'Tab 3 / pane 1'
    }
    Press-Key 27
    Wait-Focus $ssh
    Press-Key 0x7c
    $field = Wait-PickerEditor 'Search tabs' 'tab lookup by folder'
    $field.GetCurrentPattern($value).SetValue('cwd:here Tab 3')
    $null = Wait-Until 'same-folder tab keeps its strip number' { Find-Element 'palette-ssh    Tab 3' $button }
    Press-Key 0x73
    $field = Wait-PickerEditor 'Find pane' 'F4 preserves the folder filter'
    $null = Wait-Until 'drill down to the other login' {
        $field.GetCurrentPattern($value).Current.Value.Trim() -ceq 'cwd:here' -and
            @(Get-PickerRows).Count -eq 1 -and (Get-PickerRows) -match 'Tab 3 / pane 1'
    }
    Press-Key 27
    $field = Wait-PickerEditor 'Search tabs' 'restore the folder search'
    $null = Control @('send-text','--pane',"$peer",'--no-paste','report-foreign')
    Wait-Text $peer 'foreign-reported'
    $null = Wait-Until 'the invalidated report drops out of the restored tab query' {
        $field.GetCurrentPattern($value).Current.Value -ceq 'cwd:here Tab 3' -and
            (Find-Element 'No matching tabs in the current folder')
    }
    Press-Key 27
    Wait-Focus $ssh
    $null = Control @('send-text','--pane',"$peer",'--no-paste','report-current-again')
    Wait-Text $peer 'current-confirmed'
    $command = "'current-' + 'confirmed'" + [char]13
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($command))
    $null = Control @('send-text','--pane',"$local",'--no-paste','--base64',$encoded)
    Wait-Text $local 'current-confirmed'
    Press-Key 0x7f
    $field = Wait-PickerEditor 'Find in all panes' 'search retained text by folder'
    $field.GetCurrentPattern($value).SetValue('current-confirmed')
    $null = Wait-Until 'all three panes have the same text' { @(Get-PickerRows).Count -eq 3 }
    Select-NativeComboItem 'Pane search scope' 'This folder' -Close
    $null = Wait-Until 'only the two SSH logins are in this folder' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 2 -and $rows[0] -like "Pane $ssh *" -and $rows[1] -like "Pane $peer *"
    }
    Press-Key 0x28
    $null = Control @('send-text','--pane',"$peer",'--no-paste','nested-host')
    Wait-Text $peer 'nested-host-seen'
    Press-Key 13
    $null = Wait-Until 'a stale folder result cannot switch to a nested host' {
        Find-Element 'The match changed or the pane is unavailable. Refresh to search again.'
    }
    Wait-Focus $ssh
    Report 'report-foreign' 'foreign-reported'
    $null = Wait-Until 'the active pane loses its own directory report' {
        (Find-Element 'Build' $tabItem).Current.HelpText -ceq $base
    }
    Press-Key 0x74
    $null = Wait-Until 'F5 cannot broaden a search with a missing folder to every pane' {
        (Find-Element 'No current folder reported. Refresh or choose another scope.') -and
            @(Get-PickerRows).Count -eq 0
    }
    Report 'report-current' 'current-reported'
    $null = Wait-Until 'the active pane reports the original folder again' {
        (Find-Element 'Build' $tabItem).Current.HelpText -like "*/srv/Pilot's Work"
    }
    Press-Key 0x74
    $null = Wait-Until 'F5 searches only the remaining shell in the same folder' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like "Pane $ssh *current-confirmed*"
    }
    Press-Key 27
    Wait-Focus $ssh
    $null = Control @('close-pane','--pane',"$peer")
    Pick-Folder 'PowerShell Picker\ Work$' '\Picker Work' $local
    Pick-Folder 'cwd:here Picker\ Work$' '\Picker Work' $local
    Open-PickerQuery '/srv/Pilot'
    $null = Wait-Until 'one SSH folder before its report changes' { @(Get-PickerRows).Count -eq 1 }
    Report 'nested-host' 'nested-host-seen'
    Press-Key 13
    $null = Wait-Until 'the stale folder no longer selects a pane' {
        (Find-Element 'No matching panes') -and @(Get-PickerRows).Count -eq 0
    }
    Press-Key 27
    Wait-Focus $local
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}

param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$keymap.shortcuts.rename_tab = 'F13'
$keymap.shortcuts.rename_pane = 'F14'
$keymap.shortcuts.rename_window = 'F15'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern

# The editor can leave the UI tree before the dialog's Closed callback restores input.
function Wait-RenamedPane([int]$Pane, [string]$Name) {
    Wait-Focus $Pane
    $null = Wait-Until "terminal document for $Name" {
        Find-Element ('Terminal ' + [char]0xb7 + " $Name") ([System.Windows.Automation.ControlType]::Document)
    }
}

function Set-NameFromKey([int]$Key, [string]$Name, [string]$Text) {
    Press-Key $Key
    $field = Wait-Until "$Name from key $Key" { Find-Element $Name $edit }
    $field.GetCurrentPattern($value).SetValue($Text)
    Invoke-Button (Wait-Until "save $Name" {
        $save = Find-Element 'Save' $button
        if ($save -and $save.Current.IsEnabled) { $save }
    })
    $null = Wait-Until "closed $Name" { !(Find-Element $Name $edit) }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = Wait-Until 'initial shell' { Sessions | Where-Object label -eq 'palette-ssh' }
    Wait-Text $ssh.id 'ready'
    Set-NameFromKey 0x7d 'Pane name' 'Server'
    $null = Wait-Until 'named SSH pane' { Sessions | Where-Object pane_name -eq 'Server' }
    Wait-RenamedPane $ssh.id 'Server'
    Type-Text 'after-rename/'
    Wait-Text $ssh.id 'after-rename/'

    $local = (Control @('split-pane','--pane',"$($ssh.id)",'--profile','Palette PowerShell','--axis','columns','--activate')).pane
    Wait-Focus $local
    Wait-Text $local 'PS '
    Set-NameFromKey 0x7d 'Pane name' 'Console'
    $null = Wait-Until 'named PowerShell split' { Sessions | Where-Object pane_name -eq 'Console' }
    Set-NameFromKey 0x7c 'Tab name' 'Production'
    $null = Wait-Until 'both panes report the shared tab name' {
        @(Sessions | Where-Object tab_title -eq 'Production').Count -eq 2
    }
    Set-NameFromKey 0x7e 'Window name' 'Operations'
    $null = Wait-Until 'renamed original window' {
        (Control @('list-windows')).windows | Where-Object { $_.window_id -eq $ssh.window_id -and $_.name -ceq 'Operations' }
    }
    Run-Palette ('Rename focused pane' + [char]0x2026 + '    F14')
    $field = Wait-Until 'remapped palette action addresses the local shell' { Find-Element 'Pane name' $edit }
    if ($field.GetCurrentPattern($value).Current.Value -cne 'Console') { throw 'Palette addressed the wrong pane' }
    Invoke-Button (Wait-Until 'cancel pane rename' { Find-Element 'Cancel' $button })
    $null = Wait-Until 'rename cancelled' { !(Find-Element 'Pane name' $edit) }
    Wait-RenamedPane $local 'Console'
    Type-Line "'name-proof-' + (19 + 23)"
    try { Wait-Text $local 'name-proof-42' }
    catch { throw "$_ PowerShell screen: $((Control @('get-text','--pane',"$local")).text)" }
    $all = @(Sessions)
    if ($all.Count -ne 2 -or !($all | Where-Object { $_.id -eq $ssh.id -and $_.pane_name -ceq 'Server' }) -or
        !($all | Where-Object { $_.id -eq $local -and $_.pane_name -ceq 'Console' })) { throw 'Renaming replaced a shell' }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}

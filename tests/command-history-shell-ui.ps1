param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/directory-actions.ps1')
$env:W11TERM_COMMAND_WORK = Join-Path $State ('Project 100% ' + [char]0x96ea)
$env:W11TERM_COMMAND_LATER = Join-Path $State 'Later'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_COMMAND_WORK)
$null = [IO.Directory]::CreateDirectory($env:W11TERM_COMMAND_LATER)
[IO.File]::WriteAllText((Join-Path $env:W11TERM_COMMAND_WORK 'capture-proof'), 'original')
[IO.File]::WriteAllText((Join-Path $env:W11TERM_COMMAND_LATER 'parent-proof'), 'parent-unchanged')
$catalog = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$shell = $catalog.profiles.'Palette PowerShell'
$shell | Add-Member NoteProperty cwd $State
$shell | Add-Member NoteProperty powershell_integration $true
[IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 12))
$dot = ' ' + [char]0xb7 + ' '
$menu = 'Open shell in command directory'

function Send-ShellLine([int]$Pane, [string]$Line) {
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Line + [char]13))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$encoded)
}

function Confirm-CapturedDirectory([int]$Pane) {
    Wait-Text $Pane 'PS '
    Send-ShellLine $Pane 'if ([IO.File]::Exists([IO.Path]::Combine($PWD.ProviderPath,"capture-proof"))) { "correct-" + "folder" }'
    Wait-Text $Pane 'correct-folder'
    Wait-Focus $Pane
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile',
    'palette-ssh','--cols','144','--rows','36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = Wait-Until 'original SSH login' { Sessions | Where-Object ssh_transport_id -gt 0 }
    Wait-Text $remote.id 'history-ready'
    Run-Palette 'Command history'
    $null = Wait-Until 'foreign report is selected first' { Find-Element "Selected, other-host$($dot)exit 0" $button }
    if (Find-Element ('Set up for this SSH profile' + [char]0x2026) $button) { throw 'Populated history offered shell setup' }
    if (Find-Element $menu $button) { throw 'A foreign folder offered a new shell' }
    Invoke-Button (Wait-Until 'command with a working directory' { Find-Element "build-release$($dot)exit 0" $button })
    $null = Wait-Until 'directory at command start' {
        Find-Element "Working directory$($dot)/srv/Pilot's Work;#"
    }
    Invoke-NativeMenuAction $menu 'New tab'
    $child = Wait-DirectoryChild $remote 2 'tab'
    Wait-Text $child.id 'workspace-command-started'
    $null = Wait-Until 'the new shell shares the login' {
        (Sessions | Where-Object id -eq $child.id).ssh_transport_id -eq $remote.ssh_transport_id
    }
    $null = Control @('send-text','--pane',"$($remote.id)",'--no-paste','parent-live')
    Wait-Text $remote.id 'parent-live'
    Wait-Focus $child.id

    $pane = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Text $pane 'PS '
    Send-ShellLine $pane 'Set-Location -LiteralPath $env:W11TERM_COMMAND_WORK'
    Wait-Text $pane ('Project 100% ' + [char]0x96ea + '>')
    $later = 'Set-Location -LiteralPath $env:W11TERM_COMMAND_LATER'
    Send-ShellLine $pane $later
    Wait-Text $pane 'Later>'
    $local = Sessions | Where-Object id -eq $pane
    foreach ($axis in 'right','below') {
        Run-Palette 'Command history'
        $null = Wait-Until 'directory at the start of Set-Location, different from profile and current folder' {
            Find-Element $menu $button -Visible
        }
        $placement = if ($axis -eq 'right') { 'Split right of source pane' } else { 'Split below source pane' }
        Invoke-NativeMenuAction $menu $placement
        $split = Wait-DirectoryChild $local 4 $axis
        Confirm-CapturedDirectory $split.id
        $null = Control @('close-pane','--pane',"$($split.id)")
        Wait-Focus $pane
        # Closing a split restores selection before the full terminal grid
        # reaches ConPTY. Don't send the next line during the resize.
        $null = Wait-Until "PowerShell grid restored after closing the $axis split" {
            $parent = Sessions | Where-Object id -eq $pane
            $parent.active -and $parent.visible -and $parent.connection_generation -eq $local.connection_generation -and
                $parent.cols -eq $local.cols -and $parent.rows -eq $local.rows
        }
    }
    # From PowerShell, switch between captures without leaving the picker.
    # A previous valid selection must never supply a directory to the next row.
    $find = 'Find command history' + [char]0x2026
    $picker = 'Search commands across panes'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $ssh = $catalog.profiles.'palette-ssh'
    $source = "Pane $($remote.id)$dot$($ssh.user)@$($ssh.host):$($ssh.port)${dot}palette-ssh${dot}exit 0$dot"
    $laterRow = "Pane $pane${dot}Palette PowerShell${dot}exit 0$dot$later"
    Run-Palette $find
    foreach ($query in 'build-release','no-cwd','other-host','build-release') {
        $field = Wait-PickerEditor $picker "search for $query"
        $field.GetCurrentPattern($value).SetValue($query)
        $null = Wait-Until "shell availability for $query" {
            if (!(Find-Element "$source$query" $button) -or (Find-Element $laterRow $button)) { return }
            if ($query -eq 'build-release') { return Find-Element $menu $button -Visible }
            !(Find-Element $menu $button)
        }
    }
    Wait-Focus $pane
    Invoke-NativeMenuAction $menu 'Split right of source pane'
    $sshSplit = Wait-DirectoryChild $remote 4 'right'
    Wait-Text $sshSplit.id 'workspace-command-started'
    $null = Wait-Until 'the split reuses the selected SSH login' {
        (Sessions | Where-Object id -eq $sshSplit.id).ssh_transport_id -eq $remote.ssh_transport_id
    }

    # Search in the other direction. Replaying Set-Location would put the
    # new shell in Later, where the original file does not exist.
    Run-Palette $find
    $field = Wait-PickerEditor $picker 'search for the PowerShell directory change'
    $field.GetCurrentPattern($value).SetValue('W11TERM_COMMAND_LATER')
    $null = Wait-Until 'only the earlier directory change is selected' {
        (Find-Element $laterRow $button) -and
            !(Find-Element "${source}build-release" $button) -and (Find-Element $menu $button -Visible)
    }
    Wait-Focus $sshSplit.id
    Invoke-NativeMenuAction $menu 'New tab'
    $tab = Wait-DirectoryChild $local 5 'tab'
    Confirm-CapturedDirectory $tab.id
    $null = Control @('focus-pane','--pane',"$pane")
    Wait-Focus $pane

    # Check the completed command on the original shell even if ConPTY
    # repaints the visible rows at the end of the split transition.
    $cursor = Control @('list-commands','--pane',"$pane")
    # Read a file that only exists in Later. A runner's short TEMP path can
    # have a different spelling from the provider's expanded location.
    $probe = '[IO.File]::ReadAllText([IO.Path]::Combine($PWD.ProviderPath,''parent-proof''))'
    Send-ShellLine $pane $probe
    $result = Control @('wait-command','--pane',"$pane",'--after-id',"$($cursor.latest_id)",
        '--connection-generation',"$($local.connection_generation)",'--timeout','15','--command',$probe)
    if ($result.output_error -or ($result.output -split '\r?\n') -cnotcontains 'parent-unchanged') {
        throw "Original PowerShell directory was not preserved: $($result | ConvertTo-Json -Compress)"
    }
    Wait-Focus $pane
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}

[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$recipes = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
$before = [IO.File]::ReadAllText($recipes)
$folderAction = 'Save workspace with current folders' + [char]0x2026
# Match the long Windows paths reported by PowerShell even when TEMP uses an 8.3 alias.
$root = [IO.Path]::GetFullPath((Resolve-Path -LiteralPath $State).ProviderPath)
$env:W11TERM_REVIEW_FIRST = [IO.Path]::Combine($root, "Pilot's first folder")
$env:W11TERM_REVIEW_NEXT = [IO.Path]::Combine($root, 'Revised folder')
foreach ($path in $env:W11TERM_REVIEW_FIRST, $env:W11TERM_REVIEW_NEXT) {
    $null = [IO.Directory]::CreateDirectory($path)
}
[IO.File]::WriteAllText((Join-Path $env:W11TERM_REVIEW_FIRST 'first.txt'), 'first')
[IO.File]::WriteAllText((Join-Path $env:W11TERM_REVIEW_NEXT 'next.txt'), 'next')

function Report-Folder([string]$Request, [string]$Reply) {
    $null = Control @('send-text','--pane',"$($sourceSsh.id)",'--no-paste',$Request)
    Wait-Text $sourceSsh.id $Reply
}

function Wait-ReviewFolders([string]$Remote, [string]$Local) {
    $null = Wait-Until 'both reviewed folders in the visible summary' {
        Get-NativeTextLabels | Where-Object {
            $_ -and $_.Contains($Remote) -and $_.Contains($Local)
        }
    }
}

function Assert-ReviewedWorkspace([string]$Directory, [string]$Proof) {
    $workspace = ([IO.File]::ReadAllText($recipes) | ConvertFrom-Json).workspaces.checkpoint
    $tab = $workspace.tabs[0]
    $split = $tab.layout
    $ssh = $split.first.source.value
    $local = $split.second.source.value
    if ($workspace.tabs.Count -ne 1 -or $workspace.active_tab -ne 0 -or $tab.title -cne 'Operations' -or
        $tab.focused -ne $split.second.slot -or $split.axis -cne 'columns' -or $split.ratio -ne 0.375 -or
        $split.first.source.kind -cne 'startup' -or $ssh.connection.kind -cne 'saved_profile' -or
        $ssh.connection.value -cne 'palette-ssh' -or $ssh.launch.directory -cne $Directory -or $ssh.launch.command -or
        $split.second.source.kind -cne 'local' -or $local.name -cne 'Palette PowerShell' -or
        !$local.shell.powershell_integration -or ![IO.Path]::IsPathRooted($local.shell.cwd) -or
        ![IO.File]::Exists([IO.Path]::Combine($local.shell.cwd, $Proof))) {
        throw "Saved the wrong layout or folder snapshot: $($workspace | ConvertTo-Json -Depth 12 -Compress)"
    }
    $rows = @(Sessions)
    if ($rows.Count -ne 2 -or $sourceSsh.id -notin $rows.id -or $sourceShell.id -notin $rows.id) {
        throw 'Reviewing or saving a workspace started or replaced a shell'
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--workspace','duplicate','--cols','144','--rows','32') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $all = Wait-MixedSplit
    $sourceSsh = $all | Where-Object label -eq 'palette-ssh'
    $sourceShell = $all | Where-Object label -eq 'Palette PowerShell'
    Wait-Text $sourceSsh.id 'ready'
    Send-Remote $sourceSsh.id 'before-review/'
    Report-Folder 'report-current' 'current-reported'
    $null = Control @('wait-for-text','--pane',"$($sourceShell.id)",'--timeout','45','PS ')
    Type-Line 'Set-Location -LiteralPath $env:W11TERM_REVIEW_FIRST'
    $original = Identity $sourceShell.id 'Original' '$global:DupValue="source"; '
    Run-Palette ('Workspaces' + [char]0x2026)
    $field = Wait-ProfileControl 'Workspace name' $edit
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('checkpoint')
    $null = Wait-ProfileControl $folderAction $button -Invoke
    $null = Wait-ProfileControl 'Save reviewed workspace' $button
    Wait-ReviewFolders "/srv/Pilot's Work" $env:W11TERM_REVIEW_FIRST
    $null = Wait-ProfileControl 'Cancel' $button -Invoke
    $null = Wait-ProfileControl 'Workspace name' $edit
    if ([IO.File]::ReadAllText($recipes) -cne $before) { throw 'Cancel persisted the proposed workspace' }

    $null = Wait-ProfileControl $folderAction $button -Invoke
    $null = Wait-ProfileControl 'Save reviewed workspace' $button
    # Change both background folders after review opened. Only the next review should see them.
    Report-Folder 'login-host' 'login-host-seen'
    Report-Folder 'literal-dir' 'literal-dir-seen'
    $move = 'Set-Location -LiteralPath $env:W11TERM_REVIEW_NEXT; if ([IO.File]::Exists([IO.Path]::Combine($PWD.ProviderPath,"next.txt"))) { "moved-" + "ok" }'
    $bytes = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($move + [char]13))
    $null = Control @('send-text','--pane',"$($sourceShell.id)",'--no-paste','--base64',$bytes)
    Wait-Text $sourceShell.id 'moved-ok'
    Wait-ReviewFolders "/srv/Pilot's Work" $env:W11TERM_REVIEW_FIRST
    $null = Wait-ProfileControl 'Save reviewed workspace' $button -Invoke
    $null = Wait-Until 'first workspace saved' { Find-Element 'Saved checkpoint' }
    Assert-ReviewedWorkspace "/srv/Pilot's Work" 'first.txt'

    $null = Wait-ProfileControl $folderAction $button -Invoke
    $null = Wait-ProfileControl 'Replace saved workspace' $button
    Report-Folder 'report-current-again' 'current-confirmed'
    Wait-ReviewFolders ("/srv/Pilot's 100%2F;#" + [char]0x96ea) $env:W11TERM_REVIEW_NEXT
    Assert-ReviewedWorkspace "/srv/Pilot's Work" 'first.txt'
    $null = Wait-ProfileControl 'Replace saved workspace' $button -Invoke
    $null = Wait-Until 'replacement persisted' { Find-Element 'Updated checkpoint' }
    Assert-ReviewedWorkspace ("/srv/Pilot's 100%2F;#" + [char]0x96ea) 'next.txt'

    # If a profile is retargeted during review, confirmation must leave the saved layout alone.
    $saved = [IO.File]::ReadAllText($recipes)
    $originalProfiles = [IO.File]::ReadAllText($profiles)
    $null = Wait-ProfileControl $folderAction $button -Invoke
    $null = Wait-ProfileControl 'Replace saved workspace' $button
    Wait-ReviewFolders "/srv/Pilot's Work" $env:W11TERM_REVIEW_NEXT
    try {
        $changed = $originalProfiles | ConvertFrom-Json
        $changed.profiles.'palette-ssh'.user = 'other'
        [IO.File]::WriteAllText($profiles, ($changed | ConvertTo-Json -Depth 32))
        $null = Wait-ProfileControl 'Replace saved workspace' $button -Invoke
        $null = Wait-Until 'retargeted profile refused' {
            Get-NativeTextLabels | Where-Object { $_ -like '*Workspace startup destination has changed*' }
        }
        if ([IO.File]::ReadAllText($recipes) -cne $saved) { throw 'Changed profile overwrote a workspace' }
    } finally {
        [IO.File]::WriteAllText($profiles, $originalProfiles)
    }
    Send-Remote $sourceSsh.id 'after-save/'

    $null = Wait-ProfileControl 'Open workspace checkpoint in new tabs' $button -Invoke
    $restored = Wait-Until 'fresh mixed workspace beside both original panes' {
        $all = @(Sessions)
        $new = @($all | Where-Object tab_id -ne $sourceSsh.tab_id)
        if ($all.Count -eq 4 -and $new.Count -eq 2 -and $new[0].tab_id -eq $new[1].tab_id -and
            $sourceSsh.id -in $all.id -and $sourceShell.id -in $all.id) { $new }
    }
    $ssh = $restored | Where-Object label -eq 'palette-ssh'
    $shell = $restored | Where-Object label -eq 'Palette PowerShell'
    Wait-Focus $shell.id
    Wait-Split $shell.id $ssh.id
    Wait-Text $ssh.id 'workspace-command-started'
    Send-Remote $ssh.id 'restored/'
    Check-History $ssh.id 'restored/' 'after-save/'
    $null = Control @('wait-for-text','--pane',"$($shell.id)",'--timeout','45','PS ')
    $fresh = Identity $shell.id 'Fresh' 'if ($null -eq $global:DupValue -and [IO.File]::Exists([IO.Path]::Combine($PWD.ProviderPath,"next.txt"))) { $global:DupValue="fresh" } else { $global:DupValue="wrong" }; '
    if ($fresh[1].Value -eq $original[1].Value -or $fresh[2].Value -ne 'fresh') {
        throw 'Restoring did not start a fresh PowerShell in the reviewed folder'
    }
} finally {
    Close-FixtureApp $app
}

[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
# Windows PowerShell can keep a short user name in the runner's TEMP path
# while .NET expands it when resolving a child. Normalize both sides with .NET.
$sandbox = [IO.Path]::GetFullPath((Resolve-Path -LiteralPath $State).ProviderPath).TrimEnd('\')
$env:W11TERM_HISTORY_CWD = [IO.Path]::Combine($sandbox, 'HistoryNeedle64 project')
$null = [IO.Directory]::CreateDirectory($env:W11TERM_HISTORY_CWD)
[IO.File]::WriteAllText((Join-Path $env:W11TERM_HISTORY_CWD 'proof.txt'), 'expected folder')
$verify = 'if (![IO.File]::Exists([IO.Path]::Combine($PWD.ProviderPath,"proof.txt"))) { $global:DupValue="wrong" }; '

function Open-FolderHistory([string]$Kind, [string]$Query, [switch]$Disabled) {
    Run-Palette ('Recently closed ' + $Kind + [char]0x2026)
    $field = Wait-PickerEditor "Search closed $Kind" 'recent history'
    $action = if ($Kind -eq 'tabs') { 'Reopen in last folders' } else { 'Reopen in last folder' }
    if ($Query) {
        $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
        $value.SetValue('nosuchfolder9342')
        $null = Wait-Until 'history filtered to no matches' { Find-Element "No matching closed $Kind" }
        $value.SetValue($Query)
    }
    Wait-Until "$action for '$Query'" {
        $row = Find-Element $action $button -Visible
        if ($row -and $row.Current.IsEnabled -eq (!$Disabled)) { $row }
    }
}

function Report-Folder([int]$Pane, [string]$Request, [string]$Reply) {
    $null = Control @('send-text','--pane',"$Pane",'--no-paste',$Request)
    Wait-Text $Pane $Reply
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--workspace','duplicate','--cols','144','--rows','32') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $all = Wait-MixedSplit
    $sourceSsh = $all | Where-Object label -eq 'palette-ssh'
    $sourceShell = $all | Where-Object label -eq 'Palette PowerShell'
    Wait-Text $sourceSsh.id 'ready'
    $null = Control @('wait-for-text','--pane',"$($sourceShell.id)",'--timeout','45','PS ')
    Type-Line 'Set-Location -LiteralPath $env:W11TERM_HISTORY_CWD'
    $original = Identity $sourceShell.id 'Original' ('$global:DupValue="source"; ' + $verify)
    if ($original[2].Value -ne 'source') { throw 'PowerShell did not enter the test folder' }
    Send-Remote $sourceSsh.id 'before-close/'
    Report-Folder $sourceSsh.id 'report-current' 'current-reported'
    $null = Control @('close-pane','--pane',"$($sourceSsh.id)")
    $null = Wait-Until 'only the original PowerShell remains' { @(Sessions).Count -eq 1 }
    Invoke-Button (Open-FolderHistory 'panes' 'pilot')
    $pane = Wait-Until 'fresh SSH rejoined the surviving tab' {
        $row = Sessions | Where-Object label -eq 'palette-ssh'
        if ($row.active -and $row.id -ne $sourceSsh.id -and $row.tab_id -eq $sourceShell.tab_id) { $row }
    }
    Wait-Split $sourceShell.id $pane.id
    Wait-Text $pane.id 'workspace-command-started'
    Send-Remote $pane.id 'pane-restored/'
    Check-History $pane.id 'pane-restored/' 'before-close/'
    # A new report must supersede the SSH directory used to reopen this pane.
    Report-Folder $pane.id 'login-host' 'login-host-seen'
    Report-Folder $pane.id 'literal-dir' 'literal-dir-seen'
    Press-Key 0x71 # F2 moves right to the surviving shell.
    Wait-Focus $sourceShell.id
    $retained = Identity $sourceShell.id 'Retained' $verify
    if ($retained[1].Value -ne $original[1].Value -or $retained[2].Value -ne 'source') {
        throw 'Reopening the SSH pane replaced or moved the neighboring shell'
    }

    $neighbor = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $neighbor
    Press-Key 0x77 # F8 selects Operations.
    Wait-Focus $sourceShell.id
    Press-Key 0x79 # F10 closes the mixed tab.
    Wait-Focus $neighbor
    $missing = [IO.Path]::Combine($sandbox, 'moved')
    foreach ($folder in @($env:W11TERM_HISTORY_CWD, $missing)) {
        if ([IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($folder)) -ne $sandbox) {
            throw 'Unexpected folder outside the temporary fixture'
        }
    }
    $null = Wait-Until 'the closed PowerShell releases its working directory' {
        try {
            [IO.Directory]::Move($env:W11TERM_HISTORY_CWD, $missing)
            return $true
        } catch [IO.IOException] { return $false }
    }
    Invoke-Button (Open-FolderHistory 'tabs' 'HistoryNeedle64')
    $errorName = Wait-Until 'missing working directory error' {
        Get-PickerRows 'Local working directory is unavailable.*HistoryNeedle64'
    }
    Invoke-Button (Find-Element $errorName $button)
    if (@(Sessions).Count -ne 1) { throw 'Missing folder caused a partial launch' }
    [IO.Directory]::Move($missing, $env:W11TERM_HISTORY_CWD)
    Invoke-Button (Open-FolderHistory 'tabs' 'HistoryNeedle64')
    $split = Wait-Until 'the retained history entry reopens as two fresh panes' {
        $rows = @(Sessions)
        $new = @($rows | Where-Object tab_title -ceq 'Operations')
        if ($rows.Count -eq 3 -and $neighbor -in $rows.id -and $new.Count -eq 2 -and
            $new[0].tab_id -eq $new[1].tab_id -and $pane.id -notin $new.id -and
            $sourceShell.id -notin $new.id) { $new }
    }
    $ssh = $split | Where-Object label -eq 'palette-ssh'
    $shell = $split | Where-Object label -eq 'Palette PowerShell'
    Wait-Focus $shell.id
    Wait-Split $shell.id $ssh.id
    Wait-Text $ssh.id 'workspace-command-started'
    Send-Remote $ssh.id 'tab-restored/'
    Check-History $ssh.id 'tab-restored/' 'pane-restored/'
    $null = Control @('wait-for-text','--pane',"$($shell.id)",'--timeout','45','PS ')
    $fresh = Identity $shell.id 'Fresh' ('if ($null -eq $global:DupValue) { $global:DupValue="fresh" }; ' + $verify)
    if ($fresh[2].Value -ne 'fresh') { throw 'PowerShell did not start fresh in the last folder' }

    # A provider without a filesystem path must clear the previous report.
    Type-Line 'Set-Location -LiteralPath Env:'
    Wait-Text $shell.id 'PS Env:'
    $null = Control @('close-pane','--pane',"$($shell.id)")
    Wait-Focus $ssh.id
    $null = Open-FolderHistory 'panes' -Disabled
    Press-Key 27
} finally {
    Close-FixtureApp $app
}

[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$action = 'Duplicate tab layout in current folders'
$env:W11TERM_DUP_CWD = Join-Path $State ('Pilot''s 100% [build] ' + [char]0x96ea)
$null = [IO.Directory]::CreateDirectory($env:W11TERM_DUP_CWD)
$env:W11TERM_DUP_PROOF = [guid]::NewGuid().ToString('N')
[IO.File]::WriteAllText((Join-Path $env:W11TERM_DUP_CWD $env:W11TERM_DUP_PROOF), 'expected folder')
# Check the actual working directory without depending on short/long Windows temp paths.
$verify = 'if (![IO.File]::Exists([IO.Path]::Combine($PWD.ProviderPath,$env:W11TERM_DUP_PROOF))) { $global:DupValue="wrong" }; '
$change = 'Set-Location -LiteralPath $env:W11TERM_DUP_CWD; '

function Check-MissingFolder([string]$Label) {
    $field = Open-Palette $action
    $query = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $query.SetValue('Duplicate tab layout')
    $null = Wait-Until 'ordinary Duplicate remains available' {
        (Find-Element 'Duplicate tab layout' $button).Current.IsEnabled
    }
    $query.SetValue($action)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $buttons = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
    $null = Wait-Until "disabled action explains the missing folder for $Label" {
        try {
            foreach ($row in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons)) {
                $item = $row.Current
                if (!$item.IsEnabled -and $item.Name.StartsWith($action + ':')) {
                    $reason = $item.Name.Substring($action.Length + 1)
                    if ($reason.Contains($Label) -and $reason -like '*current folder*') { return $true }
                }
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    Press-Key 13 # A disabled exact match must not launch even the first, valid pane.
    if (!(Find-Element 'Search commands')) { throw 'Enter executed an incomplete layout' }
    Press-Key 27
    $null = Wait-Until 'command palette closed' { !(Find-Element 'Search commands') }
    Wait-Zoom $sourceShell.id $sourceSsh.id
    if (@(Sessions).Count -ne 2) { throw 'A missing folder caused a partial launch' }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--workspace','duplicate','--cols','144','--rows','32') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $all = Wait-Until 'asymmetric SSH and PowerShell split' {
        $rows = @(Sessions)
        $a = $rows | Where-Object label -eq 'palette-ssh'
        $b = $rows | Where-Object label -eq 'Palette PowerShell'
        if ($rows.Count -eq 2 -and $a.visible -and $b.active -and $a.tab_id -eq $b.tab_id -and
            $a.rows -eq $b.rows -and $b.cols -gt $a.cols -and
            [Math]::Abs($a.cols / ($a.cols + $b.cols) - 0.375) -lt 0.03) { $rows }
    }
    $sourceSsh = $all | Where-Object label -eq 'palette-ssh'
    $sourceShell = $all | Where-Object label -eq 'Palette PowerShell'
    Wait-Text $sourceSsh.id 'ready'
    Send-Remote $sourceSsh.id 'source-before/'
    $null = Control @('wait-for-text','--pane',"$($sourceShell.id)",'--timeout','45','PS ')
    Press-Key 0x75 # F6 hides the SSH pane, which still needs its own folder.
    Wait-Zoom $sourceShell.id $sourceSsh.id
    $original = Identity $sourceShell.id 'Original' ($change + '$global:DupValue="source"; ' + $verify)
    if ($original[2].Value -cne 'source') { throw 'Source PowerShell did not enter the test folder' }
    $sourcePid = $original[1].Value
    Check-MissingFolder $sourceSsh.label

    $null = Control @('send-text','--pane',"$($sourceSsh.id)",'--no-paste','report-current')
    Wait-Text $sourceSsh.id 'current-reported'
    Type-Line 'Set-Location -LiteralPath Env:'
    Wait-Text $sourceShell.id 'PS Env:'
    Check-MissingFolder $sourceShell.label
    $restored = Identity $sourceShell.id 'Restored' ($change + $verify)
    if ($restored[1].Value -ne $sourcePid -or $restored[2].Value -cne 'source') {
        throw 'Refused duplication changed the source shell'
    }

    Run-Palette $action
    $copied = Wait-Until 'one new named tab with two fresh panes in the same window' {
        $rows = @(Sessions)
        $new = @($rows | Where-Object tab_id -ne $sourceSsh.tab_id)
        if ($rows.Count -eq 4 -and @($rows.id | Sort-Object -Unique).Count -eq 4 -and
            $new.Count -eq 2 -and @($new.tab_id | Sort-Object -Unique).Count -eq 1 -and
            @($rows | Where-Object { $_.window_id -ne $sourceSsh.window_id -or $_.tab_title -cne 'Operations' }).Count -eq 0) { $new }
    }
    $copySsh = $copied | Where-Object label -eq 'palette-ssh'
    $copyShell = $copied | Where-Object label -eq 'Palette PowerShell'
    if (!$copySsh -or !$copyShell) { throw 'The folder override lost a profile' }
    Wait-Zoom $copyShell.id $copySsh.id
    Wait-Text $copySsh.id 'workspace-command-started'
    $null = Control @('wait-for-text','--pane',"$($copyShell.id)",'--timeout','45','PS ')
    $fresh = Identity $copyShell.id 'Fresh' ('if ($null -eq $global:DupValue) { $global:DupValue="copy" }; ' + $verify)
    if ($fresh[1].Value -eq $sourcePid -or $fresh[2].Value -cne 'copy') {
        throw 'PowerShell did not open a fresh process in the reported folder'
    }
    Press-Key 0x75 # Restore the duplicate split and check both leaf positions.
    Wait-Split $copyShell.id $copySsh.id
    Press-Key 0x73 # F4 focuses the left neighbor.
    Wait-Focus $copySsh.id
    Send-Remote $copySsh.id 'copy-live/'
    Check-History $copySsh.id 'copy-live/' 'source-before/'
    Press-Key 0x77 # F8 returns to the original, still zoomed.
    Wait-Zoom $sourceShell.id $sourceSsh.id
    $retained = Identity $sourceShell.id 'Retained' $verify
    if ($retained[1].Value -ne $sourcePid -or $retained[2].Value -cne 'source') {
        throw 'Duplicating affected the original PowerShell process or folder'
    }
    Send-Remote $sourceSsh.id 'source-after/'
    Check-History $sourceSsh.id 'source-after/' 'copy-live/'
} finally {
    Close-FixtureApp $app
}

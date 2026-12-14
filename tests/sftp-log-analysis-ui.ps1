param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'transfer-trace'
$review = 'Explain log entry with OpenRouter' + [char]0x2026
function Send-ReviewedLog([int]$Index) {
    if ($Index -eq 0) { Click 'Review OpenRouter request' } else { Click 'Review follow-up' }
    $null = Wait-Until 'review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State "approved-$Index"), 'yes')
    Click 'Send reviewed request'
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $pane = (Control @('list')).sessions[0]
    Wait-Text $pane.id 'src/trace.rs'
    Invoke-NativeMenuAction 'Tab menu' 'Open files here' -Submenu 'Panes'
    Click 'private-source.log'
    Invoke-SftpEntryAction ('Open full log' + [char]0x2026)
    $null = Wait-Until 'indexed SFTP document' { Find-Element 'Log lines' }
    if (Find-Element $review $button) { throw 'No selection yet' }
    Set-Field 'Find in log snapshot' 'late failure'
    Submit-LogField 'Find in log snapshot'
    Click $review
    $null = Wait-Until 'late match survived the switch from SFTP into an indexed local review' {
        $field = Find-Element 'OpenRouter request preview' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -like '*SFTP log snapshot*Selected log line 11*late failure*' -and
            (Find-Element 'Showing line 11') -and !(Find-Element 'Close log' $button)
    }
    $before = [IO.File]::ReadAllText($trace)
    if ($before -notmatch 'READ 0') { throw 'The SFTP fixture did not record the original read' }
    [IO.File]::WriteAllText((Join-Path $fixture 'shell directory/private-source.log'), 'rotated')
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Send-ReviewedLog 0
    $null = Wait-Until 'review cites a supplied SFTP row' { Find-Element 'Cited evidence' }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect log line 10'
    $null = Wait-Until 'previous row opens locally' { Find-Element 'Showing line 10' }
    Set-Field 'Log line number' '93'
    Click 'Go to line'
    Set-Field 'Ask a follow-up' 'What about this line?'
    $null = Control @('focus-pane','--pane',"$($pane.id)")
    Wait-Focus $pane.id
    $null = Wait-Until 'the SSH tab is free of the analysis sidebar' {
        !(Find-Element 'Log line number') -and !(Find-Element 'Close source log' $button)
    }
    Press-Key 0x78 # F9 returns to the analysis tab
    $null = Wait-Until 'the indexed position and draft survived the tab switch' {
        $field = Find-Element 'Ask a follow-up' $edit
        (Find-Element 'Showing line 93') -and $field -and
            $field.GetCurrentPattern($value).Current.Value -ceq 'What about this line?'
    }
    Click 'Attach log line 93 to follow-up'
    Send-ReviewedLog 1
    $null = Wait-Until 'follow-up links both reviewed excerpts' {
        (Find-Element 'Inspect log line 93' $button) -and (Find-Element 'Inspect log line 11' $button)
    }
    Click 'Inspect log line 11'
    $null = Wait-Until 'jump back across local pages' { Find-Element 'Showing line 11' }
    if ([IO.File]::ReadAllText($trace) -cne $before) { throw 'The review started another SFTP operation' }
    Click 'Close source log'
    $null = Wait-Until 'closing the local source preserves the conversation' {
        !(Find-Element 'Log line number') -and !(Find-Element 'Cited evidence') -and (Find-Element 'Ask a follow-up' $edit)
    }
    $null = Control @('focus-pane','--pane',"$($pane.id)")
    Wait-Focus $pane.id
    Press-Key 0x78
    $null = Wait-Until 'the explicitly closed source stays closed upon return' {
        (Find-Element 'Ask a follow-up' $edit) -and !(Find-Element 'Log line number') -and !(Find-Element 'Cited evidence')
    }
} finally { Close-FixtureApp $app }

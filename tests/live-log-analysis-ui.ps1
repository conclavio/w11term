param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$peer = [IO.File]::ReadAllText((Join-Path $State 'peer'))
$wire = Join-Path $peer 'keyboard-input.bin'
$collectHealth = Test-Path (Join-Path $State 'collect-health')

function Add-JournalHealth {
    Set-Field 'Question or context (optional)' 'Is pressure related to this entry?'
    Click 'Collect SSH Health'
    $null = Wait-Until 'a separate Health reading is local before the first log request' {
        (Find-Element '1 result') -and (Find-Element 'Include scratchpad results' $button) -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Include scratchpad results'
    $reading = Wait-Until 'an editable Health reading accompanies the journal' {
        $t = Read-AnalysisField 'Scratchpad results'
        if ($t.Contains('SSH Health snapshot') -and $t.Contains('7.25')) { $t }
    }
    Set-Field 'Scratchpad results' ($reading.Replace('7.25', '[masked load]'))
    Click 'Edit log excerpt'
    $null = Wait-Until 'the journal excerpt can still be edited separately' {
        (Read-AnalysisField 'OpenRouter request preview').Contains('Selected log line 2') -and
            (Find-Element 'Showing line 3') -and (Find-Element 'Edit scratchpad results' $button)
    }
    Click 'Edit scratchpad results'
    $null = Wait-Until 'the Health edit survives switching back from the log' {
        (Read-AnalysisField 'Scratchpad results').Contains('[masked load]')
    }
}

function Attach-ReviewedCommand {
    Click 'Review command'
    $null = Wait-Until 'target is the original SSH peer' {
        (Get-NativeTextLabels) -like "Pane $remote *127.0.0.1:*"
    }
    if ((Get-Item -LiteralPath $wire).Length) { throw 'Input before insert approval' }
    Click 'Insert without Enter'
    Wait-Focus $remote
    $null = Wait-Until 'one bracketed line without Enter' {
        [IO.File]::ReadAllText($wire) -ceq "$([char]27)[200~uptime$([char]27)[201~"
    }
    # Only the operator sends Enter. The SSH fixture returns a canned OSC 133 result.
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64','DQ==')
    Wait-Text $remote 'after-review$'
    Press-Key 0x78
    Click 'Attach reviewed result'
    $null = Wait-Until 'the reviewed shell output and the selected journal entry stay distinct' {
        $field = Find-Element 'OpenRouter request preview' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value.Contains('fixture uptime report') -and
            (Find-Element 'Showing line 3') -and !(Find-Element 'Send reviewed request' $button)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $remote = (Control @('list')).sessions[0].id
    $login = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Wait-Text $remote 'journal$'
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click 'Systemd services'
    Click 'System journal'
    Set-Field 'Log line number' '2'
    Click 'Go to line'
    Click ('Explain log entry with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'live source available in analysis without the remote tools' {
        $preview = Find-Element 'OpenRouter request preview' $edit
        $preview -and $preview.GetCurrentPattern($value).Current.Value -like '*System journal*Selected log line 2*2: second event*' -and
            (Find-Element 'Close source log' $button) -and !(Find-Element 'Follow log' $button)
    }
    Set-Field 'Log line number' '3'
    Click 'Go to line'
    $null = Wait-Until 'navigating cached journal rows leaves the original request alone' {
        $preview = Find-Element 'OpenRouter request preview' $edit
        (Find-Element 'Showing line 3') -and $preview.GetCurrentPattern($value).Current.Value.Contains('Selected log line 2')
    }
    if ($collectHealth) { Add-JournalHealth }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'preview ready for explicit approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), 'yes')
    Click 'Send reviewed request'
    if ($collectHealth) {
        $null = Wait-Until 'Health evidence received without touching the SSH shell' {
            (Find-Element 'Health received') -and (Find-Element 'Showing line 3') -and
                (Find-Element 'Ask a follow-up' $edit)
        }
    } else {
        Attach-ReviewedCommand
    }
    Set-Field 'Ask a follow-up' 'Does that explain it?'
    Click 'Review follow-up'
    $null = Wait-Until 'attachment needs a new send approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-1'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'back to the journal after the follow-up' {
        (Find-Element 'Follow-up received') -and (Find-Element 'Attach log line 3 to follow-up' $button)
    }
    Click 'Close source log'
    $null = Wait-Until 'the detached draft is still editable' {
        !(Find-Element 'Log line number') -and (Find-Element 'Ask a follow-up' $edit)
    }
    # Even on a connected pane, a file opened from disk has no shell of its own.
    Click "Go to source pane $remote"
    Wait-Focus $remote
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $file = Join-Path $State 'offline.txt'
    [IO.File]::WriteAllText($file, "w11term SSH log snapshot`nSSH test@example:2222`nSystem journal`nRetained live output`nOriginal log timestamps`n2 earlier live lines dropped`n`noffline record`n")
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$file,'--line','3')
    Click ('Explain log entry with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'new offline analysis over the original connected pane' {
        $field = Find-Element 'OpenRouter request preview' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value.Contains('3: offline record')
    }
    if (Find-Element "Go to source pane $remote" $button) { throw 'A saved journal inherited the live SSH target' }
    foreach ($action in 'Collect SSH Health', 'Collect shell output', 'New SSH scratchpad check') {
        if (Find-Element $action $button) { throw "Saved log offered $action on the underlying SSH session" }
    }
    if ((Control @('wait-ssh-connected','--pane',"$remote",'--timeout','3')).connection_generation -ne $login.connection_generation) {
        throw 'Review changed the SSH connection'
    }
} finally { Close-FixtureApp $app }

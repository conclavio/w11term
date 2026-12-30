param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/log-snapshot.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$log = Join-Path $State 'private-reader.txt'
$preview = 'OpenRouter request preview'
$attach = 'Attach full log entry to follow-up'

function Invoke-ReaderAction([string]$Name) {
    $null = Wait-Until "invoke '$Name' in the detached reader" {
        try {
            $action = Find-ReaderItem $Name
            if (!$action -or !$action.Current.IsEnabled) { return }
            Invoke-Button $action
            $true
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Send-ApprovedDraft([int]$Index) {
    $null = Wait-Until 'explicit approval available' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State "approved-$Index"), 'yes')
    Click 'Send reviewed request'
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log',('"' + $log + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-ProfileControl 'Pop out log snapshot' $button -Invoke
    $reader = Wait-LogSnapshot '*' 'started private-id'
    try {
        $readerWindow = [IntPtr]$reader.Current.NativeWindowHandle
        Invoke-ReaderAction '1002'
        Invoke-ReaderAction ('Explain full log entry' + [char]0x2026)
        $null = Wait-Until 'the original entry is editable before submission' {
            (Read-AnalysisField $preview).EndsWith('1002: started private-id') -and
                !(Find-Element 'Send reviewed request' $button)
        }
        Set-MaskedKey
        Click 'Save OpenRouter key'
        $null = Wait-Until 'protected fixture key saved' { Find-Element 'OpenRouter API key saved' }
        Set-Field 'OpenRouter model ID' 'fixture/model'
        Set-Field 'Question or context (optional)' 'What started?'
        Click ('Redact text' + [char]0x2026)
        Set-Field 'Text to redact' 'private-id'
        Click 'Replace all'
        $null = Wait-Until 'the original identifier is redacted' {
            (Read-AnalysisField $preview).EndsWith('1002: started [redacted]')
        }
        Click 'Review OpenRouter request'
        Send-ApprovedDraft 0
        $null = Wait-Until 'first reply allows a follow-up' {
            (Find-Element 'First entry received') -and (Find-Element 'Ask a follow-up' $edit)
        }

        Set-Field 'Ask a follow-up' 'Did it finish?'
        Click 'Review follow-up'
        $null = Wait-Until 'plain follow-up awaits approval' { Find-Element 'Send reviewed request' $button }
        Invoke-ReaderAction 'Back to log'
        Invoke-ReaderAction '1003'
        Invoke-ReaderAction $attach
        $null = Wait-Until 'the complete second entry preserves the question and invalidates approval' {
            $text = Read-AnalysisField $preview
            $text.Contains('1003: completed ') -and $text.EndsWith(' retained tail') -and
                $text -notmatch 'private-|1002:|example:2222|System journal' -and
                (Read-AnalysisField 'Ask a follow-up') -ceq 'Did it finish?' -and
                !(Find-Element 'Send reviewed request' $button)
        }
        Click 'Review follow-up'
        Send-ApprovedDraft 1
        $null = Wait-Until 'second reply arrived in the same conversation' {
            (Find-Element 'Cited evidence') -and (Find-Element 'Ask a follow-up' $edit)
        }
        Set-NativeExpansion 'Cited evidence' $true
        $null = Wait-Until 'only the two distinct approved entries are linked' {
            (Find-Element ('Cited evidence ' + [char]0xb7 + ' 2')) -and
                (Find-Element 'Inspect log line 1002' $button) -and (Find-Element 'Inspect log line 1003' $button) -and
                !(Find-Element 'Inspect log line 1004' $button) -and !(Find-Element 'Inspect log line 9999' $button)
        }

        Set-Field 'Ask a follow-up' 'Keep this draft'
        Invoke-ReaderAction 'Back to log'
        Invoke-ReaderAction '1004'
        $null = Wait-Until 'the detached reader has moved to an unreviewed entry' {
            (Find-ReaderItem 'Line 1004') -and (Read-DisplayedHealthLog $readerWindow) -like '*private-neighbor after*'
        }
        Click 'Inspect log line 1003'
        $null = Wait-Until 'the follow-up citation restores the full entry in the original reader' {
            (Find-ReaderItem 'Line 1003') -and (Read-DisplayedHealthLog $readerWindow) -like '*completed *retained tail*'
        }
        Click 'Inspect log line 1002'
        $null = Wait-Until 'the initial citation shows the local original while preserving the draft' {
            (Find-ReaderItem 'Line 1002') -and (Read-DisplayedHealthLog $readerWindow) -like '*started private-id*' -and
                (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this draft' -and
                !(Find-Element 'Send reviewed request' $button)
        }
        Invoke-ReaderAction $attach
        $null = Wait-Until 'reattaching the first entry withholds the unredacted source without sending' {
            $text = Read-AnalysisField $preview
            $text.EndsWith('1002: [withheld here]') -and $text -notmatch 'private-id|1003:' -and
                !(Find-Element 'Send reviewed request' $button)
        }
        if ((Control @('list')).sessions.Count -ne 0 -or (Find-Element 'Attach latest command output' $button)) {
            throw 'The detached log review acquired a terminal target'
        }
    } finally {
        $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    }
} finally {
    Close-FixtureApp $app
}

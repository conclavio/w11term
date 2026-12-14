param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$dot = ' ' + [char]0xb7 + ' '
$menu = 'Logs around sample' + [char]0x2026
$attach = "Attach selected interval${dot}Latest"

function Return-Analysis {
    $tab = Wait-Until 'the original analysis tab' {
        Find-Element 'OpenRouter assistance' ([System.Windows.Automation.ControlType]::TabItem)
    }
    $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
}

function Show-History {
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',(Join-Path $State 'history.json'))
    Set-NativeExpansion 'Inspect interval' $true
    $null = Wait-Until 'a measured interval' { Find-Element "Total CPU${dot}84%" }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh', '--cols', '145', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Show-History
    Click ('Review interval with OpenRouter' + [char]0x2026)
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'Which evidence should I check next?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'first review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'a cited sample' { (Find-Element $attach $button) -and (Find-Element 'Cited evidence') }
    Set-Field 'Ask a follow-up' 'What caused this spike?'

    $null = Control @('focus-pane','--pane',"$remote")
    Invoke-Button (Get-ScrollableMenuAction $menu 'System journal' -VisibleItem)
    $null = Wait-Until 'a matching journal window' { (Read-DisplayedHealthLog $window) -like '*worker stalled*' }
    Click 'Back to interval'
    $null = Wait-Until 'the exact sample returns' { Find-Element $menu $button }
    Return-Analysis
    $null = Wait-Until 'chart links and the unsent question survive a journal visit' {
        $question = Find-Element 'Ask a follow-up' $edit
        (Find-Element $attach $button) -and (Find-Element 'Cited evidence') -and
            $question -and $question.GetCurrentPattern($value).Current.Value -ceq 'What caused this spike?'
    }
    Show-History
    $null = Wait-Until 'reopening the same file cannot redirect this conversation' {
        (Find-Element 'Ask a follow-up' $edit) -and !(Find-Element $attach $button) -and !(Find-Element 'Cited evidence')
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }

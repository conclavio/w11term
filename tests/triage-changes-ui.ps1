param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$dot = ' ' + [char]0xb7 + ' '
$preview = 'OpenRouter request preview'
$inspect = 'Inspect triage change 1'
$filter = 'Filter triage comparisons'
function Get-Draft {
    $field = Find-Element $preview $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}
function Open-Report {
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',(Join-Path $State 'before.json'),'--compare-with',(Join-Path $State 'after.json'))
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    Open-Report
    Select-NativeComboItem 'Triage comparison view' 'Processes' -Close
    $null = Wait-Until 'the two pidstat rows' { Find-Element 'Process CPU measurements' }
    Set-Field $filter 'render'
    $null = Wait-Until 'one filtered process with both peak readings' {
        (Find-Element "Before${dot}40.0%${dot}PID 32") -and (Find-Element "After${dot}105.0%${dot}PID 88")
    }
    Click ('Review comparison with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'only filtered evidence is included' {
        $text = Get-Draft
        $text -and $text.Contains('[triage:1] pidstat') -and $text.Contains('[triage:3] pidstat interval 2') -and !$text.Contains('root worker')
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'Did CPU increase?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'initial review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'only the process and its cited interval' { Find-Element ('Cited evidence' + $dot + '2') }
    Set-NativeExpansion 'Cited evidence' $true
    Set-Field 'Ask a follow-up' 'Was this sustained?'
    Set-Field $filter 'root'
    $null = Wait-Until 'filtered away from cited process' { Find-Element "Before${dot}160.0%${dot}PID 77" }
    Click 'Swap reports'
    $null = Wait-Until 'swapping disables links to the original order' {
        !(Find-Element $inspect $button) -and (Find-Element 'Source report unavailable')
    }
    Click 'Swap reports'
    $null = Wait-Until 'restoring the reviewed order makes the link available' { Find-Element ('Cited evidence' + $dot + '2') }
    Set-NativeExpansion 'Cited evidence' $true
    Select-NativeComboItem 'Triage comparison view' 'Summary changes' -Close
    $null = Wait-Until 'left the process view' { !(Find-Element 'Process CPU measurements') }
    Click 'Close performance triage'
    $null = Wait-Until 'the hidden comparison can still be consulted' { Find-Element 'Show source report' $button }
    Click $inspect
    $null = Wait-Until 'exact process and draft question restored without a new send' {
        $question = Find-Element 'Ask a follow-up' $edit
        $question -and $question.GetCurrentPattern($value).Current.Value -ceq 'Was this sustained?' -and
            (Find-Element "Before${dot}40.0%${dot}PID 32") -and (Find-Element "After${dot}105.0%${dot}PID 88") -and
            !(Find-Element $preview $edit)
    }
    Click 'Inspect pidstat interval 2'
    $null = Wait-Until 'citation opens both contributing pidstat rows at the same ordinal' {
        (Find-Element 'Process CPU interval') -and
        (Find-Element '09:00:01 1000 36 20.0 render worker') -and
        (Find-Element '09:00:01 1000 88 105.0 render worker') -and
        (Find-Element "Interval 2${dot}09:00:01${dot}20.0%${dot}PID 36${dot}pidstat output line 4") -and
        !(Find-Element "Interval 1${dot}08:59:59${dot}40.0%${dot}PID 32${dot}pidstat output line 3")
    }
    Open-Report
    $null = Wait-Until 'reloading the same pair retires all prior links' {
        !(Find-Element 'Cited evidence') -and (Find-Element 'Source report unavailable')
    }
} finally { Close-FixtureApp $app }

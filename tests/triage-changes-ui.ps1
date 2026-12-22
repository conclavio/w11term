param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$dot = ' ' + [char]0xb7 + ' '
$preview = 'OpenRouter request preview'
$inspect = 'Inspect triage change 1'
$filter = 'Filter triage comparisons'
$firstPage = 'Rows 1' + [char]0x2013 + '50 of 52'
$lastPage = 'Rows 51' + [char]0x2013 + '52 of 52'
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
    $null = Wait-Until 'the highest CPU measurement and the first 50 groups' {
        (Find-Element 'Process CPU measurements') -and (Find-Element $firstPage) -and
            (Find-Element "Before${dot}160.0%${dot}PID 77") -and
            !(Find-Element 'Previous comparison page' $button).Current.IsEnabled
    }
    Click 'Next comparison page'
    $null = Wait-Until 'the second page selects its first process and ends the list' {
        (Find-Element $lastPage) -and (Find-Element "After${dot}105.0%${dot}PID 88") -and
            !(Find-Element 'Next comparison page' $button).Current.IsEnabled
    }
    Set-NativeExpansion 'Process CPU by interval' $true
    Click "After interval 2${dot}105.0% CPU"
    $null = Wait-Until 'the selected process interval can be saved' {
        Find-Element 'Inspect Before pidstat interval 2 stdout line 4' $button
    }
    $bundle = Join-Path $State 'page two.w11triage'
    Click ('Save bundle' + [char]0x2026)
    Save-ComparisonDialog 'Save Linux triage bundle' $bundle
    $null = Wait-Until 'page two bundle written' { [IO.File]::Exists($bundle) }
    Click 'Previous comparison page'
    $null = Wait-Until 'the first page restores its leading measurement' {
        (Find-Element $firstPage) -and (Find-Element "Before${dot}160.0%${dot}PID 77")
    }
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-comparison-bundle','--file',$bundle)
    $null = Wait-Until 'bundle restores page two, the selected process and the exact reading' {
        (Find-Element $lastPage) -and (Find-Element "After${dot}105.0%${dot}PID 88") -and
        (Find-Element "Before interval 2${dot}20.0% CPU${dot}Selected" $button) -and
        (Find-Element 'Inspect After pidstat interval 2 stdout line 4' $button) -and
        (Test-TriageReading 'UID PID %CPU Command' '1000 36 20.0 render worker' '09:00:01')
    }
    Click "Before interval 2${dot}20.0% CPU${dot}Selected"
    $null = Wait-Until 'the restored selection can be cleared' {
        Find-Element "After interval 2${dot}105.0% CPU" $button
    }
    Set-Field $filter 'render'
    $null = Wait-Until 'one filtered process with both peak readings' {
        (Find-Element "Before${dot}40.0%${dot}PID 32") -and (Find-Element "After${dot}105.0%${dot}PID 88") -and
            !(Find-Element 'Next comparison page' $button)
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
            (Find-Element $lastPage) -and !(Find-Element $preview $edit)
    }
    Click 'Inspect pidstat interval 2'
    $null = Wait-Until 'citation opens both contributing pidstat rows at the same ordinal' {
        (Find-Element 'Process CPU interval') -and
        (Test-TriageReading 'UID PID %CPU Command' '1000 36 20.0 render worker' '09:00:01') -and
        (Test-TriageReading 'UID PID %CPU Command' '1000 88 105.0 render worker' '09:00:01') -and
        (Find-Element "Interval 2${dot}09:00:01${dot}20.0%${dot}PID 36${dot}pidstat output line 4") -and
        !(Find-Element "Interval 1${dot}08:59:59${dot}40.0%${dot}PID 32${dot}pidstat output line 3")
    }
    $attach = 'Attach selected triage change'
    if (Find-Element 'Attach selected process interval' $button) { throw 'Repeated an approved interval' }
    Select-NativeComboItem 'Triage comparison view' 'Disk devices' -Close
    $null = Wait-Until 'local disk identity and follow-up attachment are available' {
        (Test-TriageReading 'Device r/s %util' 'private-volume 2 85') -and (Find-Element $attach $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'question-only follow-up ready' { Find-Element 'Send reviewed request' $button }
    Click $attach
    $null = Wait-Until 'staging a measurement clears old approval and omits identifiers' {
        $text = Get-Draft
        $text -and $text.Contains('[triage-extra:1] iostat') -and !$text.Contains('private-volume') -and
            !(Find-Element 'Send reviewed request' $button) -and !(Find-Element $attach $button)
    }
    Select-NativeComboItem 'Triage comparison view' 'Processes' -Close
    Click 'Review follow-up'
    $null = Wait-Until 'fresh review includes the additional measurement' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-change'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'confirmed attachment' { Find-Element 'Attached triage change' }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect attached triage change 1'
    $null = Wait-Until 'the disk citation restores the local device without another attachment' {
        (Test-TriageReading 'Device r/s %util' 'private-volume 2 19') -and (Test-TriageReading 'Device r/s %util' 'private-volume 2 85') -and
            !(Find-Element $attach $button) -and !(Find-Element 'Inspect attached triage change 2' $button)
    }
    Set-NativeExpansion 'Device busy time by interval' $true
    Select-NativeComboItem 'Measurement interval' 'Interval 2' -Close
    $measurement = 'Attach selected measurement interval'
    $null = Wait-Until 'missing device and measured zero are distinct' {
        (Find-Element "Before${dot}Interval 2${dot}No valid reading") -and
        (Find-Element "After interval 2${dot}0.0%${dot}Selected") -and
        (Find-Element $measurement $button)
    }
    Set-Field 'Ask a follow-up' 'What happened in the second interval?'
    Click $measurement
    $null = Wait-Until 'only the selected measurement and coverage are staged' {
        $text = Get-Draft
        $text -and $text.Contains('[triage-extra:2] iostat interval 2') -and
            !$text.Contains('private-volume') -and !$text.Contains('Mean') -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Select-NativeComboItem 'Triage comparison view' 'Processes' -Close
    Click 'Review follow-up'
    $null = Wait-Until 'interval attachment requires review' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-interval'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'new response has both citations' { Find-Element ('Cited evidence' + $dot + '2') }
    Set-NativeExpansion 'Cited evidence' $true
    Click ('Inspect attached iostat interval 2' + $dot + 'change 2')
    $null = Wait-Until 'interval citation restores the local chart without offering a duplicate' {
        (Find-Element "Before${dot}Interval 2${dot}No valid reading") -and
        (Test-TriageReading 'Device r/s %util' 'private-volume 2 0') -and
        !(Find-Element $measurement $button)
    }
    Click 'Inspect pidstat interval 2'
    $null = Wait-Until 'initial interval link still works after attaching disk evidence' {
        Test-TriageReading 'UID PID %CPU Command' '1000 36 20.0 render worker' '09:00:01'
    }
    Open-Report
    $null = Wait-Until 'reloading the same pair retires all prior links' {
        !(Find-Element 'Cited evidence') -and (Find-Element 'Source report unavailable')
    }
    Select-NativeComboItem 'Triage comparison view' 'Processes' -Close
    Set-Field $filter 'newcomer'
    $null = Wait-Until 'a process seen only in the second report' { Find-Element "After${dot}9.0%${dot}PID 101" }
    Click ('Review comparison with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'missing observation cannot expose the filtered-out processes' {
        $text = Get-Draft
        $text -and $text.Contains('No matching reading') -and $text.Contains('newcomer') -and
            !$text.Contains('root worker') -and !$text.Contains('render worker')
    }
} finally { Close-FixtureApp $app }

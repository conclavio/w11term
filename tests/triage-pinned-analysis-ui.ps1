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

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',(Join-Path $State 'sample.json'))
    Click "Inspect private-worker${dot}PID 58327${dot}95.0% peak CPU"
    $review = 'Review pinned intervals'
    $attach = 'Attach pinned intervals to follow-up'
    Click 'Pin interval as baseline'
    $null = Wait-Until 'the pin alone does not quote the current reading twice' {
        (Find-Element 'Clear pinned interval' $button) -and !(Find-Element $review $button)
    }
    Click "PID 58327 interval 1${dot}15.0% CPU"
    $null = Wait-Until 'paired measurements and neighboring lines have distinct review actions' {
        (Find-Element $review $button) -and (Find-Element 'Review visible triage lines' $button) -and
            (Find-Element "%CPU${dot}Pinned 95.0${dot}Current 15.0${dot}Change -80 pp")
    }
    Click 'Next source line'
    $null = Wait-Until 'raw neighboring lines cannot quote the pair' {
        (Find-Element "pidstat${dot}stdout line 3") -and !(Find-Element $review $button)
    }
    Click 'Previous source line'
    Click $review
    $draft = Wait-Until 'only numeric columns and the two numbered measurements are staged' {
        $text = Read-AnalysisField $preview
        if ($text -and $text.Contains('| %CPU | 95.0 | 15.0 | -80 pp |') -and
            $text.Contains("5: Pinned${dot}Interval 4") -and $text.Contains("2: Current${dot}Interval 1") -and
            $text -notmatch 'private-|58327|29\.0|35\.0|7721|00:00:' -and
            !(Find-Element 'Send reviewed request' $button)) { $text }
    }
    $limit = 'Input limit for this analysis'
    $null = Select-NativeComboItem $limit '512 KiB' -Close
    $null = Wait-Until 'raising the limit preserves the scoped draft' {
        $box = Find-Element $limit ([System.Windows.Automation.ControlType]::ComboBox)
        if (!$box) { return }
        $selected = @($box.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
        $selected.Count -eq 1 -and $selected[0].Current.Name -ceq '512 KiB' -and
            (Read-AnalysisField $preview) -ceq $draft
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'fixture key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'Was the first interval quieter?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the scoped request awaits approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'only supplied readings can be cited' {
        Find-Element ("Cited evidence${dot}2")
    }
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'both interval citations resolve but the skipped row is unavailable' {
        (Find-Element "Inspect pidstat${dot}stdout line 5" $button) -and
        (Find-Element "Inspect pidstat${dot}stdout line 2" $button) -and
        !(Find-Element "Inspect pidstat${dot}stdout line 3" $button) -and
        (Find-Element $attach $button)
    }
    $restore = 'Show pinned comparison'
    Click "Inspect pidstat${dot}stdout line 5"
    $null = Wait-Until 'the baseline citation remains an exact source link' {
        (Find-Element "pidstat${dot}stdout line 5") -and (Find-Element $restore $button) -and
            !(Find-Element 'Clear pinned interval' $button)
    }
    Click $restore
    $null = Wait-Until 'the original process pair reopens in the reviewed order' {
        (Find-Element "Interval 1${dot}pidstat${dot}stdout line 2") -and
            (Find-Element "%CPU${dot}Pinned 95.0${dot}Current 15.0${dot}Change -80 pp") -and
            (Find-Element $attach $button) -and !(Find-Element $restore $button)
    }
    Set-Field 'Ask a follow-up' 'Compare with the third reading.'
    Click 'Review follow-up'
    $null = Wait-Until 'follow-up awaits confirmation' { Find-Element 'Send reviewed request' $button }
    Click "PID 58327 interval 3${dot}35.0% CPU"
    Click $attach
    $null = Wait-Until 'new pair replaces approval and retains the question' {
        $text = Read-AnalysisField $preview
        $text -and $text.Contains('| %CPU | 95.0 | 35.0 | -60 pp |') -and
            !(Find-Element 'Send reviewed request' $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Compare with the third reading.'
    }
    Click 'Clear pinned interval'
    $null = Wait-Until 'clearing the pin leaves the pending attachment intact' {
        (Find-Element 'Pin interval as baseline' $button) -and
            (Read-AnalysisField $preview).Contains('| %CPU | 95.0 | 35.0 | -60 pp |')
    }
    Click 'Review follow-up'
    $null = Wait-Until 'second request ready for review' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-1'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'only the new reading from the attachment is cited' {
        (Find-Element ("Cited evidence${dot}1")) -and (Find-Element 'Attached triage sample')
    }
    Set-NativeExpansion 'Cited evidence' $true
    Click "Inspect pidstat${dot}stdout line 4"
    $null = Wait-Until 'the Current citation restores the follow-up pair and process controls' {
        (Find-Element "Interval 3${dot}pidstat${dot}stdout line 4") -and
            (Find-Element "PID 58327 interval 4${dot}95.0% CPU${dot}Pinned" $button) -and
            (Find-Element "PID 58327 interval 3${dot}35.0% CPU${dot}Selected" $button) -and
            (Find-Element '4: 00:00:03 7721 58327 35.0 private-worker') -and
            (Find-Element "%CPU${dot}Pinned 95.0${dot}Current 35.0${dot}Change -60 pp") -and
            (Find-Element 'Jump to peak' $button)
    }
    Click 'Back to triage report'
    Click 'Show evidence for Peak CPU busy'
    Click "vmstat interval 2${dot}80.0%${dot}Peak"
    Click 'Pin interval as baseline'
    Click "vmstat interval 1${dot}10.0%"
    Click $attach
    Set-Field 'Ask a follow-up' 'And the CPU intervals?'
    Click 'Review follow-up'
    $null = Wait-Until 'the CPU question is ready for approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-2'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'the answer needs no citations to reopen the last pair' {
        Find-Element 'The last check showed lower user CPU.'
    }
    Click 'Close performance triage'
    Click $restore
    $null = Wait-Until 'the CPU pair and finding navigation reopen after closing the drawer' {
        (Find-Element "Interval 1${dot}vmstat${dot}stdout line 3") -and
            (Find-Element "vmstat interval 1${dot}10.0%${dot}Selected" $button) -and
            (Find-Element "vmstat interval 2${dot}80.0%${dot}Pinned" $button) -and
            (Find-Element "us${dot}Pinned 80${dot}Current 10${dot}Change -70 pp") -and
            (Find-Element 'Back to triage finding' $button) -and !(Find-Element $restore $button)
    }
    Click 'Back to triage finding'
    $null = Wait-Until 'back returns to the reviewed CPU finding' {
        Find-Element "Evidence${dot}vmstat output line 4"
    }
} finally { Close-FixtureApp $app }

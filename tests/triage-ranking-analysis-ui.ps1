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
$review = 'Review resource ranking'
$attach = 'Attach resource ranking to follow-up'
$restore = 'Show reviewed ranking'

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',(Join-Path $State 'sample.json'))
    Click 'Show evidence for Peak busy time'
    Set-NativeExpansion 'Peaks by CPU' $true
    Set-Field 'Filter CPU peaks' '99'
    $null = Wait-Until 'an empty ranking cannot start a review' {
        (Find-Element 'No matching readings. Edit or clear the filter.') -and !(Find-Element $review $button)
    }
    Set-Field 'Filter CPU peaks' '9-11'
    Click $review
    $draft = Wait-Until 'only filtered peaks are staged' {
        $text = Read-AnalysisField $preview
        if ($text -and $text.Contains('3 of 12 resources') -and $text.Contains('12: Table row 2') -and
            $text.Contains('| 10 | 90.0% | 1 | 2 of 2 | 12 |') -and
            $text -notmatch '100.0%|private-|00:00:|iostat|eth0' -and
            !(Find-Element 'Send reviewed request' $button)) { $text }
    }
    $null = Select-NativeComboItem 'Input limit for this analysis' '512 KiB' -Close
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'fixture key saved' { Find-Element 'OpenRouter API key saved' }
    if ((Read-AnalysisField $preview) -cne $draft) { throw 'Raising the limit changed the selected evidence' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'Compare these peaks.'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'review before sending peaks' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'only the supplied peak can be cited' {
        (Find-Element "Cited evidence${dot}1") -and (Find-Element $attach $button)
    }
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'a filtered-out source line stays unavailable' {
        (Find-Element "Inspect mpstat${dot}stdout line 12" $button) -and !(Find-Element "Inspect mpstat${dot}stdout line 4" $button)
    }
    Click "Inspect mpstat${dot}stdout line 12"
    $null = Wait-Until 'a peak citation opens the correct chart and exact source line' {
        (Find-Element '12: 00:00:01 10 10 0 0') -and (Find-Element $restore $button) -and
            (Find-Element "Interval 1${dot}mpstat${dot}stdout line 12") -and
            (Find-Element "mpstat interval 1${dot}90.0%${dot}Selected" $button)
    }
    Click $restore
    $null = Wait-Until 'the exact reviewed peaks return with the filter' {
        (Find-Element '3 of 12 match') -and !(Find-Element $restore $button) -and
            (Read-AnalysisField 'Filter CPU peaks') -ceq '9-11'
    }
    Click "Inspect CPU 10${dot}Peak 90.0%${dot}Interval 1${dot}2 of 2 observed"
    Click 'Pin interval as baseline'
    Click 'Next reading'
    Set-NativeExpansion 'CPUs at this interval' $true
    (Wait-CheckBox 'Largest changes first' Off).Toggle()
    Set-Field 'Filter CPUs at this interval' '0,11'
    $null = Wait-Until 'a second selection has distinct attachment actions' {
        (Find-Element '2 of 12 match') -and (Find-Element 'Attach pinned intervals to follow-up' $button) -and
            (Find-Element $attach $button)
    }
    Set-Field 'Ask a follow-up' 'Which core went idle?'
    Click 'Review follow-up'
    $null = Wait-Until 'review pending' { Find-Element 'Send reviewed request' $button }
    Click $attach
    $null = Wait-Until 'the attachment resets approval, retains the question and omits CPU 10' {
        $text = Read-AnalysisField $preview
        $text -and $text.Contains('| 11 | 89.0% | 0.0% | -89.0 pp | 13 | 25 |') -and
            !$text.Contains('90.0%') -and !(Find-Element 'Send reviewed request' $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Which core went idle?'
    }
    Set-Field 'Filter CPUs at this interval' ''
    Click 'Review follow-up'
    $null = Wait-Until 'the staged ranking survives clearing the filter' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-1'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'the filtered attachment was used' {
        (Find-Element "Cited evidence${dot}2") -and (Find-Element 'Attached triage sample')
    }
    Set-NativeExpansion 'Cited evidence' $true
    Click "Inspect mpstat${dot}stdout line 13"
    $null = Wait-Until 'a baseline citation shows its own raw line' {
        (Find-Element "mpstat${dot}stdout line 13") -and
            (Find-Element '13: 00:00:01 11 11 0 0') -and !(Find-Element 'Clear pinned interval' $button)
    }
    Click "Inspect mpstat${dot}stdout line 25"
    $null = Wait-Until 'the current citation opens CPU 11 with its own pinned CPU 11 reading' {
        (Find-Element '25: 00:00:02 11 100 0 0') -and
            (Find-Element "Interval 2${dot}mpstat${dot}stdout line 25") -and
            (Find-Element "%idle${dot}Pinned 11${dot}Current 100${dot}Change +89 pp") -and
            (Find-Element "Selected CPU 11${dot}Interval 2${dot}0.0%${dot}Pinned 89.0%${dot}Change -89.0 pp" $button) -and
            (Read-AnalysisField 'Filter CPUs at this interval') -ceq '0,11'
    }
    $null = Wait-CheckBox 'Largest changes first' On
    Click $restore
    $null = Wait-Until 'restore returns to the original CPU and pin even if the filter excludes it' {
        (Find-Element "Interval 2${dot}mpstat${dot}stdout line 24") -and
            (Find-Element "%idle${dot}Pinned 10${dot}Current 80${dot}Change +70 pp") -and
            (Find-Element '2 of 12 match') -and !(Find-Element $restore $button) -and
            (Read-AnalysisField 'Filter CPUs at this interval') -ceq '0,11'
    }
    $null = Wait-CheckBox 'Largest changes first' On
    Click 'Clear pinned interval'
    Click $restore
    $null = Wait-Until 'clearing the pin leaves the reviewed link available' {
        (Find-Element 'Clear pinned interval' $button) -and !(Find-Element $restore $button)
    }
    Click 'Back to triage finding'
    $null = Wait-Until 'the parent peak filter also returns' {
        (Find-Element '3 of 12 match') -and (Read-AnalysisField 'Filter CPU peaks') -ceq '9-11'
    }

    $null = Select-NativeComboItem 'Triage resources' 'Disk' -Close
    Click 'Show evidence for Peak device busy time'
    Set-NativeExpansion 'Peaks by device' $true
    Click "Inspect Device sdb${dot}Peak 75.0%${dot}Interval 1${dot}2 of 3 observed"
    Click 'Next reading'
    $null = Wait-Until 'sdb is measured in interval two' {
        Find-Element "Interval 2${dot}iostat${dot}stdout line 6"
    }
    Click 'Pin interval as baseline'
    Click 'Previous reading'
    Set-NativeExpansion 'Devices at this interval' $true
    $null = Wait-Until 'sda has no matching baseline' {
        Find-Element "Inspect Device sda${dot}Interval 1${dot}0.0%${dot}No reading at interval 2${dot}Selecting clears the pin" $button
    }
    Click $attach
    Set-Field 'Ask a follow-up' 'What about disk activity?'
    Click 'Review follow-up'
    $null = Wait-Until 'the disk request is ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-2'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'only the observed device row can be cited' {
        Find-Element "Cited evidence${dot}1"
    }
    Set-NativeExpansion 'Cited evidence' $true
    Click "Inspect iostat${dot}stdout line 2"
    $null = Wait-Until 'a citation with no baseline clears the pin and keeps the measured zero' {
        (Find-Element "Devices at interval 1${dot}2 of 2 observed${dot}Pin cleared, no reading at interval 2") -and
            (Find-Element "Interval 1${dot}iostat${dot}stdout line 2") -and
            (Find-Element 'Pin interval as baseline' $button) -and
            !(Find-Element 'Copy column comparison' $button)
    }
    Click $restore
    $null = Wait-Until 'the reviewed device and its own pin can still be restored' {
        (Find-Element "Interval 1${dot}iostat${dot}stdout line 3") -and (Find-Element 'Clear pinned interval' $button)
    }
} finally { Close-FixtureApp $app }

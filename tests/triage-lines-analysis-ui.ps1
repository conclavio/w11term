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
$single = Test-Path -LiteralPath (Join-Path $State 'single-match')
$pinned = Test-Path -LiteralPath (Join-Path $State 'pinned-matches')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'pins.txt'

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',(Join-Path $State 'sample.json'))
    Click 'Find in triage report'
    Set-Field 'Search triage output' 'QUEUE PEAK'
    $null = Wait-Until 'the middle row of the vmstat stream' {
        Find-Element ('1 of 1' + $dot + 'vmstat' + $dot + 'stdout line 4')
    }
    if ($single -or $pinned) {
        Click 'Pin triage match'
        $null = Wait-Until 'first match pinned' { Find-Element 'Unpin triage match' $button }
        Set-Field 'Search triage output' 'missing counter'
        $null = Wait-Until 'the stderr match' {
            Find-Element ('1 of 1' + $dot + 'vmstat' + $dot + 'stderr line 1')
        }
        Click 'Pin triage match'
        $null = Wait-Until 'two pinned matches' { Find-Element ('Pinned matches' + $dot + '2') }
        if ($pinned) {
            Set-Field 'Search triage output' 'SAMPLE READY'
            $null = Wait-Until 'one match in another check' {
                Find-Element ('1 of 1' + $dot + 'uptime' + $dot + 'stdout line 1')
            }
            Click 'Pin triage match'
            $null = Wait-Until 'all excerpts pinned' { Find-Element 'Unpin triage match' $button }
            Set-NativeExpansion 'Pinned matches' $true
            $sourceLink = 'Inspect pinned vmstat' + $dot + 'stdout line 4'
            Invoke-Button (Wait-Until 'pin opens a different check' { Find-Element $sourceLink })
            $null = Wait-Until 'the original queue row with surrounding lines' {
                (Find-Element '4: queue peak') -and (Find-Element '2: queue 2') -and (Find-Element '6: queue 6')
            }
            Click 'Next source line'
            Click 'Back to triage search'
            $null = Wait-Until 'back restores the search and expanded selection' {
                (Find-Element $sourceLink) -and (Find-Element ('1 of 1' + $dot + 'uptime' + $dot + 'stdout line 1')) -and
                    (Read-AnalysisField 'Search triage output') -ceq 'SAMPLE READY'
            }
        } else {
            Click 'Inspect triage match'
            Click 'Back to triage search'
        }
        Set-Field 'Search triage output' 'no such line'
        $null = Wait-Until 'no current result' { Find-Element 'No matching lines' }
    }
    if ($pinned) {
        Invoke-Button (Wait-Until 'inspect a pinned error without a current match' {
            Find-Element ('Inspect pinned vmstat' + $dot + 'stderr line 1')
        })
        $null = Wait-Until 'correct error selected' { Find-Element '1: missing counter' }
        Click 'Back to triage search'
        $null = Wait-Until 'back to the empty result' {
            (Find-Element 'No matching lines') -and (Find-Element $sourceLink)
        }
        Click 'Review pinned matches'
    } elseif ($single) {
        Click 'Copy pinned matches'
        $null = Wait-Until 'copy only the selected lines' {
            $text = [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE)
            $text.Contains("vmstat stdout excerpt`n4: queue peak") -and
                $text.Contains("vmstat stderr excerpt`n1: missing counter") -and
                $text -cnotmatch 'private-|queue [2356]|sample ready|QUEUE PEAK|no such line'
        }
        Set-NativeExpansion 'Pinned matches' $true
        Click ('Remove vmstat' + $dot + 'stderr line 1')
        $null = Wait-Until 'only the first pin remains' { Find-Element ('Pinned matches' + $dot + '1') }
        Set-Field 'Search triage output' 'QUEUE PEAK'
        Click 'Unpin triage match'
        $null = Wait-Until 'last pin removed' { !(Find-Element 'Copy pinned matches' $button) }
        Click 'Review triage search excerpt'
    } else {
        Click 'Inspect triage match'
        $null = Wait-Until 'inspect five rows before starting an analysis' {
            (Find-Element '2: queue 2') -and (Find-Element '6: queue 6') -and !(Find-Element $preview $edit)
        }
        Click 'Review visible triage lines'
    }
    $draft = Wait-Until 'a draft from the selected stream' {
        $text = Read-AnalysisField $preview
        if ($text.Contains('vmstat stdout excerpt')) { $text }
    }
    $lines = $draft -split '\r\n?|\n' | Where-Object { $_ -match '^\d+: ' }
    $expected = if ($pinned) { '4: queue peak|1: missing counter|1: sample ready' }
        elseif ($single) { '4: queue peak' } else { '2: queue 2|3: queue 3|4: queue peak|5: queue 5|6: queue 6' }
    if (($lines -join '|') -cne $expected -or
        $draft -cmatch 'QUEUE PEAK|SAMPLE READY|private-|SHA256:fixture|sample\.json|unrelated data|no such line') {
        throw 'The initial draft must contain only the requested excerpts'
    }
    if ($pinned) {
        Set-NativeExpansion 'Pinned matches' $true
        Click ('Remove vmstat' + $dot + 'stderr line 1')
        $null = Wait-Until 'changing pins leaves draft frozen' {
            !(Find-Element ('Remove vmstat' + $dot + 'stderr line 1') $button) -and
                !(Find-Element 'Review pinned matches' $button) -and
                (Read-AnalysisField $preview) -ceq $draft
        }
    } elseif ($single) {
        Set-Field 'Search triage output' 'private-after'
        $null = Wait-Until 'a later search cannot expand or replace the independent draft' {
            (Find-Element ('1 of 1' + $dot + 'vmstat' + $dot + 'stdout line 7')) -and
                !(Find-Element 'Review triage search excerpt' $button) -and
                (Read-AnalysisField $preview) -ceq $draft
        }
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
    Set-Field 'Question or context (optional)' 'Did the queue recover?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the scoped request awaits approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $count = if ($pinned) { '3' } else { '1' }
    $null = Wait-Until 'only supplied citations are linked' {
        Find-Element ('Cited evidence' + $dot + $count)
    }
    Set-NativeExpansion 'Cited evidence' $true
    if ($pinned) {
        $null = Wait-Until 'citations from separate checks and streams can be inspected' {
            (Find-Element ('Inspect uptime' + $dot + 'stdout line 1') $button) -and
                (Find-Element ('Inspect vmstat' + $dot + 'stderr line 1') $button)
        }
    }
    $first = if ($single -or $pinned) { 4 } else { 2 }
    $inspect = 'Inspect vmstat' + $dot + "stdout line $first"
    $null = Wait-Until 'the omitted row cannot be opened from the response' {
        (Find-Element $inspect $button) -and !(Find-Element ('Inspect vmstat' + $dot + 'stdout line 7') $button)
    }
    Click $inspect
    $null = Wait-Until 'the supplied citation resolves to its original position' {
        (Find-Element ('vmstat' + $dot + "stdout line $first")) -and (Find-Element (($expected -split '\|')[0]))
    }
} finally { Close-FixtureApp $app }

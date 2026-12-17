[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$folded = Join-Path $State 'launched workload.folded'
$raw = [IO.Path]::ChangeExtension($folded, 'perf.data')
$reportPath = "$folded.json"
$autoReport = 'Save JSON report alongside capture'
$draftSettings = Join-Path $State 'CPU command settings.json'
$repeated = Join-Path $State 'repeated workload.folded'
$repeatedReport = "$repeated.json"
$verifiedAfterReport = Join-Path $State 'verified After CPU report.json'
$historyPath = Join-Path $env:W11TERM_DATA_DIR 'recent-diagnostics.json'
$compareOriginal = 'Compare with original profile'
$dot = ' ' + [char]0xb7 + ' '
$marker = [IO.File]::ReadAllText((Join-Path $State 'launch-marker'))
$wire = [IO.File]::ReadAllText((Join-Path $State 'launch-wire'))
$comboType = [System.Windows.Automation.ControlType]::ComboBox
$editType = [System.Windows.Automation.ControlType]::Edit
$listItemType = [System.Windows.Automation.ControlType]::ListItem
$expandPattern = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$selectPattern = [System.Windows.Automation.SelectionItemPattern]::Pattern
$valuePattern = [System.Windows.Automation.ValuePattern]::Pattern

function Click-LaunchButton([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Set-LaunchField([string]$Name, [string]$Value) {
    $field = Wait-Until "field '$Name'" { Find-Element $Name $editType }
    $field.GetCurrentPattern($valuePattern).SetValue($Value)
}

function Open-LaunchedProfile {
    Click-LaunchButton 'Open folded stacks'
    $dialog = Wait-OwnedDialog 'Open folded stacks'
    $null = Wait-Until 'enter the standalone profile path' {
        [FixtureDialog]::SetFilename($dialog, $folded, '') -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $folded)
    }
    $null = Wait-Until 'open the standalone profile' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'opening a standalone profile clears the capture actions' {
        (Find-Element 'launched workload.folded') -and
            !(Find-Element $compareOriginal $button) -and
            !(Find-Element ('Save capture report' + [char]0x2026) $button) -and
            !(Find-Element ('Repeat from report' + [char]0x2026) $button)
    }
}

function Verify-LaunchedReport([string]$Path) {
    Click-LaunchButton ('Verify capture report' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Open CPU profile report'
    $null = Wait-Until 'choose the CPU profile report' {
        [FixtureDialog]::SetFilename($dialog, $Path, [IO.Path]::GetFileName($reportPath)) -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $Path)
    }
    $null = Wait-Until 'confirm the CPU profile report' { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Verify-LaunchedRaw([string]$Path) {
    Click-LaunchButton ('Verify raw perf recording' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Choose raw perf recording'
    $null = Wait-Until 'choose the raw perf recording' {
        [FixtureDialog]::SetFilename($dialog, $Path, '') -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $Path)
    }
    $null = Wait-Until 'confirm the raw perf recording' { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Find-VerifiedRaw([string]$Path) {
    $prefix = "Verified raw recording$dot"
    foreach ($label in Get-NativeTextLabels) {
        if ($label.StartsWith($prefix, [StringComparison]::Ordinal) -and
            (!$Path -or [FixtureDialog]::SameFile($Path, $label.Substring($prefix.Length)))) {
            return $true
        }
    }
}

function Save-LaunchedReport([string]$Path) {
    Click-LaunchButton ('Save capture report' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save CPU profile report'
    $null = Wait-Until 'choose the command capture report destination' {
        [FixtureDialog]::SetFilename($dialog, $Path, [IO.Path]::GetFileName($Path)) -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $Path)
    }
    $null = Wait-Until 'confirm the command capture report destination' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'command capture report is saved' { Find-Element 'Saved CPU profile report' }
}

function Save-CpuSettings([string]$Path) {
    Click-LaunchButton ('Save settings' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save CPU capture settings'
    $null = Wait-Until 'choose the CPU settings destination' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $Path, 'cpu-capture-settings.json') -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $Path)
    }
    $null = Wait-Until 'confirm the CPU settings destination' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'CPU settings saved' {
        (Find-Element 'Saved CPU capture settings') -and [IO.File]::Exists($Path)
    }
}

function Find-SamplingComparison {
    (Find-Element ('2 seconds' + $dot + '73 Hz' + $dot + 'Frame pointers' + $dot + 'cpu-clock:u')) -and
        (Find-Element ('2 seconds' + $dot + '79 Hz' + $dot + 'Frame pointers' + $dot + 'cpu-clock:u')) -and
        (Find-Element ('Sampling settings differ' + $dot + 'frequency'))
}

function Find-RememberedReport([string]$ProfilePath, [string]$ReportPath) {
    if (![IO.File]::Exists($historyPath)) { return }
    $history = [IO.File]::ReadAllText($historyPath) | ConvertFrom-Json
    $history.entries | Where-Object {
        $_.kind -eq 'cpu-profile' -and $_.capture_report -and
            [FixtureDialog]::SameFile($ProfilePath, $_.paths[0]) -and
            [FixtureDialog]::SameFile($ReportPath, $_.capture_report)
    } | Select-Object -First 1
}

function Wait-LaunchedDraft {
    $null = Wait-Until 'the repeat draft restores the literal command and requires fresh review' {
        $program = Find-Element 'Linux executable' $editType
        $argv = Find-Element 'Arguments (JSON array)' $editType
        $directory = Find-Element 'Working directory (defaults to home)' $editType
        $seconds = Find-Element 'Time limit in seconds' $editType
        $frequency = Find-Element 'Sampling frequency in Hz' $editType
        $program -and $program.GetCurrentPattern($valuePattern).Current.Value -ceq './cpu worker' -and
            $argv -and $argv.GetCurrentPattern($valuePattern).Current.Value -ceq '["one arg","it''s $literal","","--child"]' -and
            $directory -and $directory.GetCurrentPattern($valuePattern).Current.Value -ceq '/tmp/work space' -and
            $seconds -and $seconds.GetCurrentPattern($valuePattern).Current.Value -ceq '2' -and
            $frequency -and $frequency.GetCurrentPattern($valuePattern).Current.Value -ceq '73' -and
            !(Find-Element 'Record CPU profile' $button)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $local = ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id
    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    $returnLink = "Return to CPU profile source pane $remote"
    Wait-Focus $remote
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Run-Palette 'CPU flame graph'
    Click-LaunchButton 'Capture from SSH'
    $null = Wait-Until 'launch command target' {
        if (Find-Element 'Linux executable' $editType) { return $true }
        $picker = Find-Element 'CPU profile target' $comboType
        if (!$picker) { return }
        try {
            $popup = $picker.GetCurrentPattern($expandPattern)
            if ($popup.Current.ExpandCollapseState -eq [System.Windows.Automation.ExpandCollapseState]::Collapsed) {
                $picker.SetFocus()
                $popup.Expand()
            } else {
                $choice = Find-Element 'Launch command' $listItemType
                if ($choice) { $choice.GetCurrentPattern($selectPattern).Select() }
            }
        } catch [System.Windows.Automation.ElementNotAvailableException] {}
    }
    Set-LaunchField 'Time limit in seconds' '2'
    Set-LaunchField 'Sampling frequency in Hz' '73'
    Set-LaunchField 'Working directory (defaults to home)' '/tmp/work space'
    Set-LaunchField 'Arguments (JSON array)' '["one arg","it''s $literal","","--child"]'
    # The review button becomes enabled after the app applies the executable edit.
    Set-LaunchField 'Linux executable' './cpu worker'
    Click-LaunchButton 'Review CPU profile'
    try {
        $null = Wait-Until 'review verified the full executable and literal arguments' {
            (Find-Element 'Executable "/tmp/work space/cpu worker"') -and
            (Find-Element 'Arguments ["one arg","it''s $literal","","--child"]')
        }
    } catch {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $names = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { $_.Current.Name } |
            Where-Object { $_ } | Select-Object -Last 40
        $wireSuffix = if ([IO.File]::Exists($wire)) {
            $sent = [IO.File]::ReadAllText($wire)
            $sent.Substring([Math]::Max(0, $sent.Length - 240))
        } else { '(no launch diagnostic reached the SSH peer)' }
        throw "$_ Visible controls: $($names -join ' | '). Wire suffix: $wireSuffix"
    }
    if ([IO.File]::Exists($marker)) { throw 'Review started the workload' }
    (Wait-CheckBox $autoReport Off).Toggle()
    $null = Wait-CheckBox $autoReport On
    $rawOption = Wait-Until 'raw perf recording option' {
        Find-Element 'Keep raw perf recording' ([System.Windows.Automation.ControlType]::CheckBox)
    }
    $rawOption.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $null = Wait-Until 'raw perf recording transfer acknowledged' {
        Find-Element 'Saves a .perf.data file next to the folded profile. The transfer can take up to 60 additional seconds.'
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Invoke-Button (Wait-Until 'PowerShell cannot record but offers the reviewed command source' {
        $record = Find-Element 'Record CPU profile' $button
        $link = Find-Element $returnLink
        if ($record -and !$record.Current.IsEnabled -and $link -and $link.Current.IsEnabled) { $link }
    })
    Wait-Focus $remote
    $null = Wait-Until 'return keeps approval for the exact executable and arguments' {
        $record = Find-Element 'Record CPU profile' $button
        $record -and $record.Current.IsEnabled -and !(Find-Element $returnLink) -and
            (Find-Element 'Executable "/tmp/work space/cpu worker"') -and
            (Find-Element 'Arguments ["one arg","it''s $literal","","--child"]')
    }
    $null = Wait-CheckBox 'Keep raw perf recording' On
    $null = Wait-CheckBox $autoReport On
    if ([IO.File]::Exists($marker)) { throw 'Returning to the command source started the workload' }
    Save-CpuSettings $draftSettings
    Click-LaunchButton ('Load settings' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Open CPU capture settings'
    $null = Wait-Until 'select the saved command settings' {
        [FixtureDialog]::SetFilename($dialog, $draftSettings, '') -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $draftSettings)
    }
    $null = Wait-Until 'load the saved command settings' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'command settings loaded' { Find-Element 'Loaded CPU capture settings' }
    Wait-LaunchedDraft
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'portable command settings have no previous source pane' {
        $review = Find-Element 'Review CPU profile' $button
        $review -and !$review.Current.IsEnabled -and !(Find-Element $returnLink)
    }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    Click-LaunchButton 'Review CPU profile'
    $null = Wait-Until 'fresh review restores recording approval and keeps the raw choice' {
        (Find-Element 'Record CPU profile' $button) -and
            (Find-Element 'Saves a .perf.data file next to the folded profile. The transfer can take up to 60 additional seconds.')
    }
    $null = Wait-CheckBox $autoReport Off
    Click-LaunchButton 'Record CPU profile'
    $dialog = Wait-Until 'owned CPU profile destination dialog' { Find-OwnedDialog 'Save CPU profile' }
    $null = Wait-Until 'enter a destination for folded samples' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $folded, 'cpu-profile.folded') -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $folded)
    }
    if ([IO.File]::Exists($marker)) { throw 'The workload started before destination confirmation' }
    $null = Wait-Until 'confirm recording destination' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the command is running on the reviewed SSH pane' { [IO.File]::Exists($marker) }
    Click-LaunchButton 'Stop and save profile'
    $rawPrefix = 'Raw perf recording saved to '
    $profileText = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Text)
    try {
        $null = Wait-Until 'stopped command profile was saved and opened' {
            if (!(Find-Element 'Captured CPU profile') -or
                !(Find-Element 'Command stopped by request') -or
                !(Find-Element '2 samples') -or ![IO.File]::Exists($folded)) { return }
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $profileText)) {
                $name = $item.Current.Name
                if ($name.StartsWith($rawPrefix, [StringComparison]::Ordinal) -and
                    [FixtureDialog]::SameFile($raw, $name.Substring($rawPrefix.Length))) {
                    return $true
                }
            }
        }
    } catch {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $names = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $profileText) |
            ForEach-Object { $_.Current.Name } |
            Where-Object { $_ -match 'profile|perf|samples|command|captur' } | Select-Object -Last 24
        throw "$_. Folded file exists: $([IO.File]::Exists($folded)). Raw file exists: $([IO.File]::Exists($raw)). Workload started: $([IO.File]::Exists($marker)). Profile controls: $($names -join ' | ')"
    }
    $lines = [IO.File]::ReadAllLines($folded)
    if (($lines -join '|') -cne 'cpu worker;child 1|cpu worker;main 1') {
        throw "The folded profile did not contain the parent and child samples: $lines"
    }
    $actual = [IO.File]::ReadAllBytes($raw)
    $expected = [Text.Encoding]::ASCII.GetBytes('PERFILE2') +
        [byte[]]@(0,255,13,10) + [Text.Encoding]::ASCII.GetBytes('raw perf fixture') + [byte]0
    if (($actual -join ',') -cne ($expected -join ',')) { throw 'The raw perf recording was not preserved byte for byte' }
    if ([IO.File]::Exists($reportPath)) { throw 'Loaded settings authorized a JSON report' }
    Save-LaunchedReport $reportPath
    $null = Wait-Until 'saving a CPU report associates it with the profile in history' {
        Find-RememberedReport $folded $reportPath
    }
    $proof = & $Cli verify-cpu-profile-report $folded $reportPath --perf-data $raw | ConvertFrom-Json
    $report = $proof.result.report
    $target = $report.reviewed.target
    $expectedArguments = @('one arg', 'it''s $literal', '', '--child')
    if ($LASTEXITCODE -ne 0 -or !$proof.ok -or $target.mode -ne 'command' -or
        $target.program -cne '/tmp/work space/cpu worker' -or $target.directory -cne '/tmp/work space' -or
        ($target.options.arguments -join [char]0) -cne ($expectedArguments -join [char]0) -or
        $report.workload.status -ne 'stopped' -or $report.samples -ne 2 -or
        !$report.reviewed.raw_perf_data_requested -or $report.raw_perf_data.bytes -ne $actual.Length -or
        ![FixtureDialog]::SameFile($raw, $proof.result.verified_perf_data_path)) {
        throw "Command capture report did not preserve the reviewed options and both files: $($proof | ConvertTo-Json -Depth 10 -Compress)"
    }
    if (Find-Element $compareOriginal $button) { throw 'A standalone profile has no original to compare' }
    [IO.File]::Delete($marker)
    Click-LaunchButton ('Repeat CPU profile' + [char]0x2026)
    Wait-LaunchedDraft
    Click-LaunchButton 'Back to flame graph'
    Open-LaunchedProfile
    Verify-LaunchedReport $reportPath
    Click-LaunchButton ('Repeat from report' + [char]0x2026)
    Wait-LaunchedDraft
    if ([IO.File]::Exists($marker)) { throw 'Opening a repeat draft launched the command' }
    Set-LaunchField 'Sampling frequency in Hz' '79'
    $null = Wait-Until 'use the edited frequency in the new review' {
        $frequency = Find-Element 'Sampling frequency in Hz' $editType
        $frequency -and $frequency.GetCurrentPattern($valuePattern).Current.Value -eq '79'
    }
    Click-LaunchButton 'Review CPU profile'
    $null = Wait-Until 'the fresh review retains the raw recording option' {
        (Find-Element 'Executable "/tmp/work space/cpu worker"') -and
            (Find-Element 'Saves a .perf.data file next to the folded profile. The transfer can take up to 60 additional seconds.')
    }
    (Wait-CheckBox $autoReport Off).Toggle()
    $null = Wait-CheckBox $autoReport On
    Click-LaunchButton 'Record CPU profile'
    $dialog = Wait-OwnedDialog 'Save CPU profile'
    if ([IO.File]::Exists($marker)) {
        throw 'The repeated workload started before destination approval'
    }
    $null = Wait-Until 'enter a new destination for the repeated profile' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $repeated, 'cpu-profile.folded') -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $repeated)
    }
    $null = Wait-Until 'confirm the repeated profile destination' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the repeated workload starts' { [IO.File]::Exists($marker) }
    Click-LaunchButton 'Stop and save profile'
    $null = Wait-Until 'the repeated profile and raw recording are saved' {
        [IO.File]::Exists($repeated) -and (Find-Element 'Captured CPU profile') -and
            [IO.File]::Exists([IO.Path]::ChangeExtension($repeated, 'perf.data'))
    }
    if ([IO.File]::ReadAllText($repeated) -cne [IO.File]::ReadAllText($folded) -or
        ([IO.File]::ReadAllBytes([IO.Path]::ChangeExtension($repeated, 'perf.data')) -join ',') -cne ($actual -join ',')) {
        throw 'The repeated profile did not preserve the folded stacks and raw recording'
    }
    $null = Wait-Until 'automatic CPU report linked to repeated capture' {
        [IO.File]::Exists($repeatedReport) -and (Find-RememberedReport $repeated $repeatedReport)
    }
    $check = & $Cli verify-cpu-profile-report $repeated $repeatedReport --perf-data ([IO.Path]::ChangeExtension($repeated, 'perf.data')) | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$check.ok -or $check.result.report.reviewed.target.options.frequency -ne 79) {
        throw 'The automatic report does not match the new folded and raw CPU capture'
    }
    $moved = Join-Path $State 'original profile moved.folded'
    [IO.File]::Move($folded, $moved)
    try {
        Click-LaunchButton $compareOriginal
        $null = Wait-Until 'the loaded original and repeated profiles are compared in order' {
            (Find-Element "Before${dot}launched workload.folded${dot}2 samples") -and
                (Find-Element "After${dot}repeated workload.folded${dot}2 samples") -and
                (Find-Element 'No changes in call stack sample shares.') -and
                (Find-SamplingComparison)
        }
    } finally {
        [IO.File]::Move($moved, $folded)
    }
    Click-LaunchButton 'Back to flame graph'
    $null = Wait-Until 'the repeated graph and its capture actions remain available' {
        (Find-Element 'repeated workload.folded') -and
            (Find-Element $compareOriginal $button) -and
            (Find-Element ('Repeat CPU profile' + [char]0x2026) $button)
    }
    Open-LaunchedProfile
    $null = Control @('close-pane','--pane',"$remote")
    $verifyReport = 'Verify capture report' + [char]0x2026
    $verifyRaw = 'Verify raw perf recording' + [char]0x2026
    $rawTitle = 'Choose raw perf recording'
    Verify-LaunchedReport $reportPath
    $foldedVerified = "Folded profile matches report$dot$($report.folded.bytes) bytes verified"
    $null = Wait-Until 'the verified report shows recorded metadata without SSH' {
        (Find-Element $foldedVerified) -and
            (Find-Element 'Executable /tmp/work space/cpu worker') -and
            (Find-Element ('2 seconds' + $dot + '73 Hz' + $dot + 'Frame pointers' + $dot + 'cpu-clock:u'))
    }
    $reportSettings = Join-Path $State 'CPU settings from report.json'
    Save-CpuSettings $reportSettings
    $cliSettings = Join-Path $State 'CPU settings from CLI.json'
    $null = & $Cli verify-cpu-profile-report $folded $reportPath --save-settings $cliSettings
    $saved = [Convert]::ToBase64String([IO.File]::ReadAllBytes($draftSettings))
    if ($LASTEXITCODE -ne 0 -or $saved -cne [Convert]::ToBase64String([IO.File]::ReadAllBytes($reportSettings)) -or
        $saved -cne [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliSettings))) {
        throw 'Draft, verified report, and CLI settings should contain the same inputs'
    }

    Click-LaunchButton 'Compare profiles'
    $dialog = Wait-OwnedDialog 'Open folded stacks'
    $null = Wait-Until 'choose the saved After profile' {
        [FixtureDialog]::SetFilename($dialog, $repeated, '')
    }
    $null = Wait-Until 'open the saved After profile' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the comparison carries the verified Before report' {
        (Find-Element ('2 seconds' + $dot + '73 Hz' + $dot + 'Frame pointers' + $dot + 'cpu-clock:u')) -and
            (Find-Element 'Capture report unavailable')
    }
    [IO.File]::Copy($repeatedReport, $verifiedAfterReport)
    Click-LaunchButton ('Verify After report' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Open CPU profile report'
    $null = Wait-Until 'select the After report' {
        [FixtureDialog]::SetFilename($dialog, $verifiedAfterReport, [IO.Path]::GetFileName($repeatedReport))
    }
    $null = Wait-Until 'verify the After report' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the saved pair shows both verified settings and their difference' {
        (Find-Element 'After capture report verified') -and (Find-SamplingComparison)
    }
    $comparisonPath = Join-Path $State 'comparison with capture context.json'
    Click-LaunchButton ('Export comparison' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save CPU profile comparison'
    $null = Wait-Until 'enter the comparison destination' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $comparisonPath, 'cpu-profile-comparison.json')
    }
    $null = Wait-Until 'save the comparison with capture context' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'comparison JSON is published' { [IO.File]::Exists($comparisonPath) }
    $savedComparison = [IO.File]::ReadAllText($comparisonPath) | ConvertFrom-Json
    if ($savedComparison.before.capture_report.reviewed.target.options.frequency -ne 73 -or
        $savedComparison.after.capture_report.reviewed.target.options.frequency -ne 79 -or
        ($savedComparison.sampling_differences -join ',') -cne 'frequency') {
        throw 'The comparison export did not retain both verified capture reports and the frequency difference'
    }
    $cliComparison = Join-Path $State 'offline comparison with capture context.json'
    $null = & $Cli compare-cpu-profiles $folded $repeated --before-report $reportPath --after-report $repeatedReport --output-file $cliComparison
    if ($LASTEXITCODE -ne 0 -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliComparison)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($comparisonPath))) {
        throw 'The offline and Windows comparison exports differ for the same verified reports'
    }
    $null = Wait-Until 'verifying a comparison report updates the remembered association' {
        (Find-RememberedReport $folded $reportPath) -and (Find-RememberedReport $repeated $verifiedAfterReport)
    }
    Close-FixtureApp $app
    $app = $null
    $app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui-restart.log')
    $window = Wait-InputWindow
    $local = ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id
    Wait-Text $local 'PS '
    Run-Palette 'Diagnostics overview'
    Click-LaunchButton 'Reopen launched workload.folded'
    $null = Wait-Until 'a CPU profile reopens offline with its verified report after restart' {
        (Find-Element 'CPU profile capture report') -and (Find-Element 'Executable /tmp/work space/cpu worker')
    }
    Click-LaunchButton 'Return to diagnostics overview'
    Choose-DiagnosticFileAction 'launched workload.folded' 'Use as baseline'
    # The flyout captures whether Compare is enabled when it opens.
    # Wait for the baseline to be committed before opening the next flyout.
    $null = Wait-Until 'the launched profile is the CPU comparison baseline' {
        Find-Element "Baseline${dot}launched workload.folded"
    }
    Choose-DiagnosticFileAction 'repeated workload.folded' 'Compare with baseline'
    $null = Wait-Until 'a history comparison restores the two verified frequencies' { Find-SamplingComparison }

    $validAfterReport = [IO.File]::ReadAllText($verifiedAfterReport)
    try {
        $invalidAfterReport = $validAfterReport | ConvertFrom-Json
        $invalidAfterReport.folded.sha256 = '0' * 64
        [IO.File]::WriteAllText($verifiedAfterReport, ($invalidAfterReport | ConvertTo-Json -Depth 10))
        Click-LaunchButton 'Return to diagnostics overview'
        Choose-DiagnosticFileAction 'repeated workload.folded' 'Compare with baseline'
        $null = Wait-Until 'a stale report warns only on the affected profile and keeps the comparison' {
            (Find-Element ('Saved capture report could not be verified' + $dot + 'Folded profile SHA-256 differs from the CPU profile report')) -and
            (Find-Element ('2 seconds' + $dot + '73 Hz' + $dot + 'Frame pointers' + $dot + 'cpu-clock:u')) -and
            !(Find-SamplingComparison)
        }
    } finally {
        [IO.File]::WriteAllText($verifiedAfterReport, $validAfterReport)
    }
    Click-LaunchButton 'Return to diagnostics overview'
    Choose-DiagnosticFileAction 'repeated workload.folded' 'Compare with baseline'
    $null = Wait-Until 'the remembered comparison recovers after restoring the report' { Find-SamplingComparison }
    Click-LaunchButton 'Back to flame graph'

    $changedRaw = Join-Path $State 'changed raw.data'
    $actual[0] = 0
    [IO.File]::WriteAllBytes($changedRaw, $actual)
    Verify-LaunchedRaw $changedRaw
    $null = Wait-Until 'same-size raw changes fail verification' {
        Find-Element 'Raw perf recording SHA-256 differs from the CPU profile report'
    }

    $renamedRaw = Join-Path $State 'renamed raw.data'
    [IO.File]::Move($raw, $renamedRaw)
    Verify-LaunchedRaw $renamedRaw
    try {
        $null = Wait-Until 'a raw file with matching contents is verified' {
            (Find-Element 'Raw perf recording matches report') -and
                (Find-VerifiedRaw $renamedRaw) -and
                (Find-Element 'Executable /tmp/work space/cpu worker')
        }
    } catch {
        $failure = $_
        $labels = try {
            Get-NativeTextLabels | Where-Object { $_ -match 'raw|perf|profile|report|executable' } |
                Select-Object -Last 24
        } catch { 'Unavailable' }
        $rawHash = try {
            (Get-FileHash -LiteralPath $renamedRaw -Algorithm SHA256 -ErrorAction Stop).Hash
        } catch { 'Unavailable' }
        $reportHash = try {
            ([IO.File]::ReadAllText($reportPath) | ConvertFrom-Json).raw_perf_data.sha256
        } catch { 'Unavailable' }
        throw "$failure. Selected raw file: $renamedRaw. SHA-256: $rawHash. Report SHA-256: $reportHash. Profile controls: $($labels -join ' | ')"
    }

    foreach ($choice in @(@{ Button = $verifyReport; Title = 'Open CPU profile report' },
                         @{ Button = $verifyRaw; Title = $rawTitle })) {
        Click-LaunchButton $choice.Button
        $dialog = Wait-OwnedDialog $choice.Title
        $null = Wait-Until "cancel $($choice.Title)" { [FixtureDialog]::ClickButton($dialog, 2) }
        $null = Wait-Until "canceling $($choice.Title) keeps the existing CPU evidence" {
            $ready = Find-Element $verifyReport $button
            $ready -and $ready.Current.IsEnabled -and
                (Find-Element 'CPU profile capture report') -and (Find-VerifiedRaw $renamedRaw)
        }
    }
    Verify-LaunchedRaw $changedRaw
    $null = Wait-Until 'a failed raw replacement keeps the previously verified raw recording' {
        (Find-Element 'Raw perf recording SHA-256 differs from the CPU profile report') -and
            (Find-VerifiedRaw $renamedRaw)
    }

    $badReport = Join-Path $State 'unmatched CPU report.json'
    $unmatched = Get-Content -LiteralPath $reportPath -Raw | ConvertFrom-Json
    $unmatched.folded.sha256 = '0' * 64
    [IO.File]::WriteAllText($badReport, ($unmatched | ConvertTo-Json -Depth 10))
    Verify-LaunchedReport $badReport
    $null = Wait-Until 'a failed report replacement keeps the report and verified raw recording' {
        (Find-Element 'Folded profile SHA-256 differs from the CPU profile report') -and
            (Find-Element 'CPU profile capture report') -and (Find-VerifiedRaw $renamedRaw)
    }
    $null = Wait-Until 'failed report verification keeps the saved association' {
        Find-RememberedReport $folded $reportPath
    }

    $nextReport = Join-Path $State 'alternate CPU report.json'
    $next = Get-Content -LiteralPath $reportPath -Raw | ConvertFrom-Json
    $next.raw_perf_data.sha256 = '0' * 64
    [IO.File]::WriteAllText($nextReport, ($next | ConvertTo-Json -Depth 10))
    Verify-LaunchedReport $nextReport
    $null = Wait-Until 'a valid new report replaces the association and clears the old raw verification' {
        (Find-Element $foldedVerified) -and (Find-Element 'CPU profile capture report') -and
            (Find-Element $verifyRaw $button) -and !(Find-VerifiedRaw) -and
            (Find-RememberedReport $folded $nextReport)
    }
    Verify-LaunchedReport $reportPath
    $null = Wait-Until 'restore the original report association for the stale-graph check' {
        Find-RememberedReport $folded $reportPath
    }
    Verify-LaunchedRaw $renamedRaw
    $null = Wait-Until 'verify the original raw recording against the restored report' {
        (Find-Element 'Raw perf recording matches report') -and (Find-VerifiedRaw $renamedRaw)
    }

    [IO.File]::WriteAllText($folded, ('replacement;child 1' + [char]10 + 'replacement;main 1' + [char]10))
    $replacement = Get-Content -LiteralPath $reportPath -Raw | ConvertFrom-Json
    $replacementBytes = [IO.File]::ReadAllBytes($folded)
    $replacement.folded.bytes = $replacementBytes.Length
    $digest = [Security.Cryptography.SHA256]::Create()
    try {
        $replacement.folded.sha256 = [BitConverter]::ToString($digest.ComputeHash($replacementBytes)).Replace('-', '').ToLowerInvariant()
    } finally { $digest.Dispose() }
    $replacementReport = Join-Path $State 'replacement report.json'
    [IO.File]::WriteAllText($replacementReport, ($replacement | ConvertTo-Json -Depth 10))
    Verify-LaunchedReport $replacementReport
    $null = Wait-Until 'matching changed disk bytes cannot verify a stale graph' {
        (Find-Element 'The folded profile changed after it was opened. Reopen it before verifying the report.') -and
            (Find-Element 'CPU profile capture report') -and
            (Find-VerifiedRaw $renamedRaw) -and
            (Find-RememberedReport $folded $reportPath)
    }
} finally {
    Close-FixtureApp $app
}

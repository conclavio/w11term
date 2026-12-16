param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$destination = Join-Path $State 'stopped capture.strace'
$started = [IO.File]::ReadAllText((Join-Path $State 'syscall-start-marker'))
$saveLabel = 'Trace and save' + [char]0x2026
$repeatLabel = 'Repeat capture' + [char]0x2026
$verifyLabel = 'Verify capture report' + [char]0x2026
$compareOriginal = 'Compare with original trace'
$saveSettings = 'Save settings' + [char]0x2026
$loadSettings = 'Load settings' + [char]0x2026
$settingsFile = Join-Path $State 'Syscall capture settings.json'
$cliSettings = Join-Path $State 'CLI trace settings.json'
$captureReport = Join-Path $State 'Stopped capture report.json'
$renamed = Join-Path $State 'Renamed saved trace.strace'
$repeated = Join-Path $State 'Repeated capture.strace'
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$textType = [System.Windows.Automation.ControlType]::Text
$byText = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $textType)
$rawId = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'syscall-original-text')
$dot = ' ' + [char]0xb7 + ' '

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Set-Field([string]$Name, [string]$Text) {
    $field = Wait-Until "'$Name' editor" { Find-Element $Name $edit }
    $field.SetFocus()
    $field = Wait-Until "focused '$Name' editor" {
        $item = Find-Element $Name $edit
        if ($item -and $item.Current.HasKeyboardFocus) { $item }
    }
    $field.GetCurrentPattern($value).SetValue($Text)
    $null = Wait-Until "'$Name' contains the entered value" {
        (Find-Element $Name $edit).GetCurrentPattern($value).Current.Value -ceq $Text
    }
}

function Read-Field([string]$Name) {
    $item = Find-Element $Name $edit
    if ($item) { $item.GetCurrentPattern($value).Current.Value }
}

function Wait-RepeatDraft {
    $null = Wait-Until 'the new tab has the original capture inputs and requires review' {
        $review = Find-Element 'Review syscall capture' $button
        $preset = Find-Element 'Syscall preset' ([System.Windows.Automation.ControlType]::ComboBox)
        if (!$review -or !$review.Current.IsEnabled -or !$preset) { return }
        $selected = @($preset.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
        (Read-Field 'Linux executable') -ceq '/bin/sh' -and
            (Read-Field 'Arguments (JSON array)') -ceq '["one argument","$literal","--flag"]' -and
            (Read-Field 'Working directory (optional)') -ceq '/home/test' -and
            (Read-Field 'Time limit (seconds)') -ceq '30' -and
            (Read-Field 'Trace output limit (MiB)') -ceq '1' -and
            (Read-Field 'Maximum string bytes') -ceq '64' -and
            $selected.Count -eq 1 -and $selected[0].Current.Name -ceq 'All calls' -and
            !(Find-Element $saveLabel $button)
    }
}

function Find-TraceText([string]$Prefix) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $byText)) {
        if ($item.Current.Name.StartsWith($Prefix)) { $item; return }
    }
}

function Test-VerifiedTraceReport([string]$Digest) {
    $verify = Find-Element $verifyLabel $button
    $repeat = Find-Element $repeatLabel $button
    $verify -and $verify.Current.IsEnabled -and $repeat -and $repeat.Current.IsEnabled -and
        (Find-Element "Capture coverage${dot}Partial${dot}Stopped by request") -and
        (Find-TraceText 'Recorded SSH ') -and (Find-Element "SHA-256 $Digest")
}

function Choose-Settings([string]$Path, [switch]$Save) {
    $title = if ($Save) { 'Save syscall capture settings' } else { 'Open syscall capture settings' }
    if ($Save) { Click $saveSettings } else { Click $loadSettings }
    $dialog = Wait-OwnedDialog $title
    if (!$Path) {
        $null = Wait-Until 'cancel the settings file picker' { [FixtureDialog]::ClickButton($dialog, 2) }
        return
    }
    $null = Wait-Until 'enter the settings filename' {
        if ($Save) { [FixtureDialog]::SetTimestampedFilename($dialog, $Path, 'syscall-capture-settings.json') }
        else { [FixtureDialog]::SetFilename($dialog, $Path, '') }
    }
    $null = Wait-Until 'accept the settings filename' { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Choose-Report([string]$Path, [string]$Trace, [switch]$Save, [string]$Side) {
    $ellipsis = [char]0x2026
    if ($Side) {
        Set-NativeExpansion 'Syscall comparison capture reports' $true
        Click "Verify $($Side.ToLowerInvariant()) capture report$ellipsis"
    } else {
        Set-NativeExpansion 'Syscall capture report' $true
        if ($Save) { Click "Save capture report$ellipsis" } else { Click $verifyLabel }
    }
    $title = if ($Save) { 'Save syscall capture report' } else { 'Open syscall capture report' }
    $dialog = Wait-OwnedDialog $title
    if (!$Path) {
        $null = Wait-Until 'cancel the capture report picker' { [FixtureDialog]::ClickButton($dialog, 2) }
        return
    }
    $suggestion = [IO.Path]::GetFileName($Trace) + '.json'
    $null = Wait-Until "enter the filename in '$title'" {
        [FixtureDialog]::SetFilename($dialog, $Path, $suggestion) -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $Path)
    }
    $null = Wait-Until 'accept the report filename' { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Open-SavedTrace([string]$Path) {
    Click ('Open syscall trace' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Open syscall trace'
    $null = Wait-Until 'enter the saved trace path' { [FixtureDialog]::SetFilename($dialog, $Path, '') }
    $null = Wait-Until 'open the saved trace' { [FixtureDialog]::ClickButton($dialog, 1) }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $local = (Sessions | Where-Object label -eq 'Palette PowerShell').id
    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remote
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Run-Palette 'Syscall trace viewer'
    Click ('Capture over SSH' + [char]0x2026)
    Select-NativeComboItem 'Syscall capture target' 'Attach to PID'
    Set-Field 'Linux process ID' '817'
    Click 'Find Linux process'
    $null = Wait-Until 'the running process search opens' { Find-Element 'Filter Linux processes' $edit }
    Click 'Go back in active view'
    $null = Wait-Until 'Back dismisses the search and keeps the typed PID' {
        !(Find-Element 'Filter Linux processes') -and (Read-Field 'Linux process ID') -eq '817'
    }
    Click 'Find Linux process'
    Click 'Next Linux processes'
    $null = Wait-Until 'last page of trace targets' {
        (Find-Element "Select PID 42${dot}worker" $button) -and !(Find-Element "Select PID 817${dot}daemon" $button)
    }
    Set-Field 'Filter Linux processes' '42'
    $null = Wait-Until 'PID search excludes a different process' {
        !(Find-Element 'Next Linux processes' $button) -and
        !(Find-Element "Select PID 817${dot}daemon" $button) -and
            (Find-Element "Select PID 42${dot}worker" $button)
    }
    Click "Select PID 42${dot}worker"
    $null = Wait-Until 'picking the running process updates the trace draft' {
        (Read-Field 'Linux process ID') -eq '42' -and !(Find-Element 'Filter Linux processes') -and
            !(Find-Element $saveLabel $button)
    }
    Set-Field 'Time limit (seconds)' '7'
    $null = Wait-Until 'review stays visible while editing the time limit' {
        Find-Element 'Review syscall capture' $button -Visible
    }
    Click 'Review syscall capture'
    $null = Wait-Until 'attach review is bounded and does not enable EXITKILL' {
        $argsLine = Find-TraceText 'strace '
        $argsLine -and $argsLine.Current.Name.Contains('"-p","42"') -and
            !$argsLine.Current.Name.Contains('--kill-on-exit') -and
            (Find-Element "PID 42${dot}/bin/sh" -Visible) -and (Find-TraceText '7 seconds') -and
            (Find-Element $saveLabel $button -Visible)
    }
    Click 'Go back in active view'
    $null = Wait-Until 'Back returns to the draft without losing the selected process or duration' {
        !(Find-Element $saveLabel $button) -and (Read-Field 'Linux process ID') -eq '42' -and
            (Read-Field 'Time limit (seconds)') -eq '7'
    }
    Click 'Review syscall capture'
    $null = Wait-Until 'the same process can be reviewed again' { Find-Element $saveLabel $button -Visible }
    if ([IO.File]::Exists($started)) { throw 'Review attached to the process' }
    Select-NativeComboItem 'Syscall capture target' 'Launch program'
    $null = Wait-Until 'switching modes invalidates the PID review' {
        (Find-Element 'Linux executable' $edit) -and !(Find-Element $saveLabel $button)
    }
    Set-Field 'Working directory (optional)' '/home/test'
    Set-Field 'Arguments (JSON array)' '["one argument","$literal","--flag"]'
    Set-Field 'Time limit (seconds)' '30'
    Set-Field 'Trace output limit (MiB)' '1'
    Set-Field 'Linux executable' '/bin/sh'
    Select-NativeComboItem 'Syscall preset' 'Files and descriptors'
    Click 'Review syscall capture'
    $null = Wait-Until 'command and initial bounds were reviewed' {
        (Find-Element 'Executable /bin/sh') -and
            (Find-Element 'Working directory /home/test') -and
            (Find-Element "30 seconds${dot}1 MiB${dot}128 bytes per string") -and
            (Find-TraceText 'Host key SHA256:')
    }
    if ([IO.File]::Exists($started)) { throw 'Review launched the remote command' }

    Choose-Settings $settingsFile -Save
    $null = Wait-Until 'the settings file is saved and the existing review is still available' {
        $prefix = "Saved syscall capture settings$dot"
        $notice = Find-TraceText $prefix
        $review = Find-Element $saveLabel $button
        $notice -and $review -and $review.Current.IsEnabled -and
            [FixtureDialog]::SameFile($settingsFile, $notice.Current.Name.Substring($prefix.Length))
    }
    $export = [IO.File]::ReadAllText($settingsFile)
    $settings = $export | ConvertFrom-Json
    if ($settings.schema_version -ne 1 -or
        @($settings.PSObject.Properties.Name).Count -ne 2 -or
        @($settings.options.PSObject.Properties.Name).Count -ne 7 -or
        $settings.options.program -cne '/bin/sh' -or
        $settings.options.directory -cne '/home/test' -or
        @($settings.options.arguments).Count -ne 3 -or
        $settings.options.arguments[0] -cne 'one argument' -or
        $settings.options.arguments[1] -cne '$literal' -or
        $settings.options.arguments[2] -cne '--flag' -or
        $settings.options.seconds -ne 30 -or $settings.options.max_mib -ne 1 -or
        $settings.options.string_size -ne 128 -or $settings.options.filter -cne 'files') {
        throw 'Windows exported different syscall inputs or included execution state'
    }
    $cliPreview = (Control @('preview-syscall-capture','--pane',"$remote",'--settings-file',$settingsFile)).plan
    if ($cliPreview.options.filter -cne 'files' -or
        ($cliPreview.options.arguments | ConvertTo-Json -Compress) -cne ($settings.options.arguments | ConvertTo-Json -Compress) -or
        $cliPreview.options.string_size -ne 128) {
        throw 'The CLI preview did not restore the Windows settings'
    }

    Choose-Settings $settingsFile -Save
    $null = Wait-Until 'the export refuses to replace an existing settings file' {
        Find-TraceText 'Saving new syscall capture settings'
    }
    if ([IO.File]::ReadAllText($settingsFile) -cne $export) { throw 'Saving replaced a settings file' }
    Choose-Settings
    $null = Wait-Until 'cancelling the settings picker preserves the review' {
        $review = Find-Element $saveLabel $button
        $review -and $review.Current.IsEnabled
    }
    $invalid = Join-Path $State 'invalid capture settings.json'
    $settings | Add-Member -NotePropertyName 'review_id' -NotePropertyValue 'stale-review'
    [IO.File]::WriteAllText($invalid, ($settings | ConvertTo-Json -Depth 8))
    Choose-Settings $invalid
    $null = Wait-Until 'the rejected settings leave the original review available' {
        $error = Find-TraceText 'Reading syscall capture settings JSON'
        $review = Find-Element $saveLabel $button
        $error -and $review -and $review.Current.IsEnabled
    }

    $createdSettings = & $Cli save-syscall-capture-settings --program /bin/sh --directory /home/test `
        --arg 'one argument' --arg '$literal' --arg '--flag' --seconds 30 --max-mib 1 --string-size 64 `
        --filter all --output-file $cliSettings | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$createdSettings.ok -or
        ![FixtureDialog]::SameFile($cliSettings, $createdSettings.result.path)) {
        throw 'Could not make the CLI settings fixture'
    }
    Choose-Settings $cliSettings
    $null = Wait-Until 'loading CLI settings replaces inputs and clears the previous review' {
        $prefix = "Loaded syscall capture settings$dot"
        $notice = Find-TraceText $prefix
        $field = Find-Element 'Maximum string bytes' $edit
        $combo = Find-Element 'Syscall preset' ([System.Windows.Automation.ControlType]::ComboBox)
        $preset = if ($combo) {
            $combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
        }
        $notice -and [FixtureDialog]::SameFile($cliSettings, $notice.Current.Name.Substring($prefix.Length)) -and
            $field -and $field.GetCurrentPattern($value).Current.Value -ceq '64' -and
            $preset -and $preset[0].Current.Name -ceq 'All calls' -and
            !(Find-Element $saveLabel $button)
    }
    if ([IO.File]::Exists($started)) { throw 'Saving or loading settings started the trace' }
    Click 'Review syscall capture'
    $null = Wait-Until 'new string size was reviewed' {
        Find-Element "30 seconds${dot}1 MiB${dot}64 bytes per string"
    }
    Set-Field 'Maximum string bytes' '96'
    $null = Wait-Until 'editing a bound invalidates the loaded settings review' { !(Find-Element $saveLabel $button) }
    Set-Field 'Maximum string bytes' '64'
    Click 'Review syscall capture'
    Click $saveLabel
    $dialog = Wait-Until 'owned syscall trace save dialog' { Find-OwnedDialog 'Save syscall trace' }
    if ([IO.File]::Exists($started)) { throw 'The command started before the destination was approved' }
    $null = Wait-Until 'enter the trace output path' { [FixtureDialog]::SetTimestampedFilename($dialog, $destination, 'syscall-trace.strace') }
    $null = Wait-Until 'confirm the trace output path' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'remote trace worker started' { [IO.File]::Exists($started) }
    $null = Wait-Until 'the running trace has a visible progress indicator and Stop' {
        (Find-Element 'Stop syscall capture' $button -Visible) -and
            (Find-VisibleProgressBar 'Syscall capture progress') -and (Find-CaptureClock 30)
    }
    $firstClock = Find-CaptureClock 30
    $null = Wait-Until 'the clock advances while the syscall trace is running' {
        $clock = Find-CaptureClock 30
        $clock -and $clock -cne $firstClock
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Run-Palette 'Diagnostics overview'
    $null = Wait-Until 'running syscall capture is visible from PowerShell' {
        (Find-Element 'Open Syscall capture activity' $button) -and (Find-Element 'Running')
    }
    Click 'Open Syscall capture activity'
    Click 'Stop syscall capture'
    $null = Wait-Until 'verified stopped trace is displayed in the viewer' {
        if (![IO.File]::Exists($destination)) { return }
        $saved = Find-TraceText 'Saved syscall trace'
        if (!$saved -or !$saved.Current.Name.Contains('Stopped by request')) { return }
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $original = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $rawId)
        $original -and $original.Current.Name.Contains('ENOENT') -and
            (Find-Element "Capture coverage${dot}Partial${dot}Stopped by request")
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Run-Palette 'Diagnostics overview'
    Wait-DiagnosticArtifact 'Saved syscall trace' $destination 'Stopped by request'
    Click 'Open Syscall capture activity'
    if (Find-Element $compareOriginal $button) {
        throw 'A standalone capture offered comparison with a nonexistent source'
    }
    $startStamp = [IO.File]::GetLastWriteTimeUtc($started)
    Set-NativeExpansion 'Syscall capture report' $true
    Click $repeatLabel
    Wait-RepeatDraft
    Press-Key 0x79 # F10 closes the repeat tab, leaving the original trace open.
    $null = Wait-Until 'the original capture remains open' { Find-TraceText 'stopped capture.strace' }
    Choose-Report $captureReport $destination -Save
    $null = Wait-Until 'the new capture report is saved' {
        $prefix = "Saved syscall capture report$dot"
        $notice = Find-TraceText $prefix
        $notice -and [FixtureDialog]::SameFile($captureReport, $notice.Current.Name.Substring($prefix.Length))
    }
    $captureHistory = Join-Path $env:W11TERM_DATA_DIR 'recent-diagnostics.json'
    $null = Wait-Until 'the report saved by the capture viewer enters history' {
        $entries = ([IO.File]::ReadAllText($captureHistory) | ConvertFrom-Json).entries
        $entries | Where-Object { $_.paths.Count -eq 1 -and $_.capture_report -and
            [FixtureDialog]::SameFile($_.paths[0], $destination) -and
            [FixtureDialog]::SameFile($_.capture_report, $captureReport) }
    }
    $reportSettings = Join-Path $State 'verified syscall settings.json'
    $verified = & $Cli verify-syscall-capture-report $destination $captureReport --save-settings $reportSettings | ConvertFrom-Json
    $report = $verified.result.report
    if ($LASTEXITCODE -ne 0 -or !$verified.ok -or $report.stop_reason -cne 'stopped' -or
        $report.reviewed.program -cne '/bin/sh' -or $report.reviewed.directory -cne '/home/test' -or
        $report.reviewed.options.string_size -ne 64) {
        throw 'The Windows report did not verify with the reviewed options in the CLI'
    }
    if (![FixtureDialog]::SameFile($reportSettings, $verified.result.settings_path) -or
        [IO.File]::ReadAllText($reportSettings) -cne [IO.File]::ReadAllText($cliSettings)) {
        throw 'The verified syscall report did not reproduce the original settings file'
    }

    [IO.File]::Copy($destination, $renamed)
    Open-SavedTrace $renamed
    $null = Wait-Until 'the renamed trace is open' { Find-TraceText 'Renamed saved trace.strace' }
    Set-NativeExpansion 'Syscall capture report' $true
    if ((Find-Element ('Save capture report' + [char]0x2026) $button) -or (Find-Element $repeatLabel $button)) {
        throw 'An imported trace inherited report actions from the original capture'
    }
    Choose-Report $captureReport $renamed
    $null = Wait-Until 'the renamed trace matches the report and shows the recorded details' {
        (Find-TraceText "Trace file matches report$dot") -and
            (Find-Element "Capture coverage${dot}Partial${dot}Stopped by request") -and
            (Find-Element 'Executable /bin/sh') -and
            (Find-Element 'Working directory /home/test') -and
            (Find-TraceText 'Recorded SSH ') -and
            (Find-Element "SHA-256 $($report.sha256)")
    }
    $null = Wait-Until 'verifying the report remembers it under the renamed trace' {
        $entries = ([IO.File]::ReadAllText($captureHistory) | ConvertFrom-Json).entries
        $entries | Where-Object { $_.paths.Count -eq 1 -and $_.capture_report -and
            [FixtureDialog]::SameFile($_.paths[0], $renamed) -and
            [FixtureDialog]::SameFile($_.capture_report, $captureReport) }
    }
    Choose-Report '' $renamed
    $null = Wait-Until 'canceling replacement keeps the verified report and Repeat available' {
        Test-VerifiedTraceReport $report.sha256
    }

    $wrongReportPath = Join-Path $State 'Wrong syscall capture checksum.json'
    $wrongReport = [IO.File]::ReadAllText($captureReport) | ConvertFrom-Json
    $wrongReport.sha256 = '0' * 64
    [IO.File]::WriteAllText($wrongReportPath, ($wrongReport | ConvertTo-Json -Depth 9))
    Choose-Report $wrongReportPath $renamed
    $null = Wait-Until 'a wrong replacement reports the checksum error and preserves the verified report' {
        (Find-TraceText 'Trace SHA-256 differs from the syscall capture report') -and
            (Test-VerifiedTraceReport $report.sha256)
    }
    $entry = ([IO.File]::ReadAllText($captureHistory) | ConvertFrom-Json).entries |
        Where-Object { $_.paths.Count -eq 1 -and [FixtureDialog]::SameFile($_.paths[0], $renamed) } |
        Select-Object -First 1
    if (!$entry.capture_report -or ![FixtureDialog]::SameFile($entry.capture_report, $captureReport)) {
        throw 'A failed replacement changed the remembered capture report'
    }
    Click $repeatLabel
    Wait-RepeatDraft
    Click 'Review syscall capture'
    $null = Wait-Until 'a fresh review is available on the live SSH pane' {
        (Find-Element $saveLabel $button) -and (Find-TraceText 'Host key SHA256:')
    }
    if ([IO.File]::GetLastWriteTimeUtc($started) -ne $startStamp) {
        throw 'Repeating or reviewing a capture started a remote command before destination approval'
    }
    Click $saveLabel
    $dialog = Wait-OwnedDialog 'Save syscall trace'
    if ([IO.File]::GetLastWriteTimeUtc($started) -ne $startStamp) {
        throw 'The repeated command started before the new destination was approved'
    }
    $null = Wait-Until 'enter the repeat trace path' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $repeated, 'syscall-trace.strace')
    }
    $null = Wait-Until 'confirm the repeat trace path' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the repeated remote command starts' {
        [IO.File]::GetLastWriteTimeUtc($started) -gt $startStamp
    }
    Click 'Stop syscall capture'
    $null = Wait-Until 'the repeat capture is saved and displayed' {
        [IO.File]::Exists($repeated) -and (Find-TraceText 'Repeated capture.strace')
    }
    $moved = Join-Path $State 'Original moved after opening.strace'
    [IO.File]::Move($renamed, $moved)
    try {
        Click $compareOriginal
        $null = Wait-Until 'comparison uses both loaded traces without reopening the original file' {
            (Find-Element "Working${dot}Renamed saved trace.strace") -and
                (Find-Element "Failing${dot}Repeated capture.strace") -and
                (Find-Element "Working capture${dot}Partial${dot}Stopped by request") -and
                (Find-Element "Failing capture${dot}Partial${dot}Stopped by request") -and
                (Find-Element 'No differences found in the available records.')
        }
    } finally {
        [IO.File]::Move($moved, $renamed)
    }
    Press-Key 0x79 # Close the comparison tab and return to the repeated result.
    $null = Wait-Until 'the repeated capture remains open' {
        (Find-TraceText 'Repeated capture.strace') -and (Find-Element $compareOriginal $button)
    }
    Open-SavedTrace $destination
    $null = Wait-Until 'opening a different file clears the repeat comparison' {
        (Find-TraceText 'stopped capture.strace') -and !(Find-Element $compareOriginal $button)
    }
    Press-Key 0x79
    $null = Wait-Until 'the imported trace and report remain open' {
        (Find-TraceText 'Renamed saved trace.strace') -and (Find-TraceText 'Recorded SSH ')
    }
    $modified = [IO.File]::ReadAllBytes($renamed)
    $modified[0] = [byte]($modified[0] -bxor 1)
    [IO.File]::WriteAllBytes($renamed, $modified)
    Choose-Report $captureReport $renamed
    $null = Wait-Until 'the modified file is rejected while the loaded trace retains its verification' {
        (Find-TraceText 'Trace SHA-256 differs from the syscall capture report') -and
            (Test-VerifiedTraceReport $report.sha256)
    }

    [IO.File]::Copy($destination, $renamed, $true)
    $filesReportPath = Join-Path $State 'File preset capture report.json'
    $filesReport = [IO.File]::ReadAllText($captureReport) | ConvertFrom-Json
    $filesReport.reviewed.options.filter = 'files'
    $filesReport.reviewed.strace_arguments = @($filesReport.reviewed.strace_arguments | ForEach-Object {
        if ($_ -ceq 'trace=all') { 'trace=%file,%desc,%process' } else { $_ }
    })
    [IO.File]::WriteAllText($filesReportPath, ($filesReport | ConvertTo-Json -Depth 9))
    $difference = "Different capture presets${dot}Working All calls${dot}Failing Files and descriptors"
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','syscall-trace',
        '--file',$destination,'--compare-with',$renamed)
    Click 'Compare summaries'
    $null = Wait-Until 'the initial imported comparison has a summary' {
        (Find-Element 'Syscall summary comparison sort') -and !(Find-TraceText 'Working capture')
    }
    Click 'Back to call comparison'
    Choose-Report $filesReportPath $renamed -Side 'Failing'
    $null = Wait-Until 'the failing side shows its newly attached coverage' {
        (Find-Element "Failing capture${dot}Partial${dot}Stopped by request") -and
            !(Find-TraceText 'Working capture') -and !(Find-TraceText 'Different capture presets')
    }
    Choose-Report $captureReport $destination -Side 'Working'
    $null = Wait-Until 'both attached capture outcomes are visible' {
        (Find-Element "Working capture${dot}Partial${dot}Stopped by request") -and
            (Find-Element "Failing capture${dot}Partial${dot}Stopped by request") -and
            (Find-Element $difference)
    }
    Click 'Compare summaries'
    $null = Wait-Until 'the cached summary reflects both capture outcomes' {
        (Find-Element 'Syscall summary comparison sort') -and
            (Find-Element "Working capture${dot}Partial${dot}Stopped by request") -and
            (Find-Element "Failing capture${dot}Partial${dot}Stopped by request") -and
            (Find-Element $difference)
    }
    $summaryExport = Join-Path $State 'Native syscall coverage.json'
    Click ('Export summary comparison' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save syscall summary comparison'
    $null = Wait-Until 'enter capture summary output filename' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $summaryExport, 'syscall-summary-comparison.json')
    }
    $null = Wait-Until 'save capture summary output' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'capture summary output saved' {
        (Find-TraceText 'Saved syscall summary comparison to ') -and [IO.File]::Exists($summaryExport)
    }
    $console = Join-Path $State 'CLI syscall coverage.json'
    $null = & $Cli compare-syscall-summaries --working $destination --working-report $captureReport `
        --failing $renamed --failing-report $filesReportPath --output-file $console
    if ($LASTEXITCODE -ne 0 -or [IO.File]::ReadAllText($summaryExport) -cne [IO.File]::ReadAllText($console)) {
        throw 'Native and CLI syscall comparisons differ after attaching both capture reports'
    }
    Click 'Back to call comparison'
    Click 'Swap working and failing traces'
    $null = Wait-Until 'swapping runs reverses the preset labels' {
        Find-Element "Different capture presets${dot}Working Files and descriptors${dot}Failing All calls"
    }
    Choose-Report $captureReport $renamed -Side 'Working'
    $null = Wait-Until 'matching presets clear the mismatch' {
        (Find-TraceText "Working trace matches report$dot") -and !(Find-TraceText 'Different capture presets')
    }

    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Run-Palette 'Diagnostics overview'
    Click 'Reopen stopped capture.strace'
    Set-NativeExpansion 'Syscall capture report' $true
    $null = Wait-Until 'Recent diagnostics reopens the original trace with its report' {
        Test-VerifiedTraceReport $report.sha256
    }
    $originalReport = [IO.File]::ReadAllText($captureReport)
    Click $repeatLabel
    Wait-RepeatDraft
    Click 'Review syscall capture'

    # Captures require a new file. Move the old trace aside but leave its Recent entry and report.
    [IO.File]::Move($destination, (Join-Path $State 'Original capture before recapture.strace'))
    [IO.File]::Delete($started)
    Click $saveLabel
    $dialog = Wait-OwnedDialog 'Save syscall trace'
    $null = Wait-Until 'enter the original trace path again' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $destination, 'syscall-trace.strace')
    }
    $null = Wait-Until 'confirm reusing the original trace path' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the same-path recapture starts' { [IO.File]::Exists($started) }
    Click 'Stop syscall capture'
    $null = Wait-Until 'the new capture is saved at the original path' {
        [IO.File]::Exists($destination) -and (Find-TraceText 'Saved syscall trace') -and
            (Find-TraceText 'stopped capture.strace')
    }
    $null = Wait-Until 'Recent diagnostics records the new trace without the previous report link' {
        # Allow the app to replace the history while this probe observes the previous version.
        $sharing = [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
        try {
            $stream = [IO.File]::Open($captureHistory, [IO.FileMode]::Open, [IO.FileAccess]::Read, $sharing)
        } catch [IO.FileNotFoundException] {
            return
        } catch [IO.IOException] {
            if (($_.Exception.HResult -band 0xffff) -in 32,33) { return }
            throw
        }
        $reader = [IO.StreamReader]::new($stream)
        try { $entries = ($reader.ReadToEnd() | ConvertFrom-Json).entries } finally { $reader.Dispose() }
        $entry = $entries | Where-Object { $_.paths.Count -eq 1 -and
            [FixtureDialog]::SameFile($_.paths[0], $destination) } | Select-Object -First 1
        $entry -and !$entry.capture_report
    }
    if ([IO.File]::ReadAllText($captureReport) -cne $originalReport) {
        throw 'The recapture changed the previous capture report file'
    }
} finally {
    Close-FixtureApp $app
}

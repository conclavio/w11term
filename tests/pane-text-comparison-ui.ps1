param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard.txt'
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_SFTP_PICKER_SMOKE_DIR = $State
$dot = ' ' + [char]0xb7 + ' '
$ellipsis = [char]0x2026
$compare = 'Compare visible pane text with reference'
$archive = Join-Path $State 'pane comparison.w11diff'

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Wait-Differences {
    $null = Wait-Until 'the two captured texts without hidden or later output' {
        $item = Find-Element 'Text differences'
        if (!$item) { return }
        $text = $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
        $text.Contains('build=ssh-before') -and $text.Contains('build=local-after') -and
            !$text.Contains('changed-after-capture') -and !$text.Contains('hidden-field')
    }
}
function Save-Comparison([string]$Title, [string]$Path) {
    $dialog = Wait-OwnedDialog $Title
    Enter-OpenDialogPath $dialog $Path
    $null = Wait-Until 'confirm export' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'saved the comparison' {
        $prefix = 'Saved comparison to '
        foreach ($label in Get-NativeTextLabels) {
            if ($label.StartsWith($prefix, [StringComparison]::Ordinal) -and
                [FixtureDialog]::SameFile($Path, $label.Substring($prefix.Length))) { return $true }
        }
    }
}
function Choose-ReferenceFile([string]$Path) {
    Run-PaletteAfterDialog "Use local file as pane text reference$ellipsis"
    $title = 'Choose a local file to compare'
    $dialog = Wait-OwnedDialog $title
    if ($Path) { Enter-OpenDialogPath $dialog $Path }
    $id = if ($Path) { 1 } else { 2 }
    $null = Wait-Until 'dismiss local reference picker' { [FixtureDialog]::ClickButton($dialog, $id) }
    $null = Wait-Until 'local reference picker closed' { !(Find-OwnedDialog $title) }
}
function Send-Bytes([int]$Pane,[string]$Text) {
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Text))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$encoded)
}
function Read-Differences {
    $item = Find-Element 'Text differences'
    if (!$item) { return '' }
    $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','110','--rows','32') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','end-of-ssh')
    Run-Palette 'Use visible pane text as reference'
    $null = Wait-Until 'reference confirmation' {
        Find-Element "Pane text reference set$($dot)Pane $ssh$($dot)palette-ssh"
    }
    Run-Palette $compare
    $null = Wait-Until 'identical snapshots in the same pane' { Find-Element 'The captured text is identical.' }
    Click 'Use first capture as pane text reference'
    Send-Bytes $ssh ([string][char]27 + '[2J' + [char]27 + '[Hchanged-after-capture')
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','changed-after-capture')
    Click 'Refresh current pane'
    $null = Wait-Until 'refresh against the same SSH pane retains the first pin' {
        $text = Read-Differences
        (Find-Element 'First capture is the pane text reference' $button) -and
            $text.Contains('build=ssh-before') -and $text.Contains('changed-after-capture') -and
            !$text.Contains('hidden-field')
    }
    Click 'Close comparison'
    $null = Wait-Until 'return to the terminal' { !(Find-Element 'Close comparison' $button) }
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    Send-Bytes $local ('function global:prompt { "PS fixture> " }; "build=local-" + "after"' + [char]13)
    $null = Control @('wait-for-text','--pane',"$local",'--regex','--timeout','15','build=local-after *\r?\nPS fixture>')
    $cliArchive = Join-Path $State 'cli pair.w11diff'
    $login = (Control @('get-text','--pane',"$ssh")).connection_generation
    $check = @('compare-pane-text','--pane',"$local",'--against-pane',"$ssh",'--save-comparison',$cliArchive)
    $stale = & $Cli --pid $app.Id @check --against-connection-generation ($login + 1) | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $stale.ok -or $stale.error -notlike '*connection changed*' -or [IO.File]::Exists($cliArchive)) {
        throw 'A stale reference login must fail before publishing the comparison'
    }
    $pairReport = & $Cli --pid $app.Id @check --against-connection-generation $login --wait 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$pairReport.ok -or $pairReport.result.matches -or
        !$pairReport.result.wait.timed_out -or $pairReport.result.wait.frames_checked -lt 1 -or
        $pairReport.result.before.pane -ne $ssh -or $pairReport.result.after.pane -ne $local -or
        $pairReport.result.before.connection_generation -ne $login -or
        $pairReport.result.first_difference.reason -ne 'content' -or
        ($pairReport | ConvertTo-Json -Depth 8).Contains('changed-after-capture')) {
        throw 'Expected a difference on the original SSH and local logins without text in the reply'
    }
    $reuse = @('compare-pane-text','--pane',"$local",'--against-comparison',$cliArchive)
    $priorSsh = Control ($reuse + @('--side','before'))
    $reusedArchive = Join-Path $State 'from saved.w11diff'
    $priorLocal = Control ($reuse + @('--side','after','--wait','5','--save-comparison',$reusedArchive))
    if ($priorSsh.matches -or !$priorLocal.matches -or $priorLocal.before.kind -ne 'comparison' -or
        $priorLocal.before.side -ne 'after' -or $priorSsh.before.side -ne 'before') {
        throw 'The CLI must compare against the requested side of the saved pair'
    }
    $savedPair = [IO.File]::ReadAllText($reusedArchive) | ConvertFrom-Json
    if ($savedPair.before.text -cne $savedPair.after.text -or
        $savedPair.before.label -cne "Reference$($dot)Saved$($dot)Pane $local$($dot)Palette PowerShell") {
        throw 'The new comparison must keep the saved capture and identify its source'
    }
    Wait-Focus $local
    # Compare the current pair directly, without replacing the earlier SSH reference.
    $pair = 'Compare selected pane with active pane'
    Picker-Query 'Palette PowerShell'
    $null = Wait-Until 'cannot compare a pane with itself' {
        $item = Find-Element $pair $button
        $item -and !$item.Current.IsEnabled
    }
    (Find-Element 'Find pane').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('palette-ssh')
    Click $pair
    $null = Wait-Until 'the active PowerShell pane compared with the updated SSH pane' {
        $item = Find-Element 'Text differences'
        if (!$item) { return }
        $text = $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
        (Find-Element "Reference$($dot)Pane $local$($dot)Palette PowerShell") -and
            (Find-Element "Current$($dot)Pane $ssh$($dot)palette-ssh") -and
            $text.Contains('changed-after-capture') -and $text.Contains('build=local-after') -and
            !$text.Contains('build=ssh-before')
    }
    $clear = [string][char]27 + '[2J' + [char]27 + '[H'
    Send-Bytes $ssh ($clear + 'updated-peer')
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','updated-peer')
    if (!(Read-Differences).Contains('changed-after-capture')) { throw 'Comparison changed without refresh' }
    Click 'Refresh both panes'
    $null = Wait-Until 'refresh captures new SSH output and the original PowerShell pane' {
        $text = Read-Differences
        $text.Contains('updated-peer') -and $text.Contains('build=local-after') -and
            !$text.Contains('changed-after-capture')
    }
    Send-Bytes $ssh $clear
    $null = Wait-Until 'empty SSH pane' {
        [string]::IsNullOrWhiteSpace((Control @('get-text','--pane',"$ssh")).text)
    }
    Click 'Refresh both panes'
    $null = Wait-Until 'an empty pane keeps the last good comparison available to save' {
        $save = Find-Element "Save reopenable comparison$ellipsis" $button
        $save -and $save.Current.IsEnabled -and (Read-Differences).Contains('updated-peer') -and
            ((Get-NativeTextLabels) -join ' | ').Contains('Kept the previous comparison.')
    }
    Click 'Close comparison'
    Wait-Focus $local
    Run-PaletteAfterDialog $compare
    Wait-Differences
    if (Find-Element 'Refresh both panes' $button) { throw 'A pinned snapshot cannot refresh both panes' }
    Click "Save reopenable comparison$ellipsis"
    Save-Comparison 'Save reopenable file comparison' $archive
    $original = [IO.File]::ReadAllBytes($archive)
    $data = [IO.File]::ReadAllText($archive) | ConvertFrom-Json
    if (!$data.before.text.Contains('build=ssh-before') -or $data.before.text.Contains('hidden-field') -or
        $data.before.text.Contains('changed-after-capture') -or !$data.after.text.Contains('build=local-after') -or
        !$data.before.label.Contains("Pane $ssh$dot") -or !$data.after.label.Contains("Pane $local$dot")) {
        throw 'The archive must contain the exact captured sides and their original pane labels'
    }
    $null = Control @('compare-pane-text','--pane',"$local",'--against-comparison',$archive,'--side','after','--require-match')
    Click 'Close comparison'
    Run-PaletteAfterDialog 'Clear pane text reference'
    $null = Wait-Until 'reference cleared' { Find-Element 'Pane text reference cleared' }
    Run-Palette "Open saved file comparison$ellipsis"
    $dialog = Wait-OwnedDialog 'Open saved file comparison'
    Enter-OpenDialogPath $dialog $archive
    $null = Wait-Until 'open saved pane comparison' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-Differences
    if (Find-Element 'Refresh both panes' $button) { throw 'An archived comparison cannot refresh' }
    if (Find-Element 'Refresh current pane' $button) { throw 'An archive cannot supply a live pane' }
    $report = Join-Path $State 'pane report.txt'
    Click "Save full differences$ellipsis"
    Save-Comparison 'Save pane comparison as text' $report
    $text = [IO.File]::ReadAllText($report)
    if (!$text.StartsWith('Pane text comparison') -or !$text.Contains('build=local-after') -or
        !$text.Contains('build=ssh-before') -or $text.Contains('hidden-field')) { throw 'Incorrect text export' }
    # The saved first side survives the original SSH viewport being overwritten.
    Click 'Use first capture as pane text reference'
    $null = Wait-Until 'first side pinned from the archive' {
        (Find-Element 'First capture is the pane text reference' $button) -and
            (Find-Element "Pane text reference set$($dot)Saved$($dot)Pane $ssh$($dot)palette-ssh")
    }
    Click 'Close comparison'
    Run-PaletteAfterDialog $compare
    Wait-Differences
    $null = Wait-Until 'saved reference identified in the new comparison' {
        Find-Element "Reference$($dot)Saved$($dot)Pane $ssh$($dot)palette-ssh"
    }
    # Promote the local side without changing the open comparison, then compare again.
    Click 'Use second capture as pane text reference'
    $null = Wait-Until 'second side pinned' { Find-Element 'Second capture is the pane text reference' $button }
    Wait-Differences
    Click 'Close comparison'
    Run-PaletteAfterDialog $compare
    $null = Wait-Until 'live capture matches the promoted local side' { Find-Element 'The captured text is identical.' }
    Click 'Close comparison'
    Run-PaletteAfterDialog 'Clear pane text reference'
    if (![Collections.StructuralComparisons]::StructuralEqualityComparer.Equals($original, [IO.File]::ReadAllBytes($archive))) {
        throw 'Pinning modified the saved comparison'
    }
    $null = Wait-Until 'ready for a file reference' { Find-Element 'Pane text reference cleared' }
    $file = Join-Path $State 'known good.txt'
    [IO.File]::WriteAllText($file, $data.after.text, [Text.UTF8Encoding]::new($false))
    Choose-ReferenceFile $file
    $null = Wait-Until 'only the filename is shown' {
        Find-Element "Pane text reference set$($dot)File$($dot)known good.txt"
    }
    [IO.File]::WriteAllBytes($file, [byte[]](65,0,66))
    Choose-ReferenceFile $file
    $null = Wait-Until 'rejected binary reference' {
        (Get-NativeTextLabels) -like 'Could not set pane text reference.*NUL bytes*'
    }
    Choose-ReferenceFile ''
    Run-PaletteAfterDialog $compare
    $null = Wait-Until 'the original file snapshot survived the edit, error and cancellation' {
        (Find-Element 'The captured text is identical.') -and
            (Find-Element "Reference$($dot)File$($dot)known good.txt")
    }
    Click 'Close comparison'
    $unix = Join-Path $State 'unix.txt'
    [IO.File]::WriteAllText($unix, ('2026-12-13T12:34:00Z ' + $data.after.text))
    $timed = Control @('compare-pane-text','--pane',"$local",'--against-file',$unix,'--ignore-timestamps','--wait','3','--require-match')
    if (!$timed.matches -or $timed.exact_output_matches -or !$timed.ignore_timestamps -or $timed.wait.timed_out) {
        throw 'Pane wait and final report must apply the same timestamp settings'
    }
    $lf = $data.after.text.Replace("`r`n","`n") + "`n"
    [IO.File]::WriteAllText($unix, $lf, [Text.UTF8Encoding]::new($false))
    $fileCheck = @('compare-pane-text','--pane',"$local",'--against-file',$unix)
    $exact = Control $fileCheck
    $normalizedCheck = Control ($fileCheck + @('--ignore-line-endings','--require-match'))
    if ($exact.matches -or $exact.first_difference.reason -ne 'line-ending' -or !$normalizedCheck.matches) {
        throw 'The CLI must distinguish exact and line-ending-insensitive comparisons'
    }
    # The timestamp and LF differences can mask each other. Both controls
    # should be available even before either one changes the visible rows.
    $stamp = '2026-12-13T12:34:00Z'
    $lf = $stamp + ' ' + $lf
    [IO.File]::WriteAllText($unix, $lf, [Text.UTF8Encoding]::new($false))
    $both = Control ($fileCheck + @('--ignore-line-endings','--ignore-timestamps','--require-match'))
    if (!$both.matches -or $both.exact_output_matches) { throw 'Expected a match only after both adjustments' }
    Choose-ReferenceFile $unix
    $null = Wait-Until 'LF transcript loaded' { Find-Element "Pane text reference set$($dot)File$($dot)unix.txt" }
    Run-Palette $compare
    $null = Wait-CheckBox 'Ignore timestamps' Off
    $toggle = Wait-CheckBox 'Ignore line endings' Off
    $null = Wait-Until 'exact comparison shows the original timestamp' { (Read-Differences).Contains($stamp) }
    $toggle.Toggle()
    $null = Wait-CheckBox 'Ignore line endings' On
    $null = Wait-Until 'timestamp still differs after normalizing endings' { (Read-Differences).Contains($stamp) }
    (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
    $match = 'The captured text matches when timestamps and line endings are ignored.'
    $null = Wait-Until 'the Linux and Windows output matches' { Find-Element $match }
    $normalized = Join-Path $State 'line changes.txt'
    Click "Save full differences$ellipsis"
    Save-Comparison 'Save pane comparison as text' $normalized
    $text = [IO.File]::ReadAllText($normalized)
    if (!$text.Contains('Timestamps and line endings ignored') -or !$text.Contains($match)) {
        throw 'The text report lost the selected comparison modes'
    }
    $unchanged = Join-Path $State 'exact.w11diff'
    Click "Save reopenable comparison$ellipsis"
    Save-Comparison 'Save reopenable file comparison' $unchanged
    $raw = [IO.File]::ReadAllText($unchanged) | ConvertFrom-Json
    if ($raw.before.text -cne $lf -or $raw.after.text -cne $data.after.text) { throw 'The archive lost original endings' }
    (Wait-CheckBox 'Ignore line endings' On).Toggle()
    $null = Wait-Until 'only endings differ and changed lines retain their timestamps' {
        (Read-Differences).Contains($stamp) -and !(Find-Element $match)
    }
    (Wait-CheckBox 'Ignore timestamps' On).Toggle()
    $null = Wait-CheckBox 'Ignore timestamps' Off
    $null = Wait-Until 'restore exact differences' { Find-Element 'Text differences' }
    Click 'Use second capture as pane text reference'
    $null = Wait-Until 'second capture is pinned for the next comparison' {
        Find-Element 'Second capture is the pane text reference' $button
    }
    [IO.File]::WriteAllText($unix, 'changed on disk')
    Send-Bytes $local ('"refreshed-" + "output"' + [char]13)
    $null = Control @('wait-for-text','--pane',"$local",'--regex','--timeout','15','refreshed-output *\r?\nPS fixture>')
    $later = Control ($reuse + @('--side','after'))
    $offline = & $Cli check-file-comparison $cliArchive --require-match | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$offline.ok -or $offline.result.kind -ne 'pane' -or
        $offline.result.first_difference.line -ne $pairReport.result.first_difference.line -or
        $offline.result.first_difference.reason -ne $pairReport.result.first_difference.reason -or
        $offline.result.after.bytes -ne $pairReport.result.after.bytes) {
        throw 'The offline comparison must reproduce the original two-pane check'
    }
    if ($later.matches -or $later.before.bytes -ne $priorLocal.before.bytes) {
        throw 'Reusing an archive must keep the original capture when the recorded pane changes'
    }
    Click 'Refresh current pane'
    $null = Wait-Until 'only the local capture changed and the previous pin stays on its snapshot' {
        (Read-Differences).Contains('refreshed-output') -and
            (Find-Element "Reference$($dot)File$($dot)unix.txt") -and
            (Find-Element 'Use second capture as pane text reference' $button)
    }
    $refreshed = Join-Path $State 'refreshed.w11diff'
    Click "Save reopenable comparison$ellipsis"
    Save-Comparison 'Save reopenable file comparison' $refreshed
    $updated = [IO.File]::ReadAllText($refreshed) | ConvertFrom-Json
    if ($updated.before.text -cne $lf -or !$updated.after.text.Contains('refreshed-output')) {
        throw 'Refresh changed the original file snapshot or lost the updated pane'
    }
    Click 'Close comparison'
    Run-PaletteAfterDialog $compare
    $null = Wait-Until 'the next comparison still uses the old PowerShell capture' {
        (Find-Element "Reference$($dot)Pane $local$($dot)Palette PowerShell") -and
            (Read-Differences).Contains('refreshed-output')
    }
    Click 'Close comparison'
    Run-PaletteAfterDialog "Open saved file comparison$ellipsis"
    $dialog = Wait-OwnedDialog 'Open saved file comparison'
    Enter-OpenDialogPath $dialog $unchanged
    $null = Wait-Until 'reopen the original snapshots' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-CheckBox 'Ignore line endings' Off
    $null = Wait-CheckBox 'Ignore timestamps' Off
    $null = Wait-Until 'reopened archive starts in exact mode' { (Read-Differences).Contains($stamp) }
    Click 'Close comparison'
    Run-PaletteAfterDialog "Open saved file comparison$ellipsis"
    $dialog = Wait-OwnedDialog 'Open saved file comparison'
    Enter-OpenDialogPath $dialog $cliArchive
    $null = Wait-Until 'open CLI archive' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the GUI reads the two original CLI snapshots after both panes changed' {
        $diff = Read-Differences
        (Find-Element "Reference$($dot)Pane $ssh$($dot)palette-ssh") -and
            (Find-Element "Current$($dot)Pane $local$($dot)Palette PowerShell") -and
            $diff.Contains('changed-after-capture') -and $diff.Contains('build=local-after') -and
            !$diff.Contains('refreshed-output') -and !$diff.Contains('updated-peer')
    }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $openPair = @('open-diagnostic','--window',"$windowId",'--kind','file-comparison','--file',$archive)
    $busy = & $Cli --pid $app.Id @openPair | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $busy.ok -or $busy.error -notlike '*busy*') {
        throw 'An active comparison must stay in place when a script requests a different file'
    }
    Click 'Close comparison'
    $null = Wait-Until 'dismiss the active comparison' { !(Find-Element 'Close comparison' $button) }
    $opened = Open-ComparisonAfterDialog $windowId $archive
    if ($opened.ExitCode -ne 0 -or !$opened.Reply.ok) { throw "Reopening failed: $($opened.Reply.error)" }
    Wait-Differences
    Click 'Use first capture as pane text reference'
    $null = Wait-Until 'a script-opened archive can still supply a reference in a live window' {
        Find-Element 'First capture is the pane text reference' $button
    }
    Click 'Close comparison'
    Wait-Focus $local
    Run-PaletteAfterDialog $compare
    $null = Wait-Until 'compare the pinned SSH capture with the current PowerShell pane' {
        $diff = Read-Differences
        $diff.Contains('build=ssh-before') -and $diff.Contains('refreshed-output') -and
            (Find-Element 'Refresh current pane' $button)
    }
    Click "Analyze$ellipsis"
    $null = Wait-Until 'visible changes open in Analysis' { Find-Element 'Diagnostic text preview' }
    Click 'Go back in active view'
    $null = Wait-Until 'Back restores the captured panes without offering to refresh from Analysis' {
        $diff = Read-Differences
        $diff.Contains('build=ssh-before') -and $diff.Contains('refreshed-output') -and
            !(Find-Element 'Refresh current pane' $button) -and !(Find-Element 'Refresh both panes' $button)
    }
    Click 'Close comparison'
    $null = Wait-Until 'close the comparison over Analysis' { !(Find-Element 'Close comparison' $button) }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Run-PaletteAfterDialog 'Clear pane text reference'
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Comparison wrote to the clipboard' }
} catch {
    $message = $_.Exception.Message + [Environment]::NewLine + $_.ScriptStackTrace
    try { $message += [Environment]::NewLine + ((Get-NativeTextLabels) -join ' | ') } catch {}
    throw $message
} finally {
    Close-FixtureApp $app
}

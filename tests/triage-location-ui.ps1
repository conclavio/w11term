[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')

$dot = ' ' + [char]0xb7 + ' '
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
[IO.File]::WriteAllText($profiles, '{"startup_profile":"Startup shell","profiles":{"Startup shell":{"backend":"local","executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}}}')
$ids = @('uptime','dmesg','vmstat','mpstat','pidstat','iostat','free','sar-dev','sar-tcp','top')
$triage = @{
    version = 1
    target = @{
        connection_generation = 1; host = 'lab.example'; user = 'user'; port = 22
        host_key_fingerprint = 'SHA256:fixture'; deadline_seconds = 60; max_bytes_per_stream = 16384
        probes = @($ids | ForEach-Object { @{id = $_; command = $_; sampling = 'Fixture'} })
    }
    collection = @{
        started_unix_ms = 1; finished_unix_ms = 2; supervisor_status = 0
        samples = @($ids | ForEach-Object { @{
            id = $_; status = 'ok'; exit_status = 0
            stdout = @{text = ''; at_byte_limit = $false}; stderr = @{text = ''; at_byte_limit = $false}
        } })
    }
}
$triage.collection.samples[4].stdout.text = (1..161 | ForEach-Object { "PID $(4000 + $_) worker-$_" }) -join "`r`n"
$triage.collection.samples[2].stdout.text = 'vmstat selected'
$triage.collection.samples[3].stdout.text = "09:00:00 CPU %usr %idle`n09:00:01 all 20 80`n09:00:01 CPU %idle %usr`n09:00:02 3 63 37"
$triage.collection.samples[3].stderr.text = "stderr`nmessage"
$triage.collection.samples[0].stdout.text = 'first match at tail of original row'
$triage.collection.samples[1].stdout.text = ('x' * 4000) + "tail of original row`nkernel queue recovered" + "`n[Sun Nov  1 09:00:01 2026] link up"
$triage.collection.samples[2].stderr.text = "counter warning`nmissing counter"
$triage.collection.samples[9].stdout.text = "COMMAND USER %CPU PID %MEM`nrender job root 120.0 45 3.0`nidle root 0.0 60 0.1"
$file = Join-Path $State 'saved triage.json'
[IO.File]::WriteAllText($file, ($triage | ConvertTo-Json -Depth 10))

function Test-TriageLaunch([string[]]$Location, [scriptblock]$Verify) {
    $launch = @('--profiles', ('"' + $profiles + '"'), '--open-triage-report', '"saved triage.json"') + $Location
    $app = Start-Process -FilePath $Gui -ArgumentList $launch -WorkingDirectory $State `
        -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    try {
        $null = $app.Handle
        $window = Wait-InputWindow
        $null = Wait-Until 'standalone Linux performance triage window' {
            $app.Refresh()
            $app.MainWindowTitle -ceq "w11term${dot}Linux performance triage"
        }
        & $Verify
        if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening the report started a terminal session' }
    } finally {
        Close-FixtureApp $app
    }
}

$result = & $Cli search-linux-triage $file --query 'worker-161' | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or $result.total -ne 1) { throw 'Expected one matching process row' }
$row = $result.rows[0]
if ($row.id -cne 'pidstat' -or $row.stream -cne 'stdout' -or $row.line -ne 161) {
    throw 'Search did not return the original check, stream and line number'
}
Test-TriageLaunch @('--check', $row.id, '--stream', $row.stream, '--line', $row.line) {
    $null = Wait-Until 'matching source line and its original neighbors' {
        (Find-Element "pidstat${dot}stdout line 161") -and
            (Find-Element '159: PID 4159 worker-159') -and (Find-Element '160: PID 4160 worker-160') -and
            (Find-Element '161: PID 4161 worker-161')
    }
    $null = Wait-Until 'last source line has no next row' {
        $next = Find-Element 'Next source line' $button
        $next -and !$next.Current.IsEnabled
    }
    Invoke-Button (Find-Element 'Previous source line' $button)
    $null = Wait-Until 'step within the same source' {
        (Find-Element "pidstat${dot}stdout line 160") -and (Find-Element '158: PID 4158 worker-158')
    }
    Invoke-Button (Find-Element 'Next source line' $button)
    $null = Wait-Until 'step back to matching row' { Find-Element "pidstat${dot}stdout line 161" }
    Invoke-Button (Wait-Until 'return to the original sample' { Find-Element 'Back to triage report' $button })
    $null = Wait-Until 'the page containing the selected evidence' {
        (Find-Element 'stdout page 2 of 2') -and ((Get-NativeTextLabels) -like '*PID 4161 worker-161*')
    }
}

Test-TriageLaunch @('--check','vmstat') {
    $null = Wait-Until 'selecting a check without a line shows both streams' {
        (Find-Element 'vmstat selected') -and ((Get-NativeTextLabels) -like '*counter warning*missing counter*')
    }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $open = @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',$file)
    $foreground = [FixtureMessages]::GetForegroundWindow()
    $receipt = Control ($open + @('--check',$row.id,'--line',"$($row.line)"))
    if ($receipt.window_id -ne $windowId -or $receipt.kind -cne 'triage-report' -or $receipt.comparison -or
        $receipt.check -cne 'pidstat' -or $receipt.stream -cne 'stdout' -or $receipt.line -ne 161) {
        throw 'Control did not confirm the exact requested source position'
    }
    $null = Wait-Until 'existing window opens the selected search result' {
        (Find-Element "pidstat${dot}stdout line 161") -and (Find-Element '161: PID 4161 worker-161')
    }
    $null = Control ($open + @('--check','top','--line','2'))
    $null = Wait-Until 'a top snapshot keeps multi-word commands and reordered fields together' {
        (Find-Element "top${dot}stdout line 2") -and
            (Test-TriageReading 'COMMAND USER %CPU PID %MEM' 'render job root 120.0 45 3.0')
    }
    Click 'Next source line'
    $null = Wait-Until 'the adjacent idle process is still a valid reading' {
        Test-TriageReading 'COMMAND USER %CPU PID %MEM' 'idle root 0.0 60 0.1'
    }
    $null = Control ($open + @('--check','mpstat','--line','2'))
    $null = Wait-Until 'a direct link to a data row keeps the recorded clock' {
        (Find-Element '2: 09:00:01 all 20 80') -and (Test-TriageReading 'CPU %usr %idle' 'all 20 80' '09:00:01') -and
            !(Find-Element 'Windows local timestamps' ([System.Windows.Automation.ControlType]::CheckBox))
    }
    $null = Control ($open + @('--check','mpstat','--line','3'))
    $null = Wait-Until 'a repeated header is only shown as original text' {
        (Find-Element "mpstat${dot}stdout line 3") -and
        !(Test-TriageReading 'CPU %usr %idle' 'all 20 80' '09:00:01') -and
        !(Test-TriageReading 'CPU %usr %idle' 'CPU %idle %usr' '09:00:01')
    }
    $null = Control ($open + @('--check','mpstat','--line','4'))
    $null = Wait-Until 'the later reading uses its own column order' {
        Test-TriageReading 'CPU %idle %usr' '3 63 37' '09:00:02'
    }
    $null = Control ($open + @('--check','mpstat','--stream','stderr','--line','2'))
    $null = Wait-Until 'stderr never borrows a table from the same line of stdout' {
        (Find-Element "mpstat${dot}stderr line 2") -and !(Test-TriageReading 'CPU %usr %idle' 'all 20 80' '09:00:01')
    }
    $receipt = Control ($open + @('--check','vmstat','--stream','stderr','--line','2'))
    if ($receipt.check -cne 'vmstat' -or $receipt.stream -cne 'stderr' -or $receipt.line -ne 2) {
        throw 'Control did not confirm the error stream'
    }
    $null = Wait-Until 'existing window switched to the error stream' {
        (Find-Element "vmstat${dot}stderr line 2") -and (Find-Element '2: missing counter')
    }
    $invalid = & $Cli --pid $app.Id @open --check pidstat --line 162 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $invalid.ok -or $invalid.error -notlike '*has no line 162*') {
        throw 'Out-of-range control target was not rejected'
    }
    # The pipe can return the error while WinUI is still replacing the
    # pending view. Require both the original position and its exact row.
    $null = Wait-Until 'rejected pidstat line leaves the selected vmstat error in place' {
        (Find-Element "vmstat${dot}stderr line 2") -and (Find-Element '2: missing counter')
    }
    $receipt = Control ($open + @('--check','vmstat'))
    if ($receipt.check -cne 'vmstat' -or $receipt.line -or $receipt.stream) {
        throw 'An entire sample reported an incorrect stream or row'
    }
    $null = Wait-Until 'control can return to a whole check' { Find-Element 'vmstat selected' }
    if ($foreground -ne $window -and [FixtureMessages]::GetForegroundWindow() -eq $window) {
        throw 'Opening a diagnostic activated the viewer'
    }
    $null = Control ($open + @('--check','dmesg','--line','3'))
    $stamp = [DateTimeOffset]::FromUnixTimeSeconds(1793523601).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', [cultureinfo]::InvariantCulture)
    $null = Wait-Until 'a dated kernel message keeps the raw clock and shows the local timestamp' {
        (Find-Element "Local time${dot}$stamp") -and (Find-Element '3: [Sun Nov  1 09:00:01 2026] link up')
    }
    $null = Control ($open + @('--check','dmesg','--line','1'))
    $null = Wait-Until 'long row preview is bounded and clearly labeled' {
        $labels = Get-NativeTextLabels
        ($labels -like '*Long rows shortened*') -and !($labels -like '*tail of original row*')
    }
    Invoke-Button (Find-Element 'Back to triage report' $button)
    $null = Wait-Until 'the captured text still includes the full row' {
        (Get-NativeTextLabels) -like '*tail of original row*'
    }

    $search = 'Search triage output'
    $query = 'tail of original row'
    $second = "2 of 2${dot}dmesg${dot}stdout line 1"
    Click 'Find in triage report'
    Set-Field $search $query
    $null = Wait-Until 'the earlier uptime match precedes the long row' {
        Find-Element "1 of 2${dot}uptime${dot}stdout line 1"
    }
    Click 'Next triage match'
    $null = Wait-Until 'the second match is in the long kernel message' { Find-Element $second }
    Click 'Inspect triage match'
    $null = Wait-Until 'the shortened numbered row includes the actual match at the tail' {
        $labels = Get-NativeTextLabels
        $line = @($labels -like '1: *tail of original row*')
        (Find-Element "dmesg${dot}stdout line 1") -and (Find-Element '2: kernel queue recovered') -and
            ($labels -like '*Long rows shortened*') -and $line.Count -eq 1 -and $line[0].Length -lt 4000
    }
    Click 'Next source line'
    $null = Wait-Until 'step away from the search match' { Find-Element "dmesg${dot}stdout line 2" }
    Click 'Back to triage search'
    $null = Wait-Until 'return to the original match and its ordinal' {
        (Find-Element $second) -and (Find-Element 'Inspect triage match' $button) -and
            !(Find-Element 'Next source line' $button)
    }
    if ((Read-AnalysisField $search) -cne $query) { throw 'Returning from a source changed the search text' }

    Set-Field $search 'missing counter'
    $errorHit = "1 of 1${dot}vmstat${dot}stderr line 2"
    $null = Wait-Until 'find a match in standard error' { Find-Element $errorHit }
    Click 'Inspect triage match'
    $null = Wait-Until 'inspection uses only the matched error stream' {
        (Find-Element "vmstat${dot}stderr line 2") -and (Find-Element '1: counter warning') -and
            (Find-Element '2: missing counter') -and !(Find-Element 'vmstat selected')
    }
    Click 'Back to triage search'
    $null = Wait-Until 'return to the original error result' { Find-Element $errorHit }
    if ((Read-AnalysisField $search) -cne 'missing counter') { throw 'Lost the error search text' }

    $checkFilter = 'Triage search check'
    $streamFilter = 'Triage search stream'
    $first = "1 of 2${dot}uptime${dot}stdout line 1"
    $kernel = "1 of 1${dot}dmesg${dot}stdout line 1"
    Set-Field $search $query
    $null = Wait-Until 'the previous vmstat result did not limit the check or stream' { Find-Element $first }
    $null = Select-NativeComboItem $checkFilter 'dmesg' -Close
    $null = Wait-Until 'filtering to dmesg leaves just the long row' { Find-Element $kernel }
    $null = Select-NativeComboItem $streamFilter 'stderr' -Close
    $null = Wait-Until 'the long row is absent from standard error' {
        (Find-Element 'No matching lines') -and !(Find-Element $kernel)
    }
    $null = Select-NativeComboItem $streamFilter 'stdout' -Close
    $null = Wait-Until 'standard output restores the filtered match' { Find-Element $kernel }
    Click 'Inspect triage match'
    $null = Wait-Until 'inspect the filtered kernel row' { Find-Element "dmesg${dot}stdout line 1" }
    Click 'Back to triage search'
    $null = Wait-Until 'the check filter survives inspection' { Find-Element $kernel }
    Set-Field $search 'missing counter'
    $null = Wait-Until 'the new query respects the existing filters' {
        (Find-Element 'No matching lines') -and !(Find-Element $kernel)
    }
    $null = Select-NativeComboItem $checkFilter 'All checks' -Close
    Set-Field $search 'worker-161'
    $null = Wait-Until 'stdout from another check is now in scope' {
        Find-Element "1 of 1${dot}pidstat${dot}stdout line 161"
    }
    Set-Field $search 'missing counter'
    $null = Wait-Until 'the stdout filter survived inspection and still excludes the error' {
        Find-Element 'No matching lines'
    }
    $null = Select-NativeComboItem $streamFilter 'stderr' -Close
    $null = Wait-Until 'searching all checks on stderr finds the vmstat error' { Find-Element $errorHit }
    Set-Field $search $query
    $null = Wait-Until 'stderr stays selected when the query changes again' { Find-Element 'No matching lines' }
    $null = Select-NativeComboItem $streamFilter 'All output' -Close
    $null = Wait-Until 'auto-selecting vmstat left both long-row matches in scope' { Find-Element $first }
}

Test-TriageLaunch @('--check','vmstat','--line','2','--stream','stderr') {
    $null = Wait-Until 'error line numbers belong to stderr' {
        (Find-Element "vmstat${dot}stderr line 2") -and (Find-Element '1: counter warning') -and
            (Find-Element '2: missing counter') -and !(Find-Element 'vmstat selected')
    }
    Invoke-Button (Find-Element 'Previous source line' $button)
    $null = Wait-Until 'previous error stays on stderr and stops at one' {
        $previous = Find-Element 'Previous source line' $button
        (Find-Element "vmstat${dot}stderr line 1") -and !(Find-Element 'vmstat selected') -and
            $previous -and !$previous.Current.IsEnabled
    }
    Click 'Review visible triage lines'
    $null = Wait-Until 'the direct link opens an unsent draft from only the numbered stderr rows' {
        $draft = Read-AnalysisField 'OpenRouter request preview'
        $draft -and $draft.Contains('vmstat stderr excerpt') -and $draft.Contains('1: counter warning') -and
            $draft.Contains('2: missing counter') -and $draft -notmatch 'stdout|pidstat|dmesg|worker-|lab.example' -and
            !(Find-Element 'Send reviewed request' $button)
    }
}

Test-TriageLaunch @('--check','pidstat','--line','162') {
    $null = Wait-Until 'a missing line fails instead of opening a nearby row' {
        ((Get-NativeTextLabels) -like '*has no line 162*') -and !(Find-Element '161: PID 4161 worker-161')
    }
}

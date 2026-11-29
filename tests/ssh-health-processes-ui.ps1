[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$first = Join-Path $fixture 'health-process-sample'
$second = Join-Path $fixture 'health-process-sample-second'
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '

function Click-ProcessView([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll }
        else { $item }
    })
}

function Filter-Processes([string]$Query) {
    $field = Wait-Until 'process filter' { Find-Element 'Filter processes' }
    $field.GetCurrentPattern($value).SetValue($Query)
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click-ProcessView 'Processes'
    $null = Wait-Until 'the first full process sample appears' {
        (Find-Element '28 of 28 processes') -and
            (Find-Element 'CPU for PID 22 unavailable') -and
            !(Find-Element 'Late audit task')
    }
    Click-ProcessView 'Next page'
    $null = Wait-Until 'the second page includes a process outside the top rows' {
        (Find-Element 'Late audit task') -and (Find-Element '2 / 2')
    }

    Filter-Processes 'AUDIT late'
    $null = Wait-Until 'name filtering searches every page case-insensitively' {
        (Find-Element '1 of 28 processes') -and (Find-Element 'Late audit task') -and
            !(Find-Element 'Next page' $button)
    }
    Filter-Processes 'worker'
    Select-NativeComboItem 'Process order' 'Resident memory' -Close
    $null = Wait-Until 'resident memory order brings the larger worker first' {
        $small = Find-Element 'PID 22'
        $large = Find-Element 'PID 222'
        $small -and $large -and $large.Current.BoundingRectangle.Top -lt $small.Current.BoundingRectangle.Top
    }
    Filter-Processes '22'
    $null = Wait-Until 'numeric input matches the exact PID' {
        (Find-Element '1 of 28 processes') -and (Find-Element 'PID 22') -and !(Find-Element 'PID 222')
    }

    $marker = 'shell-live-with-process-browser/'
    $crlf = [string][char]13 + [char]10
    $payload = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$crlf$marker$crlf"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$payload)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$marker)

    [IO.File]::Copy($second, $first, $true)
    Click-ProcessView 'Refresh processes'
    $null = Wait-Until 'refresh keeps the query and reports interval CPU and partial coverage' {
        (Find-Element "CPU for PID 22${dot}160.0%") -and (Find-Element '1 of 28 processes') -and
            (Find-Element 'Partial process sample')
    }
    $field = Find-Element 'Filter processes'
    if ($field.GetCurrentPattern($value).Current.Value -cne '22') { throw 'Refresh lost the query' }

    Filter-Processes '444'
    $null = Wait-Until 'a replacement PID gets a new row without an inherited CPU reading' {
        (Find-Element 'replacement process') -and (Find-Element 'CPU for PID 444 unavailable') -and
            !(Find-Element 'old process')
    }

    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    $null = Wait-Until 'switching away retires the previous host processes' {
        (Sessions | Where-Object id -eq $local).active -and
            (Find-Element 'Select a connected Linux SSH pane') -and
            !(Find-Element 'Filter processes') -and !(Find-Element 'replacement process')
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}

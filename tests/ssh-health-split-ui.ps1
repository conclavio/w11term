param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$keymap.shortcuts.split_right = 'F14'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
function Write-Sample($uptime, $available) {
    $body = "w11term-health-v1`nuptime`t$uptime`nload`t0.1`t0.2`t0.3`ncpu`tcpu`t100`t0`t0`t400`nmemory`tMemTotal`t8192`nmemory`tMemFree`t$available`nmemory`tMemAvailable`t$available`nend`n"
    [IO.File]::WriteAllText((Join-Path $fixture 'health-sample'), $body)
}
function Get-RamPeaks($pane) {
    (Control @('ssh-health-history','--pane',"$pane")).history.buckets |
        ForEach-Object { $_.peaks.memory.ram_used_percent }
}
Write-Sample '100.00' 2048
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $first = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')
    Run-Palette 'SSH Health'
    $null = Wait-Until 'the first sample' { Find-Element '2.0 MiB available of 8.0 MiB' }
    Write-Sample '105.00' 6144
    $null = Wait-Until 'a cooler sample in another time interval' { (Get-RamPeaks $first) -contains 25 } 20
    Press-Key 0x7d # F14, split the focused SSH shell without specifying a profile
    $sibling = Wait-Until 'the second shell' {
        ((Control @('list')).sessions | Where-Object id -ne $first | Select-Object -First 1).id
    }
    $null = Control @('wait-ssh-connected','--pane',"$sibling",'--timeout','15')
    foreach ($pane in $sibling,$first,$sibling) {
        $null = Control @('focus-pane','--pane',"$pane")
        Wait-Focus $pane
        if ((Get-RamPeaks $pane) -notcontains 75) { throw "Lost the original RAM peak on pane $pane" }
    }
    $separate = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$separate",'--timeout','15')
    Wait-Focus $separate
    $null = Wait-Until 'a new reading' { Find-Element '6.0 MiB available of 8.0 MiB' }
    $null = Wait-Until 'the independent SSH connection has its own samples' {
        $peaks = Get-RamPeaks $separate
        $peaks -contains 25 -and $peaks -notcontains 75
    }
} finally {
    Close-FixtureApp $app
}

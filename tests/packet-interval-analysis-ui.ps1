param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/packet-analysis.ps1')

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $open = @('open-diagnostic','--window',"$windowId",'--kind','packet-capture','--file')
    $null = Control ($open + (Join-Path $State 'private single.pcap'))
    Set-NativeExpansion 'Packet timeline' $true
    Select-NativeComboItem 'Packet timeline range end' '+1.048576 s' -Close
    $null = Wait-Until 'three timestamped packets in the initial range' {
        Find-Element "Selected${dot}3 packets${dot}174 captured bytes"
    }
    Click ('Review interval with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'draft with only the selected range' { (Get-Draft) -match 'packet-range:1-32' }
    Set-PacketProvider
    Set-Field 'Question or context (optional)' 'Is this a continuous burst?'
    Click 'Review OpenRouter request'
    Send-Evidence 0
    $null = Wait-Until 'only the reviewed range is linked' { Find-Element "Cited evidence${dot}1" }
    Select-NativeComboItem 'Packet timeline range end' '+0.065536 s' -Close
    Click $attach
    $null = Wait-Until 'two packets in the follow-up' { (Get-Draft) -match 'packet-range:1-2' }
    Set-Field 'Ask a follow-up' 'How about the first two bins?'
    Click 'Review follow-up'
    Send-Evidence 1
    $null = Wait-Until 'both single-capture ranges linked' { Find-Element "Cited evidence${dot}2" }
    Set-NativeExpansion 'Packet timeline' $false
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect packet interval +0.000 to +1.048576 s'
    $null = Wait-Until 'the original interval reopens with both endpoints' {
        (Find-Element "Packet timeline chart${dot}selected +0.000 to +1.048576 s") -and
            (Find-Element "Selected${dot}3 packets${dot}174 captured bytes") -and
            !(Find-Element $attach $button)
    }
    $null = Control ($open + (Join-Path $State 'replacement.pcap'))
    $null = Wait-Until 'the same chart positions on a different file cannot be cited' {
        (Find-Element (Join-Path $State 'replacement.pcap')) -and
            (Find-Element 'Ask a follow-up' $edit) -and
            !(Find-Element "Cited evidence${dot}2") -and !(Find-Element $attach $button)
    }
} finally { Close-FixtureApp $app }

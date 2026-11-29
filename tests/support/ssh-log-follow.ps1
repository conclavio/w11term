function Wait-LiveLogChannel([string]$Trace, [int]$Count) {
    Wait-Until "follow channel $Count opened" {
        $runs = @((Get-Content -LiteralPath $Trace) | Where-Object { $_ -like 'follow *' })
        if ($runs.Count -eq $Count) { $runs[-1].Split(' ')[1] }
    }
}

function Wait-LiveLogClose([string]$Trace, [string]$Channel) {
    $null = Wait-Until "TERM and close on follow channel $Channel" {
        $events = [IO.File]::ReadAllLines($Trace)
        ($events -ccontains "term $Channel") -and ($events -ccontains "close $Channel")
    }
}

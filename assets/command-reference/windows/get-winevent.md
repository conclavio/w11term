# Get-WinEvent

> Read recent Windows Event Log entries. Limit results before formatting messages. Some logs require additional permissions.
> See also: `Get-Service`, `Group-Object`, `Format-Table`.
> More information: <https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.diagnostics/get-winevent?view=powershell-5.1>.

- Show the latest ten system events

`Get-WinEvent -LogName System -MaxEvents 10 | Format-Table TimeCreated, ProviderName, Id`

- Review recent application errors from the last hour

`Get-WinEvent -FilterHashtable @{LogName='Application'; Level=2; StartTime=(Get-Date).AddHours(-1)} -MaxEvents 20`

- Count the busiest providers in a sample of recent system events

`Get-WinEvent -LogName System -MaxEvents 100 | Group-Object ProviderName -NoElement | Sort-Object Count -Descending`

# Select-Object

> Choose properties, take a few objects or extract property values from a PowerShell pipeline.
> See also: `Where-Object`, `Sort-Object`, `Format-Table`.
> More information: <https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.utility/select-object?view=powershell-5.1>.

- Keep just the process ID and name

`Get-Process | Select-Object -Property Id, ProcessName`

- Show the five newest files in this folder

`Get-ChildItem -File | Sort-Object LastWriteTime -Descending | Select-Object -First 5 Name, LastWriteTime`

- Get service names as plain strings

`Get-Service | Select-Object -ExpandProperty Name`

- Skip the first two results and keep the next three

`Get-Process | Sort-Object Id | Select-Object -Skip 2 -First 3`

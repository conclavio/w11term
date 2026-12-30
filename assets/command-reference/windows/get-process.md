# Get-Process

> Inspect local processes by name or PID. CPU counts accumulated processor seconds. WorkingSet64 measures resident memory in bytes.
> See also: `Sort-Object`, `Select-Object`, `Get-Service`.
> More information: <https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.management/get-process?view=powershell-5.1>.

- Inspect the current PowerShell process

`Get-Process -Id $PID | Select-Object Id, ProcessName, CPU, WorkingSet64`

- Show the five largest working sets

`Get-Process | Sort-Object WorkingSet64 -Descending | Select-Object -First 5 Id, ProcessName, WorkingSet64`

- Find processes by name

`Get-Process -Name '{{name}}'`

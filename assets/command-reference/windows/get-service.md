# Get-Service

> Check Windows services, their current status and their dependencies.
> See also: `Where-Object`, `Group-Object`, `Get-WinEvent`.
> More information: <https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.management/get-service?view=powershell-5.1>.

- List running services by display name

`Get-Service | Where-Object Status -eq Running | Sort-Object DisplayName`

- Check one service by its short name

`Get-Service -Name '{{service}}' | Format-Table Status, Name, DisplayName`

- List services that depend on this service

`Get-Service -Name '{{service}}' -DependentServices`

- Count services in each state

`Get-Service | Group-Object Status -NoElement`

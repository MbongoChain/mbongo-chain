# S4, AC4 "producer stopped": the one temporary firewall rule, on the producer's
# machine. Called by ac4-b.ps1. Open and Close ask for elevation themselves.
#
# The rule lets one address reach two TCP ports of one program. Show reads it
# back, without elevation, and prints JSON: {"present":false} when it is absent.
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)][ValidateSet('Open', 'Close', 'Show')][string]$Action,
    [Parameter(Mandatory)][string]$Exe,
    [string]$Address,
    [string]$PeerAddress,
    [int]$ForwardPort = 19955,
    [int]$P2pPort = 31333
)
Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'
$name = 'mbongo-ac4-producer-stopped'

# Only "no such rule" counts as absent. Any other error is an error.
function Read-Rule {
    try { Get-NetFirewallRule -Name $name -ErrorAction Stop }
    catch { if ($_.CategoryInfo.Category -ne 'ObjectNotFound') { throw } }
}
function Read-OtherRules {
    try { $filters = @(Get-NetFirewallApplicationFilter -Program $Exe -ErrorAction Stop) }
    catch { if ($_.CategoryInfo.Category -ne 'ObjectNotFound') { throw }; $filters = @() }
    @($filters | Where-Object { $_.InstanceID -ne $name } | ForEach-Object { $_.InstanceID })
}

if ($Action -eq 'Show') {
    $rule = Read-Rule
    $others = @(Read-OtherRules)
    if ($null -eq $rule) { [ordered]@{ present = $false; other_rules_for_this_program = $others } | ConvertTo-Json -Compress; return }
    $ports = $rule | Get-NetFirewallPortFilter
    $addresses = $rule | Get-NetFirewallAddressFilter
    [ordered]@{
        present = $true; name = $rule.Name; enabled = "$($rule.Enabled)"; direction = "$($rule.Direction)"; action = "$($rule.Action)"
        program = ($rule | Get-NetFirewallApplicationFilter).Program; protocol = $ports.Protocol; local_ports = @($ports.LocalPort | Sort-Object)
        remote_address = @($addresses.RemoteAddress); local_address = @($addresses.LocalAddress); other_rules_for_this_program = $others
    } | ConvertTo-Json -Compress
    return
}

$me = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
if (-not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    $flags = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" $Action -Exe `"$Exe`" -ForwardPort $ForwardPort -P2pPort $P2pPort"
    if ($Action -eq 'Open') { $flags += " -Address $Address -PeerAddress $PeerAddress" }
    $child = Start-Process -FilePath 'powershell.exe' -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList $flags
    if ($child.ExitCode -ne 0) { throw "the elevated $Action failed with status $($child.ExitCode)" }
    return
}
if ($Action -eq 'Open') {
    foreach ($a in $Address, $PeerAddress) { if ($a -notmatch '^\d{1,3}(\.\d{1,3}){3}$') { throw "not one IPv4 address: '$a'" } }
    if (Read-Rule) { throw 'the rule exists already: run Cleanup first' }
    New-NetFirewallRule -Name $name -DisplayName 'MbongoChain AC4 test (temporary)' -Direction Inbound -Action Allow -Program $Exe `
        -Protocol TCP -LocalPort $ForwardPort, $P2pPort -LocalAddress $Address -RemoteAddress $PeerAddress -Profile Any | Out-Null
}
elseif (Read-Rule) { Remove-NetFirewallRule -Name $name }

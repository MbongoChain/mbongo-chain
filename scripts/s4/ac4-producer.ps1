# S4, AC4 "producer stopped": the producer's side, on its own Windows machine.
# Windows PowerShell 5.1 or later. Only the built-in dev network, on a
# disposable directory. It changes no firewall rule and makes no certificate.
#
#   .\ac4-producer.ps1 Start    -Dir C:\mbongo-ac4 -Sha256 <64 hex> -Address <this machine's address>
#   .\ac4-producer.ps1 Stop     -Dir C:\mbongo-ac4
#   .\ac4-producer.ps1 Snapshot -Dir C:\mbongo-ac4 [-Hash <hash of the refused transfer>]
#
# <Dir> holds mbongo-node.exe and, in <Dir>\forward, listener.json with the
# files it names. Start creates <Dir>\producer-data once, and uses it again.
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)][ValidateSet('Start', 'Stop', 'Snapshot')][string]$Action,
    [Parameter(Mandatory)][string]$Dir,
    [string]$Sha256,
    [string]$Address,
    [string]$Hash,
    [int]$ForwardPort = 19955,
    [int]$P2pPort = 31333,
    [int]$RpcPort = 19944,
    [int]$RestPort = 18080,
    [int]$BlockTime = 5
)
Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'
$Dir = (Resolve-Path -LiteralPath $Dir).ProviderPath
$exe = Join-Path $Dir 'mbongo-node.exe'
$pidFile = Join-Path $Dir 'producer.pid.json'
$utf8 = New-Object System.Text.UTF8Encoding $false

function Write-Event([string]$What, [hashtable]$Detail = @{}) {
    $line = ([ordered]@{ at = [DateTime]::UtcNow.ToString('o'); what = $What; detail = $Detail } | ConvertTo-Json -Compress -Depth 5)
    [IO.File]::AppendAllText((Join-Path $Dir 'producer-events.jsonl'), $line + "`n", $utf8)
    Write-Output $line
}

# The process that Start recorded, or $null. Another program that got the same
# id since then is not it.
function Get-Producer {
    if (-not (Test-Path -LiteralPath $pidFile)) { return $null }
    $saved = Get-Content -LiteralPath $pidFile -Raw | ConvertFrom-Json
    $process = Get-Process -Id $saved.pid -ErrorAction SilentlyContinue
    if ($null -eq $process -or $process.Path -ne $exe -or $process.StartTime.ToUniversalTime().Ticks.ToString() -ne $saved.started) { return $null }
    return $process
}

switch ($Action) {
    'Start' {
        if ($Sha256 -notmatch '^[0-9a-fA-F]{64}$' -or -not $Address) { throw 'Start needs -Sha256 and -Address' }
        if (Get-Producer) { throw 'the producer is already running' }
        $found = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
        if ($found -ne $Sha256) { throw "mbongo-node.exe is $found, expected $Sha256" }
        $listener = Join-Path $Dir 'forward\listener.json'
        $listen = (Get-Content -LiteralPath $listener -Raw | ConvertFrom-Json).listen
        if ($listen -ne "${Address}:$ForwardPort") { throw "listener.json listens on $listen, expected ${Address}:$ForwardPort" }
        $data = Join-Path $Dir 'producer-data'
        $again = Test-Path -LiteralPath $data
        $n = @(Get-ChildItem -LiteralPath $Dir -Filter 'producer-*.out.log').Count + 1
        $flags = @('--dev', '--producer', '--block-time', $BlockTime, '--no-mdns',
            '--p2p-host', $Address, '--p2p-port', $P2pPort, '--rpc-port', $RpcPort, '--rest-port', $RestPort,
            '--forward-listener', "`"$listener`"", '--data-dir', "`"$data`"")
        $env:RUST_LOG = 'info'
        $process = Start-Process -FilePath $exe -ArgumentList $flags -WindowStyle Hidden -PassThru `
            -RedirectStandardOutput (Join-Path $Dir "producer-$n.out.log") -RedirectStandardError (Join-Path $Dir "producer-$n.err.log")
        $started = $process.StartTime.ToUniversalTime().Ticks.ToString()
        [IO.File]::WriteAllText($pidFile, (@{ pid = $process.Id; started = $started } | ConvertTo-Json -Compress), $utf8)
        Start-Sleep -Seconds 3
        if ($process.HasExited) { throw "the producer stopped at once: read producer-$n.err.log" }
        Write-Event 'producer started' @{ pid = $process.Id; sha256 = $found.ToLower(); data_directory_existed = $again; flags = ($flags -join ' ') }
    }
    'Stop' {
        $process = Get-Producer
        if ($null -eq $process) { throw 'the producer that Start recorded is not running' }
        Stop-Process -InputObject $process -Force
        if (-not $process.WaitForExit(15000)) { throw 'the producer is still running after 15 s' }
        Write-Event 'producer stopped' @{ pid = $process.Id }
    }
    'Snapshot' {
        if ($Hash -and $Hash -notmatch '^0x[0-9a-f]{64}$') { throw '-Hash is 0x and 64 lowercase hex characters' }
        $out = Join-Path $Dir ('snapshot-' + [DateTime]::UtcNow.ToString('yyyyMMddTHHmmssZ'))
        New-Item -ItemType Directory -Path $out | Out-Null
        $web = New-Object System.Net.WebClient
        $web.Encoding = $utf8
        # The answers as they are, never through a JSON object that could round a number.
        function Invoke-Rpc([string]$Method, [string]$Params) {
            $web.Headers['Content-Type'] = 'application/json'
            $web.UploadString("http://127.0.0.1:$RpcPort/rpc", "{`"jsonrpc`":`"2.0`",`"id`":1,`"method`":`"$Method`",`"params`":$Params}")
        }
        $status = $web.DownloadString("http://127.0.0.1:$RestPort/status")
        $tip = ($status | ConvertFrom-Json).height
        $lines = New-Object System.Collections.Generic.List[string]
        for ($h = 0; $h -le $tip; $h++) { $lines.Add((Invoke-Rpc 'get_block_by_height' "{`"height`":$h}").Trim()) }
        if ($lines.Count -ne $tip + 1) { throw "read $($lines.Count) blocks, expected $($tip + 1)" }
        $files = [ordered]@{
            'status.json'             = $status
            'chain-info.json'         = Invoke-Rpc 'get_chain_info' '{}'
            'blocks.jsonl'            = ($lines -join "`n") + "`n"
        }
        if ($Hash) {
            $files['location.json'] = Invoke-Rpc 'get_transaction_location' "{`"hash`":`"$Hash`"}"
            $files['transaction-status.json'] = $web.DownloadString("http://127.0.0.1:$RestPort/transactions/$Hash/status")
        }
        foreach ($name in $files.Keys) { [IO.File]::WriteAllText((Join-Path $out $name), $files[$name], $utf8) }
        Write-Event 'snapshot' @{ directory = $out; blocks = $lines.Count; hash = $Hash }
    }
}

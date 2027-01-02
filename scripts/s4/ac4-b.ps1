# S4, AC4 "producer stopped": everything the producer's machine (B) does.
# Windows PowerShell 5.1 or later, in an ordinary window, from the kit's directory.
#
#   powershell -ExecutionPolicy Bypass -File .\ac4-b.ps1 Prepare   checks, and makes B's certificate. Starts nothing
#   powershell -ExecutionPolicy Bypass -File .\ac4-b.ps1 Run       the whole run, to the removal of the rule
#   powershell -ExecutionPolicy Bypass -File .\ac4-b.ps1 Cleanup   if Run was cut short: stops the node, removes the rule
#
# During Run, press Q (or create a file named END here) to end early and cleanly.
# B's private key stays in .\forward. Nothing here touches another node or its data.
[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)][ValidateSet('Prepare', 'Run', 'Cleanup')][string]$Action,
    [string]$PeerCertificateSha256,
    [int]$ForwardPort = 19955, [int]$P2pPort = 31333, [int]$RpcPort = 19944, [int]$RestPort = 18080, [int]$BlockTime = 5,
    # The producer stops this many blocks after the control, and for this long.
    [int]$BlocksBeforeStop = 4, [int]$StoppedSeconds = 180,
    # Blocks after the second transfer before the end: the follower needs them.
    [int]$BlocksAfter = 40, [int]$WaitMinutes = 45, [int]$PollMs = 1000
)
Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'
$dir = $PSScriptRoot
$exe = Join-Path $dir 'mbongo-node.exe'
$forward = Join-Path $dir 'forward'
$utf8 = New-Object System.Text.UTF8Encoding $false
$kit = Get-Content -LiteralPath (Join-Path $dir 'kit.json') -Raw | ConvertFrom-Json
$peer = $kit.follower_address
$rule = @{ Exe = $exe; ForwardPort = $ForwardPort; P2pPort = $P2pPort }

function Write-Text([string]$Path, [string]$Text) { [IO.File]::WriteAllText($Path, $Text, $utf8) }
function Write-Step([string]$What, $Detail = $null) {
    $line = [ordered]@{ at = [DateTime]::UtcNow.ToString('o'); what = $What; detail = $Detail } | ConvertTo-Json -Compress -Depth 6
    [IO.File]::AppendAllText((Join-Path $dir 'b-events.jsonl'), $line + "`n", $utf8)
    Write-Host "$([DateTime]::Now.ToString('HH:mm:ss'))  $What $(if ($null -ne $Detail) { $Detail | ConvertTo-Json -Compress -Depth 6 })"
}
function Get-CertificateSha256([string]$Path) {
    $certificate = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2 $Path
    $sha = [Security.Cryptography.SHA256]::Create()
    -join ($sha.ComputeHash($certificate.RawData) | ForEach-Object { $_.ToString('x2') })
}
# The address this machine uses to reach A, and whether A is on the same network.
function Get-LocalRoute {
    $found = @(Find-NetRoute -RemoteIPAddress $peer)
    [pscustomobject]@{
        address = @($found | ForEach-Object { if ($_.PSObject.Properties['IPAddress']) { $_.IPAddress } })[0]
        same_network = @($found | ForEach-Object { if ($_.PSObject.Properties['NextHop']) { $_.NextHop } })[0] -eq '0.0.0.0'
    }
}
function Assert-Binary {
    $found = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLower()
    if ($found -ne $kit.node_sha256) { throw "STOP: mbongo-node.exe is $found, expected $($kit.node_sha256)" }
    $found
}
function Get-Busy {
    @(Get-NetTCPConnection -State Listen -ErrorAction SilentlyContinue | Where-Object { $_.LocalPort -in $ForwardPort, $P2pPort, $RpcPort, $RestPort } | ForEach-Object { $_.LocalPort } | Sort-Object -Unique)
}
function Show-Rule { & (Join-Path $dir 'ac4-firewall.ps1') Show @rule | ConvertFrom-Json }
function Invoke-Producer([string]$What, [hashtable]$More = @{}) {
    $null = & (Join-Path $dir 'ac4-producer.ps1') $What -Dir $dir -ForwardPort $ForwardPort -P2pPort $P2pPort -RpcPort $RpcPort -RestPort $RestPort -BlockTime $BlockTime @More
    Write-Step "producer: $What done"
}

# Stops the node and removes the rule, each whatever happened to the other, and
# reads the rule back. Says so aloud when something is left.
function Invoke-Cleanup {
    $left = @()
    if (Test-Path -LiteralPath (Join-Path $dir 'producer.pid.json')) {
        try { Invoke-Producer 'Stop' } catch { if ("$_" -notmatch 'is not running') { $left += "the node: $_" } }
    }
    for ($try = 1; $try -le 3; $try++) {
        try {
            if ((Show-Rule).present) { & (Join-Path $dir 'ac4-firewall.ps1') Close @rule }
            $seen = Show-Rule
            Write-Step 'firewall rule read back after removal' $seen
            if (-not $seen.present) {
                if (@($seen.other_rules_for_this_program).Count) { $left += "rules that Windows made for this program: $($seen.other_rules_for_this_program -join ', ')" }
                break
            }
            throw 'it is still there'
        }
        catch { Write-Step "the rule could not be removed, try $try of 3" "$_"; if ($try -eq 3) { $left += "the firewall rule: $_" } }
    }
    $nodes = @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe })
    if ($nodes.Count) { $left += "processes of the test: $($nodes.Id -join ', ')" }
    if ($left.Count) { Write-Step 'CLEANUP INCOMPLETE: run  .\ac4-b.ps1 Cleanup  again' $left; return $false }
    Write-Step 'cleanup complete: no test process, no test rule'
    return $true
}

function Read-Rpc([string]$Method, [string]$Params) {
    Invoke-RestMethod -UseBasicParsing -Method Post -ContentType 'application/json' -TimeoutSec 15 -Uri "http://127.0.0.1:$RpcPort/rpc" -Body "{`"jsonrpc`":`"2.0`",`"id`":1,`"method`":`"$Method`",`"params`":$Params}"
}
function Get-Tip { (Invoke-RestMethod -UseBasicParsing -TimeoutSec 15 -Uri "http://127.0.0.1:$RestPort/status").height }
function Assert-GoOn {
    $q = $false
    try { while ([Console]::KeyAvailable) { if ([Console]::ReadKey($true).Key -eq 'Q') { $q = $true } } } catch { $q = $false }
    if ($q -or (Test-Path -LiteralPath (Join-Path $dir 'END'))) { throw 'ended by the operator' }
}
function Wait-Until([string]$What, [scriptblock]$Test) {
    $end = [DateTime]::UtcNow.AddMinutes($WaitMinutes)
    while ($true) {
        Assert-GoOn
        $found = & $Test
        if ($null -ne $found) { return $found }
        if ([DateTime]::UtcNow -gt $end) { throw "timed out: $What" }
        Start-Sleep -Milliseconds $PollMs
    }
}
$script:read = 0
# The next block with a transaction, from where the last reading stopped.
function Wait-Transaction([string]$What) {
    Wait-Until $What {
        for ($tip = Get-Tip; $script:read -lt $tip; ) {
            $script:read++
            if (@((Read-Rpc 'get_block_by_height' "{`"height`":$script:read}").result.body.transactions).Count) { return $script:read }
        }
    }
}
function Wait-Height([int]$Height) { $null = Wait-Until "block $Height" { if ((Get-Tip) -ge $Height) { $true } } }

switch ($Action) {
    'Prepare' {
        $hash = Assert-Binary
        $route = Get-LocalRoute
        if (-not $route.address) { throw 'STOP: this machine has no IPv4 address toward A' }
        $busy = @(Get-Busy)
        if ($busy.Count) { throw "STOP: ports in use on this machine: $($busy -join ', ')" }
        $openssl = @((Get-Command openssl.exe -ErrorAction SilentlyContinue | ForEach-Object { $_.Source }), "$env:ProgramFiles\Git\mingw64\bin\openssl.exe", "$env:ProgramFiles\Git\usr\bin\openssl.exe") |
            Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
        if (-not $openssl) { throw 'STOP: openssl.exe not found. Install Git for Windows, then run Prepare again' }
        $theirs = Get-CertificateSha256 (Join-Path $dir 'follower.pem')
        if (-not $PeerCertificateSha256) { $PeerCertificateSha256 = Read-Host "Type the SHA-256 of A's certificate, as you received it by phone or another channel" }
        $typed = ($PeerCertificateSha256 -replace '[^0-9a-fA-F]', '').ToLower()
        if ($typed -ne $theirs) { throw "STOP: follower.pem has $theirs, not what you were told. Do not go on" }
        if (-not (Test-Path -LiteralPath $forward)) {
            New-Item -ItemType Directory -Path $forward | Out-Null
            & icacls.exe $forward /inheritance:r /grant:r "${env:USERDOMAIN}\${env:USERNAME}:(OI)(CI)(F)" '*S-1-5-32-544:(OI)(CI)(F)' '*S-1-5-18:(OI)(CI)(F)' | Out-Null
            if ($LASTEXITCODE) { throw 'STOP: the permissions of .\forward could not be set' }
        }
        $pem = Join-Path $forward 'producer.pem'
        $key = Join-Path $forward 'producer.key'
        $cnf = Join-Path $forward 'producer.cnf'
        $wanted = "subjectAltName = IP:$($route.address)"
        if (-not (Test-Path -LiteralPath $pem) -or -not (Select-String -LiteralPath $cnf -SimpleMatch $wanted -Quiet)) {
            Write-Text $cnf "[req]`ndistinguished_name = name`nx509_extensions = use`nprompt = no`n[name]`nCN = ac4-producer`n[use]`nbasicConstraints = critical,CA:FALSE`nextendedKeyUsage = serverAuth`n$wanted`n"
            & $openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 7 -config $cnf -keyout $key -out $pem
            if ($LASTEXITCODE) { throw 'STOP: openssl could not make the certificate' }
        }
        Copy-Item -LiteralPath (Join-Path $dir 'follower.pem') -Destination (Join-Path $forward 'followers.pem') -Force
        Write-Text (Join-Path $forward 'listener.json') ([ordered]@{
                schema = 'mbongo-forward-listener-v1'; listen = "$($route.address):$ForwardPort"; certificate = 'producer.pem'; key = 'producer.key'
                client_anchors = 'followers.pem'; followers = @(@{ name = 'ac4-follower'; certificate_sha256 = $theirs })
            } | ConvertTo-Json -Depth 4)
        $null = Test-Connection -ComputerName $peer -Count 1 -Quiet
        $neighbour = @(Get-NetNeighbor -IPAddress $peer -ErrorAction SilentlyContinue | ForEach-Object { "$($_.State)" }) -join ','
        $offset = @(& w32tm.exe /stripchart /computer:time.windows.com /samples:1 /dataonly | Select-Object -Last 1)[0]
        $power = @(Get-CimInstance Win32_Battery -ErrorAction SilentlyContinue | ForEach-Object { if ($_.BatteryStatus -eq 1) { 'ON BATTERY: plug it in' } else { 'mains' } }) -join ','
        $mine = Get-CertificateSha256 $pem
        $send = Join-Path $dir 'send-to-A'
        if (-not (Test-Path -LiteralPath $send)) { New-Item -ItemType Directory -Path $send | Out-Null }
        Copy-Item -LiteralPath $pem -Destination (Join-Path $send 'producer.pem') -Force
        $answer = [ordered]@{
            schema = 'mbongo-s4-ac4-b-answer:v1'; at = [DateTime]::UtcNow.ToString('o'); address = $route.address; same_network_as_a = $route.same_network; a_address = $peer
            a_seen_on_the_network = $neighbour; node_sha256 = $hash; node_version = "$(& $exe --version)"; windows = [Environment]::OSVersion.VersionString
            clock_offset = "$offset"; power = $power; free_gb = [math]::Round((Get-Item $dir).PSDrive.Free / 1GB, 1)
            firewall = @(Get-NetFirewallProfile | ForEach-Object { "$($_.Name): enabled=$($_.Enabled) inbound_rules_allowed=$($_.AllowInboundRules)" }); rule = Show-Rule
        }
        Write-Text (Join-Path $send 'b-answer.json') ($answer | ConvertTo-Json -Depth 5)
        Write-Step 'prepared' $answer
        Write-Host "`nOK. Nothing was started, and the firewall was not changed."
        Write-Host "1. Send the two files of  $send  to A (never the directory 'forward')."
        Write-Host "2. Give these by phone or another channel, not with the files:"
        Write-Host "   this machine's address : $($route.address)"
        Write-Host "   SHA-256 of producer.pem: $mine"
        if (-not $route.same_network) { Write-Host "WARNING: A ($peer) is not on the same local network as this machine." }
        if ($power -match 'BATTERY') { Write-Host 'WARNING: this machine is on battery. Plug it in.' }
    }
    'Run' {
        $done = 'not started'
        $clean = $false
        try {
            Remove-Item -LiteralPath (Join-Path $dir 'END') -ErrorAction SilentlyContinue
            $hash = Assert-Binary
            $address = (Get-LocalRoute).address
            $listen = (Get-Content -LiteralPath (Join-Path $forward 'listener.json') -Raw | ConvertFrom-Json).listen
            if ($listen -ne "${address}:$ForwardPort") { throw "the address changed to $address since Prepare ($listen): run Prepare again" }
            $busy = @(Get-Busy)
            if ($busy.Count) { throw "ports in use: $($busy -join ', ')" }
            if (Test-Path -LiteralPath (Join-Path $dir 'producer-data')) { throw 'producer-data exists: this kit was used already. Each run needs a fresh copy of the chain' }
            Write-Step 'binary and address confirmed' ([ordered]@{ node_sha256 = $hash; address = $address; follower = $peer })
            & (Join-Path $dir 'ac4-firewall.ps1') Open -Address $address -PeerAddress $peer @rule
            $seen = Show-Rule
            $right = $seen.present -and $seen.enabled -eq 'True' -and $seen.direction -eq 'Inbound' -and $seen.action -eq 'Allow' -and $seen.program -eq $exe -and $seen.protocol -eq 'TCP' -and
                (@($seen.local_ports) -join ',') -eq ((@("$ForwardPort", "$P2pPort") | Sort-Object) -join ',') -and (@($seen.remote_address) -join ',') -eq $peer -and (@($seen.local_address) -join ',') -eq $address -and
                @($seen.other_rules_for_this_program).Count -eq 0
            Write-Step 'temporary firewall rule read back' $seen
            if (-not $right) { throw 'the firewall rule is not the one meant' }
            Invoke-Producer 'Start' @{ Sha256 = $kit.node_sha256; Address = $address }
            Write-Step 'READY: tell A that the producer runs. Leave this window open. Press Q to end early'
            $at = Wait-Transaction 'no first transfer'
            Write-Step 'first transfer seen in a block' $at
            Wait-Height ($at + $BlocksBeforeStop)
            Invoke-Producer 'Stop'
            $until = [DateTime]::UtcNow.AddSeconds($StoppedSeconds)
            while ([DateTime]::UtcNow -lt $until) { Assert-GoOn; Start-Sleep -Milliseconds $PollMs }
            Invoke-Producer 'Start' @{ Sha256 = $kit.node_sha256; Address = $address }
            $at = Wait-Transaction 'no second transfer'
            Write-Step 'second transfer seen in a block' $at
            Wait-Height ($at + $BlocksAfter)
            Invoke-Producer 'Snapshot'
            $done = 'complete'
        }
        catch { $done = "ended early: $_"; Write-Step $done }
        finally {
            $clean = Invoke-Cleanup
            Write-Step 'end' ([ordered]@{ run = $done; clean = $clean })
            $results = Join-Path $dir "results-$([DateTime]::UtcNow.ToString('yyyyMMddTHHmmssZ')).zip"
            $files = @(Get-ChildItem -LiteralPath $dir | Where-Object { $_.Name -like 'snapshot-*' -or $_.Name -like 'producer-*.log' -or $_.Name -like '*-events.jsonl' })
            Compress-Archive -LiteralPath @($files | ForEach-Object { $_.FullName }) -DestinationPath $results
            Write-Host "`nSend this file to A: $results"
        }
        if ($done -ne 'complete' -or -not $clean) { exit 1 }
    }
    'Cleanup' { if (-not (Invoke-Cleanup)) { exit 1 } }
}

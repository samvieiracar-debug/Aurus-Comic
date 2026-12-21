#requires -Version 7.4
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string] $ClienteOAuth,
    [string] $Destino,
    [switch] $Substituir
)

$ErrorActionPreference = 'Stop'
$driveScope = 'https://www.googleapis.com/auth/drive.readonly'

function ConvertTo-Base64Url([byte[]] $Bytes) {
    [Convert]::ToBase64String($Bytes).TrimEnd('=').Replace('+', '-').Replace('/', '_')
}

function Send-Callback($Stream, [string] $Status, [string] $Text) {
    $body = [Text.Encoding]::UTF8.GetBytes($Text)
    $head = [Text.Encoding]::ASCII.GetBytes(
        "HTTP/1.1 $Status" + "`r`nContent-Type: text/plain; charset=utf-8" +
        "`r`nContent-Length: $($body.Length)`r`nCache-Control: no-store" +
        "`r`nReferrer-Policy: no-referrer`r`nX-Content-Type-Options: nosniff`r`nConnection: close`r`n`r`n"
    )
    $Stream.Write($head)
    $Stream.Write($body)
    $Stream.Flush()
}

function Read-CallbackPath($Stream) {
    $bytes = [byte[]]::new(16384)
    $count = 0
    while ($count -lt $bytes.Length) {
        $received = $Stream.Read($bytes, $count, $bytes.Length - $count)
        if ($received -eq 0) {
            return $null
        }
        $count += $received
        $request = [Text.Encoding]::ASCII.GetString($bytes, 0, $count)
        if ($request.Contains("`r`n`r`n")) {
            $firstLine = $request.Split("`r`n", 2, [StringSplitOptions]::None)[0]
            if ($firstLine -cmatch '^GET (/oauth/callback\?[^ ]+) HTTP/1\.[01]$') {
                return $Matches[1]
            }
            return $null
        }
    }
    return $null
}

if (-not $Destino) {
    $Destino = $env:ESTANTEHQ_DRIVE_OAUTH_FILE
}
if (-not $Destino) {
    $dados = $env:ESTANTEHQ_DADOS
    if (-not $dados) {
        $dados = Join-Path (Split-Path $PSScriptRoot -Parent) 'dados'
    }
    $Destino = Join-Path $dados 'credenciais/drive-oauth.json'
}
$Destino = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destino)
$clientePath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ClienteOAuth)
if ([string]::Equals($Destino, $clientePath, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Escolha um destino diferente do arquivo JSON do cliente OAuth.'
}
if ((Test-Path -LiteralPath $Destino) -and -not $Substituir) {
    throw 'A autorização local já existe. Para substituir, use -Substituir.'
}

try {
    if ((Get-Item -LiteralPath $clientePath).Length -gt 65536) {
        throw 'invalid client'
    }
    $installed = (Get-Content -LiteralPath $clientePath -Raw | ConvertFrom-Json -AsHashtable).installed
    if (-not $installed.client_id -or -not $installed.client_secret) {
        throw 'missing client'
    }
} catch {
    throw 'Selecione o arquivo JSON de um cliente OAuth do tipo Aplicativo para computador.'
}

$state = ConvertTo-Base64Url ([Security.Cryptography.RandomNumberGenerator]::GetBytes(32))
$verifier = ConvertTo-Base64Url ([Security.Cryptography.RandomNumberGenerator]::GetBytes(64))
$challenge = ConvertTo-Base64Url ([Security.Cryptography.SHA256]::HashData([Text.Encoding]::ASCII.GetBytes($verifier)))

$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
$timeout = [Threading.CancellationTokenSource]::new([TimeSpan]::FromMinutes(5))
try {
    $listener.Start()
    $redirect = "http://127.0.0.1:$($listener.LocalEndpoint.Port)/oauth/callback"
    $query = [ordered]@{
        client_id = $installed.client_id
        redirect_uri = $redirect
        response_type = 'code'
        scope = $driveScope
        access_type = 'offline'
        prompt = 'consent'
        state = $state
        code_challenge = $challenge
        code_challenge_method = 'S256'
    }
    $encoded = ($query.GetEnumerator() | ForEach-Object {
        [Uri]::EscapeDataString($_.Key) + '=' + [Uri]::EscapeDataString([string] $_.Value)
    }) -join '&'

    Write-Host 'Autorize a leitura no navegador usando a conta que pode acessar as pastas configuradas.'
    try {
        Start-Process "https://accounts.google.com/o/oauth2/v2/auth?$encoded" -ErrorAction Stop
    } catch {
        throw 'Não foi possível abrir o navegador padrão para autorizar o Google Drive.'
    }
    $authorizationCode = $null
    while (-not $authorizationCode) {
        try {
            $client = $listener.AcceptTcpClientAsync($timeout.Token).AsTask().GetAwaiter().GetResult()
        } catch {
            throw 'A espera pela autorização no navegador expirou.'
        }
        try {
            $client.ReceiveTimeout = 1500
            $client.SendTimeout = 1500
            $stream = $client.GetStream()
            try {
                $path = Read-CallbackPath $stream
            } catch [System.IO.IOException] {
                continue
            }
            if (-not $path) {
                Send-Callback $stream '404 Not Found' 'Caminho inválido.'
                continue
            }
            $result = [System.Web.HttpUtility]::ParseQueryString($path.Substring($path.IndexOf('?')))
            if ($result.GetValues('state').Count -ne 1 -or $result['state'] -cne $state) {
                Send-Callback $stream '400 Bad Request' 'Resposta de autorização inválida.'
                continue
            }
            if ($result['error'] -or $result.GetValues('code').Count -ne 1 -or -not $result['code']) {
                Send-Callback $stream '400 Bad Request' 'Autorização cancelada ou sem código.'
                throw 'O Google não concedeu a autorização.'
            }
            $authorizationCode = $result['code']
            Send-Callback $stream '200 OK' 'Autorização recebida. Volte à janela do PowerShell para confirmar o resultado.'
        } finally {
            $client.Dispose()
        }
    }
} finally {
    $listener.Stop()
    $timeout.Dispose()
}

try {
    $tokens = Invoke-RestMethod -Uri 'https://oauth2.googleapis.com/token' -Method Post -TimeoutSec 25 -MaximumRedirection 0 -ContentType 'application/x-www-form-urlencoded' -Body @{
        client_id = $installed.client_id
        client_secret = $installed.client_secret
        code = $authorizationCode
        code_verifier = $verifier
        redirect_uri = $redirect
        grant_type = 'authorization_code'
    } -ErrorAction Stop
} catch {
    throw 'O Google não concluiu a troca de autorização. Confira o cliente OAuth e tente novamente.'
}
if (-not $tokens.refresh_token) {
    throw 'O Google não retornou uma autorização renovável.'
}
if ($tokens.scope -and [string] $tokens.scope -cne $driveScope) {
    throw 'O Google retornou uma autorização diferente da leitura solicitada.'
}

$dir = [IO.Path]::GetDirectoryName($Destino)
[IO.Directory]::CreateDirectory($dir) | Out-Null
$tmp = [IO.Path]::Combine($dir, '.drive-' + [Guid]::NewGuid().ToString('N') + '.tmp')
try {
    if ($IsWindows) {
        $current = [Security.Principal.WindowsIdentity]::GetCurrent().User
        $acl = [Security.AccessControl.FileSecurity]::new()
        $acl.SetOwner($current)
        $acl.SetAccessRuleProtection($true, $false)
        $acl.SetAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
            $current, [Security.AccessControl.FileSystemRights]::FullControl,
            [Security.AccessControl.AccessControlType]::Allow
        ))
        $file = [IO.File]::Open($tmp, [IO.FileMode]::CreateNew)
        $file.Dispose()
        Set-Acl -LiteralPath $tmp -AclObject $acl
    } else {
        $options = [IO.FileStreamOptions]::new()
        $options.Mode = [IO.FileMode]::CreateNew
        $options.Access = [IO.FileAccess]::Write
        $options.UnixCreateMode = [IO.UnixFileMode]::UserRead -bor [IO.UnixFileMode]::UserWrite
        $file = [IO.FileStream]::new($tmp, $options)
        $file.Dispose()
    }
    $json = [ordered]@{
        client_id = $installed.client_id
        client_secret = $installed.client_secret
        refresh_token = $tokens.refresh_token
    } | ConvertTo-Json -Compress
    [IO.File]::WriteAllText($tmp, $json, [Text.UTF8Encoding]::new($false))
    [IO.File]::Move($tmp, $Destino, [bool] $Substituir)
} finally {
    if ([IO.File]::Exists($tmp)) {
        [IO.File]::Delete($tmp)
    }
}

Write-Host 'Autorização de leitura salva. Reinicie o servidor da Estante HQ para carregar a credencial.'

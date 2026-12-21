[CmdletBinding()]
param([switch] $Substituir, [switch] $ReceberPelaEntrada)

$ErrorActionPreference = 'Stop'

function Proteger-Arquivo([string] $Caminho, [Security.AccessControl.FileSecurity] $Acl) {
    $arquivo = [IO.FileInfo]::new($Caminho)
    if ($PSVersionTable.PSEdition -eq 'Desktop') {
        $arquivo.SetAccessControl($Acl)
    } else {
        [IO.FileSystemAclExtensions]::SetAccessControl($arquivo, $Acl)
    }
}

$raiz = Split-Path -Parent $PSScriptRoot
$dados = if ($env:ESTANTEHQ_DADOS) { $env:ESTANTEHQ_DADOS } else { Join-Path $raiz 'dados' }
$diretorio = Join-Path $dados 'credenciais'
$destino = Join-Path $diretorio 'drive-api-key.txt'
if ((Test-Path -LiteralPath $destino) -and -not $Substituir) {
    throw 'A estante já tem uma chave salva. Para trocá-la, rode este script com -Substituir.'
}

$entrada = $null
if ($ReceberPelaEntrada) {
    $chave = ([string][Console]::ReadLine()).Trim()
} else {
    $entrada = Read-Host 'Cole a chave de API do seu projeto Google Cloud' -AsSecureString
    $chave = [Net.NetworkCredential]::new('', $entrada).Password.Trim()
}
if ($chave -notmatch '^[A-Za-z0-9_-]{24,160}$') {
    throw 'A chave não tem o formato esperado. Confira a credencial na página do seu projeto Google Cloud.'
}

New-Item -ItemType Directory -Path $diretorio -Force | Out-Null
$destino = Join-Path (Get-Item -LiteralPath $diretorio).FullName 'drive-api-key.txt'
$temporario = Join-Path (Split-Path -Parent $destino) ("drive-key-{0}.tmp" -f ([Guid]::NewGuid().ToString('N')))
try {
    New-Item -ItemType File -Path $temporario -ErrorAction Stop | Out-Null
    $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
    $acl = [Security.AccessControl.FileSecurity]::new()

    $acl.SetAccessRuleProtection($true, $false)
    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
        $sid, [Security.AccessControl.FileSystemRights]::FullControl, [Security.AccessControl.AccessControlType]::Allow
    ))
    Proteger-Arquivo $temporario $acl
    [IO.File]::WriteAllText($temporario, $chave, [Text.UTF8Encoding]::new($false))
    if (Test-Path -LiteralPath $destino -PathType Leaf) {
        if (!$Substituir) { throw 'A estante já tem uma chave salva.' }
        Proteger-Arquivo $destino $acl
        [IO.File]::Replace($temporario, $destino, [NullString]::Value)
    } else {
        [IO.File]::Move($temporario, $destino)
    }
} finally {
    if (Test-Path -LiteralPath $temporario) {
        Remove-Item -LiteralPath $temporario
    }
    if ($entrada) { $entrada.Dispose() }
    $chave = $null
}

if (!$ReceberPelaEntrada) {
    Write-Output 'Chave salva. Inicie ou reinicie a Estante HQ para consultar as pastas públicas.'
}

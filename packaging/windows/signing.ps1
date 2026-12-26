#requires -Version 7.4
[CmdletBinding(DefaultParameterSetName='Sign')]
param(
    [Parameter(Mandatory,ParameterSetName='Init')][switch]$Initialize,
    [Parameter(Mandatory,ParameterSetName='Sign')][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version,
    [Parameter(Mandatory,ParameterSetName='Sign')][string]$Binary
)

$ErrorActionPreference='Stop'
$name='RustInspector.Windows.Release.1'
$public=Join-Path $PSScriptRoot 'update-key.der'
if ($Initialize) {
    if ((Test-Path -LiteralPath $public) -or [Security.Cryptography.CngKey]::Exists($name)) {
        throw 'Signing key already exists'
    }
    $options=[Security.Cryptography.CngKeyCreationParameters]::new()
    $options.KeyUsage=[Security.Cryptography.CngKeyUsages]::Signing
    $options.ExportPolicy=[Security.Cryptography.CngExportPolicies]::None
    $options.Parameters.Add([Security.Cryptography.CngProperty]::new('Length',[BitConverter]::GetBytes([int]3072),0))
    $key=[Security.Cryptography.CngKey]::Create([Security.Cryptography.CngAlgorithm]::Rsa,$name,$options)
} else {
    $key=[Security.Cryptography.CngKey]::Open($name)
}
try {
    $rsa=[Security.Cryptography.RSACng]::new($key)
    if ($Initialize) {
        [IO.File]::WriteAllBytes($public,$rsa.ExportRSAPublicKey())
        return
    }
    if ([Convert]::ToBase64String($rsa.ExportRSAPublicKey()) -cne [Convert]::ToBase64String([IO.File]::ReadAllBytes($public))) {
        throw 'Signing key mismatch'
    }
    $file=(Get-Item -LiteralPath $Binary).FullName
    $hash=(Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
    $message=[Text.Encoding]::UTF8.GetBytes("RustInspector/windows-x64/app/$Version/$hash")
    $algorithm=[Security.Cryptography.HashAlgorithmName]::SHA256
    $padding=[Security.Cryptography.RSASignaturePadding]::Pkcs1
    $sig=$rsa.SignData($message,$algorithm,$padding)
    if (!$rsa.VerifyData($message,$sig,$algorithm,$padding)) { throw 'Signature verification failed' }
    [IO.File]::WriteAllBytes("$file.sig",$sig)
} finally {
    if ($rsa) { $rsa.Dispose() }
    $key.Dispose()
}
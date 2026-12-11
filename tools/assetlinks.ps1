# Prints the `assetlinks.json` document an https App Link needs, read from the
# debug keystore: the fingerprint cannot drift from the installed build.
#
# The domain owner serves the printed JSON at
# https://<host>/.well-known/assetlinks.json as application/json. Then
# pack-apk.ps1 -AppLinkHost <host> adds the autoVerify filter and
# `adb shell pm get-app-links <package>` reports "verified".
[CmdletBinding()]
param(
    # Default: the debug keystore in $env:ANDROID_USER_HOME, or in the
    # workspace's tools\android-home when that variable is not set.
    [string]$Keystore = '',
    [string]$Alias = 'androiddebugkey',
    [string]$StorePassword = 'android',
    [string]$PackageName = 'rs.iced.android_demo',
    [string]$OutputFile = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$workspaceRoot = Split-Path -Parent $repositoryRoot

if ([string]::IsNullOrWhiteSpace($Keystore)) {
    $androidHome = if (-not [string]::IsNullOrWhiteSpace($env:ANDROID_USER_HOME)) {
        $env:ANDROID_USER_HOME
    } else {
        Join-Path $workspaceRoot 'tools\android-home'
    }
    $Keystore = Join-Path $androidHome 'debug.keystore'
}

# The JDK has no repository-local copy. JAVA_HOME from the caller wins; otherwise
# use the machine's Java installation convention, so no machine path is baked in.
function Resolve-JavaHome {
    if (-not [string]::IsNullOrWhiteSpace($env:JAVA_HOME) -and
        (Test-Path -LiteralPath ([IO.Path]::Combine($env:JAVA_HOME, 'bin', 'keytool.exe')))) {
        return $env:JAVA_HOME
    }

    $candidates = @()
    if (-not [string]::IsNullOrWhiteSpace($env:ProgramFiles)) {
        $javaRoot = [IO.Path]::Combine($env:ProgramFiles, 'Java')
        $candidates += [IO.Path]::Combine($javaRoot, 'latest', 'jdk-21')
        $candidates += [IO.Path]::Combine($javaRoot, 'latest')
        if (Test-Path -LiteralPath $javaRoot -PathType Container) {
            $candidates += @(
                Get-ChildItem -LiteralPath $javaRoot -Directory |
                    Sort-Object Name -Descending |
                    ForEach-Object { $_.FullName }
            )
        }
    }

    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath ([IO.Path]::Combine($candidate, 'bin', 'keytool.exe'))) {
            return $candidate
        }
    }

    throw 'no JDK found: set JAVA_HOME or install one under %ProgramFiles%\Java'
}

$keytool = Join-Path (Resolve-JavaHome) 'bin\keytool.exe'
if (-not (Test-Path -LiteralPath $keytool)) {
    throw "keytool not found: $keytool"
}
if (-not (Test-Path -LiteralPath $Keystore)) {
    throw "keystore not found: $Keystore"
}

# keytool is the only tool that reports the signing certificate digest, the value
# the Digital Asset Links statement authorizes.
$output = & $keytool -list -v -keystore $Keystore -alias $Alias `
    -storepass $StorePassword 2>&1 | Out-String

if ($LASTEXITCODE -ne 0) {
    throw "keytool failed: $output"
}

$match = [regex]::Match($output, 'SHA256:\s*([0-9A-F:]{95})')
if (-not $match.Success) {
    throw 'keytool did not report a SHA256 fingerprint'
}

$fingerprint = $match.Groups[1].Value

$document = @"
[
  {
    "relation": ["delegate_permission/common.handle_all_urls"],
    "target": {
      "namespace": "android_app",
      "package_name": "$PackageName",
      "sha256_cert_fingerprints": ["$fingerprint"]
    }
  }
]
"@

if ([string]::IsNullOrWhiteSpace($OutputFile)) {
    Write-Output $document
} else {
    # Written without a BOM: web-server JSON parsers commonly reject a leading BOM.
    [IO.File]::WriteAllText(
        $OutputFile,
        $document,
        (New-Object System.Text.UTF8Encoding($false)))
    Write-Output "written: $OutputFile"
    Write-Output "sha256 : $fingerprint"
}

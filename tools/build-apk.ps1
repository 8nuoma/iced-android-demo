<#
.SYNOPSIS
Builds the demo APK for one Android ABI, with the platform DEX injected.

.DESCRIPTION
cargo-apk writes every Rust target into the same `target/debug/apk` directory: an
x86_64 build silently overwrites the arm64 base APK. This script keeps the two
artifacts apart: it builds the requested ABI, copies the cargo-apk output to
`target/<abi>/`, then runs `pack-apk.ps1` against that copy. arm64-v8a covers
ARM devices; x86_64 targets emulators, the only
environment where secure settings (touch exploration, always_finish_activities)
can be written.

cargo-apk exits 101 after signing ("Bin is not compatible with Cdylib"). That
panic happens after the APK is written and signed; a fresh APK counts as success
and the exit code only warns.

Exit: throws on failure, otherwise prints the packaged APK path and its size.

.PARAMETER Abi
`arm64-v8a` (default) or `x86_64`.

.PARAMETER Release
Release profile instead of debug.

.PARAMETER SkipPack
cargo-apk base only; skips DEX injection and signing.

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build-apk.ps1 -Abi x86_64
#>
[CmdletBinding()]
param(
    [ValidateSet('arm64-v8a', 'armeabi-v7a', 'x86_64')]
    [string]$Abi = 'arm64-v8a',
    [switch]$Release,
    [switch]$SkipPack,

    # Verified https App Link host, forwarded to pack-apk. Empty keeps the APK
    # free of an autoVerify filter, which could never verify for a domain this
    # build does not own.
    [string]$AppLinkHost = '',

    # Signing key forwarded to pack-apk. Empty keeps the debug keystore.
    [string]$Keystore = '',
    [string]$KeyAlias = 'androiddebugkey',
    [string]$StorePass = 'android',
    [string]$KeyPass = 'android',

    # Output APK. Empty writes `target/<abi>/<profile>/iced-android-demo-service.apk`.
    [string]$OutputApk = ''
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repositoryRoot = Split-Path -Parent $PSScriptRoot

$targets = @{
    'arm64-v8a'   = 'aarch64-linux-android'
    'armeabi-v7a' = 'armv7-linux-androideabi'
    'x86_64'      = 'x86_64-linux-android'
}
$rustTarget = $targets[$Abi]

# cargo and rustup live beside the workspace, not on PATH, as the Kotlin
# toolchain does: the repository builds with the pinned toolchains only. Every
# path derives from the script location or an environment variable, so the
# checkout is not tied to one machine.
$workspaceRoot = Split-Path -Parent $repositoryRoot

# The JDK has no repository-local copy. JAVA_HOME from the caller wins; otherwise
# use the machine's Java installation convention, so no machine path is baked in.
function Resolve-JavaHome {
    if (-not [string]::IsNullOrWhiteSpace($env:JAVA_HOME) -and
        (Test-Path -LiteralPath ([IO.Path]::Combine($env:JAVA_HOME, 'bin', 'java.exe')))) {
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
        if (Test-Path -LiteralPath ([IO.Path]::Combine($candidate, 'bin', 'java.exe'))) {
            return $candidate
        }
    }

    $java = Get-Command java -ErrorAction SilentlyContinue
    if ($null -ne $java) {
        return (Split-Path -Parent (Split-Path -Parent $java.Source))
    }

    throw 'no JDK found: set JAVA_HOME or install one under %ProgramFiles%\Java'
}

$env:CARGO_HOME = Join-Path $workspaceRoot 'rust\cargo'
$env:RUSTUP_HOME = Join-Path $workspaceRoot 'rust\rustup'
$env:JAVA_HOME = Resolve-JavaHome
$env:ANDROID_HOME = if (-not [string]::IsNullOrWhiteSpace($env:ANDROID_HOME)) {
    $env:ANDROID_HOME
} else {
    Join-Path $workspaceRoot 'tools\android-sdk'
}
$env:ANDROID_NDK_HOME = if (-not [string]::IsNullOrWhiteSpace($env:ANDROID_NDK_HOME)) {
    $env:ANDROID_NDK_HOME
} else {
    Join-Path $env:ANDROID_HOME 'ndk\27.0.12077973'
}
$env:ANDROID_USER_HOME = if (-not [string]::IsNullOrWhiteSpace($env:ANDROID_USER_HOME)) {
    $env:ANDROID_USER_HOME
} else {
    Join-Path $workspaceRoot 'tools\android-home'
}

# Scratch space has to stay inside the workspace; confined runs refuse writes anywhere
# else for the compiler and its linkers.
$env:TEMP = Join-Path $repositoryRoot '.tmp\rust-temp'
New-Item -ItemType Directory -Path $env:TEMP -Force | Out-Null
$env:TMP = $env:TEMP
$env:PATH = "$env:CARGO_HOME\bin;$env:JAVA_HOME\bin;$env:ANDROID_HOME\platform-tools;$env:PATH"

$cargoApkBase = Join-Path $repositoryRoot 'target\debug\apk\iced-android-demo.apk'
if ($Release) {
    $cargoApkBase = Join-Path $repositoryRoot 'target\release\apk\iced-android-demo.apk'
}

# A stale base would make the "fresh APK" check below pass on the wrong file.
if (Test-Path -LiteralPath $cargoApkBase) {
    Remove-Item -LiteralPath $cargoApkBase -Force
}

$buildArguments = @('apk', 'build', '-p', 'android_demo', '--target', $rustTarget)
if ($Release) {
    $buildArguments += '--release'
}

Write-Output "building $Abi ($rustTarget)..."
& cargo @buildArguments
$cargoExit = $LASTEXITCODE

if (-not (Test-Path -LiteralPath $cargoApkBase)) {
    throw "cargo apk produced no APK at $cargoApkBase (exit $cargoExit)"
}
if ($cargoExit -ne 0) {
    # The documented cargo-apk panic happens after signing: a fresh APK is
    # complete, and any other failure writes none.
    Write-Warning "cargo apk exited $cargoExit after signing; the APK exists and is used"
}

# The profile is part of the path: a release build must not overwrite the debug
# artifact the device tests install.
$profileName = if ($Release) { 'release' } else { 'debug' }
$abiDirectory = Join-Path $repositoryRoot "target\$Abi\$profileName"
New-Item -Path $abiDirectory -ItemType Directory -Force | Out-Null
$baseApk = Join-Path $abiDirectory 'iced-android-demo.apk'
Copy-Item -LiteralPath $cargoApkBase -Destination $baseApk -Force
Write-Output "base APK: $baseApk"

if ($SkipPack) {
    Write-Output 'skipping DEX injection (SkipPack)'
    return
}

$serviceApk = if ([string]::IsNullOrWhiteSpace($OutputApk)) {
    Join-Path $abiDirectory 'iced-android-demo-service.apk'
} elseif ([System.IO.Path]::IsPathRooted($OutputApk)) {
    $OutputApk
} else {
    Join-Path $repositoryRoot $OutputApk
}
$pack = Join-Path $repositoryRoot 'tools\pack-apk.ps1'
$packArguments = @{
    BaseApk = $baseApk
    OutputApk = $serviceApk
}
if ($AppLinkHost) {
    $packArguments['AppLinkHost'] = $AppLinkHost
}
if ($Keystore) {
    $packArguments['Keystore'] = $Keystore
    $packArguments['KeyAlias'] = $KeyAlias
    $packArguments['StorePass'] = $StorePass
    $packArguments['KeyPass'] = $KeyPass
}

& powershell -NoProfile -ExecutionPolicy Bypass -File $pack @packArguments
if ($LASTEXITCODE -ne 0) {
    throw "pack-apk failed for $Abi"
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [System.IO.Compression.ZipFile]::OpenRead($serviceApk)
try {
    $nativeEntries = @(
        $zip.Entries |
            Where-Object { $_.FullName -like 'lib/*' } |
            ForEach-Object { $_.FullName }
    )
    $hasDex = @($zip.Entries | Where-Object { $_.FullName -eq 'classes.dex' }).Count -gt 0
} finally {
    $zip.Dispose()
}

if (-not $hasDex) {
    throw "the packaged APK has no classes.dex: $serviceApk"
}
if ($nativeEntries.Count -eq 0) {
    throw "the packaged APK has no native library: $serviceApk"
}

Write-Output "packaged: $serviceApk"
Write-Output ("native  : " + ($nativeEntries -join ', '))
Write-Output ("size    : {0:N0} bytes" -f (Get-Item -LiteralPath $serviceApk).Length)

# Installs the armv7 standard library into the pinned Rust toolchain.
#
# `rustup target add armv7-linux-androideabi` fails when the configured mirror
# does not carry that component; the official distribution does. Re-running the
# script is a no-op once the library is installed.

[CmdletBinding()]
param(
    # Rust toolchain directory; defaults to $env:RUSTUP_HOME.
    [string]$RustupHome = $env:RUSTUP_HOME,

    # Scratch directory for the download and the extracted tree.
    [string]$TempRoot = ''
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ([string]::IsNullOrWhiteSpace($RustupHome)) {
    $RustupHome = Join-Path $env:USERPROFILE '.rustup'
}

$repositoryRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($TempRoot)) {
    $TempRoot = Join-Path $repositoryRoot '.tmp\rust-std-armv7'
}

$rustc = Get-Command rustc -ErrorAction Stop
$sysroot = (& $rustc.Source --print sysroot).Trim()
$versionLine = (& $rustc.Source --version) -join ' '
$versionMatch = [regex]::Match($versionLine, '(\d+\.\d+\.\d+)\s+\([0-9a-f]+\s+(\d{4}-\d{2}-\d{2})\)')

if (-not $versionMatch.Success) {
    throw "cannot parse rustc --version: $versionLine"
}

$version = $versionMatch.Groups[1].Value
$date = $versionMatch.Groups[2].Value
$destination = Join-Path $sysroot 'lib\rustlib\armv7-linux-androideabi'
$installed = Get-ChildItem (Join-Path $destination 'lib') -Filter 'libstd*.rlib' -ErrorAction SilentlyContinue

if ($null -ne $installed) {
    Write-Output "armv7 standard library already installed in $sysroot"
    exit 0
}

$url = "https://static.rust-lang.org/dist/$date/rust-std-$version-armv7-linux-androideabi.tar.xz"
$archive = Join-Path $TempRoot "rust-std-$version-armv7-linux-androideabi.tar.xz"
$extracted = Join-Path $TempRoot 'extracted'

New-Item -ItemType Directory -Force $TempRoot | Out-Null

if (-not (Test-Path -LiteralPath $archive)) {
    Write-Output "downloading $url"
    Invoke-WebRequest -Uri $url -OutFile $archive -UseBasicParsing
}

# The distribution publishes a per-file checksum next to the tarball; a
# mismatch means a corrupt or substituted download, and the archive is
# discarded instead of installed.
$checksumUrl = "$url.sha256"
$checksum = (Invoke-WebRequest -Uri $checksumUrl -UseBasicParsing).Content.Trim()
$expected = ($checksum -split '\s+')[0].ToUpperInvariant()
$actual = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash

if ($actual -ne $expected) {
    Remove-Item -LiteralPath $archive -Force
    throw "checksum mismatch for $archive`: expected $expected, got $actual"
}

if (Test-Path -LiteralPath $extracted) {
    Remove-Item -LiteralPath $extracted -Recurse -Force
}

New-Item -ItemType Directory -Force $extracted | Out-Null
tar -xf $archive -C $extracted
if ($LASTEXITCODE -ne 0) {
    throw "cannot extract $archive"
}

$source = Join-Path $extracted "rust-std-$version-armv7-linux-androideabi\rust-std-armv7-linux-androideabi\lib\rustlib\armv7-linux-androideabi"
if (-not (Test-Path -LiteralPath $source)) {
    throw "unexpected archive layout: $source is missing"
}

New-Item -ItemType Directory -Force $destination | Out-Null
Copy-Item (Join-Path $source '*') -Destination $destination -Recurse -Force

Write-Output "installed armv7 standard library into $sysroot"

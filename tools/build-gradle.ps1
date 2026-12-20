# Builds the demo APK/AAB through the official Android toolchain.
#
# Rust produces the cdylib, then Gradle compiles the Kotlin bridge, merges the
# native library, signs and packages. This replaces the cargo-apk path for
# releases; tools/build-apk.ps1 remains as the legacy route.

[CmdletBinding()]
param(
    # ABI to build: arm64-v8a, armeabi-v7a or x86_64.
    [ValidateSet('arm64-v8a', 'armeabi-v7a', 'x86_64')]
    [string]$Abi = 'arm64-v8a',

    # Release profile and release signing; debug otherwise.
    [switch]$Release,

    # Bundle instead of an APK.
    [switch]$Bundle,

    # Gradle installation; defaults to tools/gradle-8.9 beside the repository.
    [string]$GradleHome = '',

    # Gradle cache; defaults to <repository>/.gradle.
    [string]$GradleUserHome = '',

    # Refuse network access; every dependency must be cached.
    [switch]$Offline,

    # Extra cargo features, e.g. iced/frame-timing for the frame logs.
    [string[]]$Features = @()
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$project = Join-Path $repositoryRoot 'examples\android\gradle'
$rustTarget = @{
    'arm64-v8a'   = 'aarch64-linux-android'
    'armeabi-v7a' = 'armv7-linux-androideabi'
    'x86_64'      = 'x86_64-linux-android'
}[$Abi]

if ([string]::IsNullOrWhiteSpace($GradleHome)) {
    # The distribution is installed beside the workspace, not in the
    # repository; check both places before falling back to PATH.
    $searchRoots = @(
        (Join-Path $repositoryRoot 'tools'),
        (Join-Path (Split-Path -Parent $repositoryRoot) 'tools')
    )

    foreach ($root in $searchRoots) {
        $candidate = Join-Path $root 'gradle-8.9'
        $launcher = Join-Path $candidate 'bin\gradle.bat'

        if (Test-Path -LiteralPath $launcher) {
            $GradleHome = $candidate
            break
        }
    }
}

if ([string]::IsNullOrWhiteSpace($GradleUserHome)) {
    # Prefer a populated cache: the workspace usually keeps one beside the
    # repository, because the distribution is installed there too.
    $candidates = @(
        (Join-Path $repositoryRoot '.gradle'),
        (Join-Path (Split-Path -Parent $repositoryRoot) '.gradle')
    )

    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath (Join-Path $candidate 'caches\modules-2\files-2.1')) {
            $GradleUserHome = $candidate
            break
        }
    }

    if ([string]::IsNullOrWhiteSpace($GradleUserHome)) {
        $GradleUserHome = $candidates[0]
    }
}

$gradle = Join-Path $GradleHome 'bin\gradle.bat'

if (-not (Test-Path -LiteralPath $gradle)) {
    $onPath = Get-Command gradle -ErrorAction SilentlyContinue

    if ($null -eq $onPath) {
        throw "Gradle not found at $gradle and not on PATH"
    }

    $gradle = $onPath.Source
}

if ([string]::IsNullOrWhiteSpace($env:ANDROID_HOME)) {
    throw 'ANDROID_HOME is not set'
}

$ndk = $env:ANDROID_NDK_HOME

if ([string]::IsNullOrWhiteSpace($ndk)) {
    throw 'ANDROID_NDK_HOME is not set'
}

$bin = Join-Path $ndk 'toolchains\llvm\prebuilt\windows-x86_64\bin'
$clang = @{
    'arm64-v8a'   = 'aarch64-linux-android26-clang.cmd'
    'armeabi-v7a' = 'armv7a-linux-androideabi26-clang.cmd'
    'x86_64'      = 'x86_64-linux-android26-clang.cmd'
}[$Abi]

$underscored = $rustTarget.Replace('-', '_')
$clangxx = $clang.Replace('-clang.cmd', '-clang++.cmd')

# The cc crate resolves both the target spelling and the underscored one, and
# GameActivity compiles C++, so the variables are set under both names.
foreach ($name in @($underscored, $rustTarget)) {
    Set-Item -Path "env:CC_$name" -Value (Join-Path $bin $clang)
    Set-Item -Path "env:CXX_$name" -Value (Join-Path $bin $clangxx)
    Set-Item -Path "env:AR_$name" -Value (Join-Path $bin 'llvm-ar.exe')
}

Set-Item -Path "env:CARGO_TARGET_$($underscored.ToUpperInvariant())_LINKER" -Value (Join-Path $bin $clang)
$env:GRADLE_USER_HOME = $GradleUserHome

$profile = if ($Release) { 'release' } else { 'debug' }
$variant = if ($Release) { 'Release' } else { 'Debug' }

$cargoArguments = @('build', '-p', 'android_demo', '--target', $rustTarget)

if ($Release) {
    $cargoArguments += '--release'
}

if ($Features.Count -gt 0) {
    $cargoArguments += @('--features', ($Features -join ','))
}

Write-Output "building $Abi ($rustTarget) with cargo..."
& cargo @cargoArguments

if ($LASTEXITCODE -ne 0) {
    throw "cargo build failed with exit code $LASTEXITCODE"
}

if ($Release) {
    # Gradle packages the cdylib as cargo emitted it; strip debug symbols here
    # so the APK carries the same size class as the legacy path.
    $library = Join-Path $repositoryRoot "target\$rustTarget\release\libandroid_demo.so"
    $strip = Join-Path $bin 'llvm-strip.exe'

    & $strip --strip-all $library

    if ($LASTEXITCODE -ne 0) {
        throw "llvm-strip failed with exit code $LASTEXITCODE"
    }
}

$task = if ($Bundle) { ":app:bundle$variant" } else { ":app:assemble$variant" }
$gradleArguments = @('-p', $project, $task, "-Pabi=$Abi", "-Pprofile=$profile", '--no-daemon')

if ($Offline) {
    $gradleArguments += '--offline'
}

Write-Output "running gradle $task..."
& $gradle @gradleArguments

if ($LASTEXITCODE -ne 0) {
    throw "Gradle build failed with exit code $LASTEXITCODE"
}

$output = if ($Bundle) {
    Get-ChildItem (Join-Path $project "app\build\outputs\bundle\$profile") -Filter '*.aab' |
        Select-Object -First 1
} else {
    Get-ChildItem (Join-Path $project "app\build\outputs\apk\$profile") -Filter '*.apk' |
        Select-Object -First 1
}

if ($null -eq $output) {
    throw "Gradle produced no artifact under $project\app\build\outputs"
}

$destination = Join-Path $repositoryRoot "target\$Abi\gradle"
New-Item -ItemType Directory -Force $destination | Out-Null
Copy-Item $output.FullName $destination -Force

Write-Output "artifact: $(Join-Path $destination $output.Name) ($($output.Length) bytes)"

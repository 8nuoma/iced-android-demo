# Builds an Android App Bundle (.aab) from the APK cargo-apk produced.
#
# cargo-apk emits APKs only and bundletool cannot convert one, so the bundle's
# resources are rebuilt in proto format and the base module assembled by hand:
#
#   apktool decode  ->  aapt2 compile/link --proto-format  ->  base/ layout
#   ->  BundleConfig.pb (generated from bundletool's own classes)  ->  zip
#   ->  sign with the upload key  ->  bundletool validate
#
# Version code and SDK range are copied from the wrapped APK: without them
# bundletool rejects the manifest. Play checks every device's ABI against the
# bundle and refuses to install an app whose bundle lacks it, so a bundle from
# one APK limits the release to that APK's ABI. -AdditionalAbis adds more ABIs'
# native libraries to the same base module; manifest, resources and dex still
# come from the -Abi APK, because lib/<abi>/ is the only ABI-specific part and a
# second manifest would make two modules.
#
# Play App Signing keeps the app signing key at Google and checks only the upload
# key, so these key parameters default to the release keystore cargo-apk already
# signs the APKs with.
#
# Usage:
#   tools\build-aab.ps1 -Abi arm64-v8a
#   tools\build-aab.ps1 -Abi arm64-v8a -AdditionalAbis x86_64
#   tools\build-aab.ps1 -Abi arm64-v8a -AdditionalAbis x86_64 -UniversalApk
#   tools\build-aab.ps1 -Abi arm64-v8a -Keystore D:\keys\upload.jks `
#       -KeyAlias upload -StorePass secret -KeyPass secret
#
# -UniversalApk also runs `bundletool build-apks --mode=universal` with the same
# key and extracts universal.apk next to the bundle, the fastest way to check that
# the bundle installs.

[CmdletBinding()]
param(
    # Primary ABI: its APK supplies the manifest, resources and dex, and its name
    # decides the bundle path.
    [Parameter(Mandatory = $true)]
    [ValidateSet('arm64-v8a', 'armeabi-v7a', 'x86_64')]
    [string]$Abi,

    # These ABIs' native libraries join the same base module; empty by default,
    # which keeps a plain -Abi build a single-ABI bundle. arm64-v8a is what
    # phones need, x86_64 lets the emulator install the same upload.
    [ValidateSet('arm64-v8a', 'armeabi-v7a', 'x86_64')]
    [string[]]$AdditionalAbis = @(),

    # Also build a universal APK from the bundle and print its path.
    [switch]$UniversalApk,

    # Upload key for the bundle. Under Play App Signing the app signing key stays
    # at Google, so this key only proves the upload is the developer's; a
    # relative path resolves against the repository.
    [string]$Keystore = 'examples\android\release.keystore',

    [string]$KeyAlias = 'iced-android-demo',

    [string]$StorePass = 'iced-android-demo',

    [string]$KeyPass = 'iced-android-demo'
)

$ErrorActionPreference = 'Stop'

$repo = Split-Path -Parent $PSScriptRoot
$workspaceRoot = Split-Path -Parent $repo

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

$sdk = if (-not [string]::IsNullOrWhiteSpace($env:ANDROID_HOME)) {
    $env:ANDROID_HOME
} else {
    Join-Path $workspaceRoot 'tools\android-sdk'
}
$toolsDir = Join-Path $workspaceRoot 'tools'
$apktool = Join-Path $toolsDir 'apktool\apktool.jar'
$bundletool = Join-Path $toolsDir 'bundletool-all.jar'
$aapt2 = Join-Path $sdk 'build-tools\34.0.0\aapt2.exe'
$androidJar = Join-Path $sdk 'platforms\android-34\android.jar'
$javaHome = Resolve-JavaHome
$java = Join-Path $javaHome 'bin\java.exe'
$javac = Join-Path $javaHome 'bin\javac.exe'
$jarsigner = Join-Path $javaHome 'bin\jarsigner.exe'

# Relative keystore paths resolve against the repository: the default works from
# any directory, an explicit upload key may be absolute.
if (-not [IO.Path]::IsPathRooted($Keystore)) {
    $Keystore = Join-Path $repo $Keystore
}

# The first ABI is primary and owns the manifest, resources and dex; the rest
# contribute their native libraries only.
$bundleAbis = @($Abi)
foreach ($extraAbi in $AdditionalAbis) {
    if ($extraAbi -eq $Abi) {
        throw "the additional ABI $extraAbi is already the primary -Abi"
    }
    if ($bundleAbis -notcontains $extraAbi) {
        $bundleAbis += $extraAbi
    }
}

$apk = Join-Path $repo "target\$Abi\release\iced-android-demo-service.apk"

foreach ($required in @($apktool, $bundletool, $aapt2, $androidJar, $java, $javac, $jarsigner, $Keystore, $apk)) {
    if (-not (Test-Path $required)) {
        throw "missing input: $required"
    }
}

# Every ABI in the bundle needs its own release APK; a missing one is reported
# here with the command that produces it, not silently left out of the bundle.
$extraApks = @{}
for ($index = 1; $index -lt $bundleAbis.Count; $index++) {
    $extraAbi = $bundleAbis[$index]
    $extraApk = Join-Path $repo "target\$extraAbi\release\iced-android-demo-service.apk"
    if (-not (Test-Path $extraApk)) {
        throw "missing input for -AdditionalAbis ${extraAbi}: $extraApk (build it with tools\build-apk.ps1 -Abi $extraAbi -Release)"
    }
    $extraApks[$extraAbi] = $extraApk
}

$work = Join-Path $repo ".tmp\aab\$Abi"
$decoded = Join-Path $work 'decoded'
$protoApk = Join-Path $work 'proto.apk'
$compiled = Join-Path $work 'compiled.zip'
$base = Join-Path $work 'out'
$aab = Join-Path $repo "target\$Abi\release\iced-android-demo.aab"

Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $work, (Join-Path $base 'manifest'), (Join-Path $base 'dex') | Out-Null

# Identity comes from the APK; the bundle cannot disagree with it.
$manifestDump = & $aapt2 dump xmltree --file AndroidManifest.xml $apk | Out-String
$versionCode = [regex]::Match($manifestDump, 'versionCode\([^)]*\)=(\d+)').Groups[1].Value
$versionName = [regex]::Match($manifestDump, 'versionName\([^)]*\)="([^"]*)"').Groups[1].Value
$minSdk = [regex]::Match($manifestDump, 'minSdkVersion\([^)]*\)=(\d+)').Groups[1].Value
$targetSdk = [regex]::Match($manifestDump, 'targetSdkVersion\([^)]*\)=(\d+)').Groups[1].Value
foreach ($value in @($versionCode, $versionName, $minSdk, $targetSdk)) {
    if ([string]::IsNullOrEmpty($value)) {
        throw 'the APK manifest does not declare versionCode, versionName or the SDK range'
    }
}

Write-Host "decoding $apk"
& $java -jar $apktool decode -f -s $apk -o $decoded | Out-Null
if ($LASTEXITCODE -ne 0) {
    throw 'apktool could not decode the APK'
}

# The decoded manifest keeps neither the version identity nor uses-sdk, and
# bundletool rejects a manifest missing either.
$manifestPath = Join-Path $decoded 'AndroidManifest.xml'
$text = [IO.File]::ReadAllText($manifestPath)
$package = [regex]::Match($text, 'package="([^"]*)"').Groups[1].Value
$identity = 'package="' + $package + '" android:versionCode="' + $versionCode +
    '" android:versionName="' + $versionName + '"'
$text = $text.Replace('package="' + $package + '"', $identity)
if ($text -notmatch '<uses-sdk') {
    $text = $text.Replace(
        '<application',
        '<uses-sdk android:minSdkVersion="' + $minSdk +
            '" android:targetSdkVersion="' + $targetSdk + '"/><application')
}
[IO.File]::WriteAllText($manifestPath, $text, (New-Object System.Text.UTF8Encoding($false)))

Write-Host 'compiling resources'
& $aapt2 compile --dir (Join-Path $decoded 'res') -o $compiled
if ($LASTEXITCODE -ne 0) {
    throw 'aapt2 compile failed'
}

Write-Host 'linking the proto manifest'
& $aapt2 link --proto-format -I $androidJar --manifest $manifestPath -R $compiled -o $protoApk --auto-add-overlay
if ($LASTEXITCODE -ne 0) {
    throw 'aapt2 link failed'
}

$helper = Join-Path $repo 'tools\MakeBundleConfig.java'
$helperOut = Join-Path $work 'bundle-config'
New-Item -ItemType Directory -Force $helperOut | Out-Null
& $javac -cp $bundletool -d $helperOut $helper
if ($LASTEXITCODE -ne 0) {
    throw 'could not compile MakeBundleConfig.java against the bundletool jar'
}
& $java -cp ($bundletool + ';' + $helperOut) MakeBundleConfig (Join-Path $work 'BundleConfig.pb')
if ($LASTEXITCODE -ne 0) {
    throw 'could not write BundleConfig.pb'
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
$proto = [IO.Compression.ZipFile]::OpenRead($protoApk)
foreach ($entry in $proto.Entries) {
    $target = switch -Wildcard ($entry.FullName) {
        'AndroidManifest.xml' { Join-Path $base 'manifest\AndroidManifest.xml' }
        'resources.pb' { Join-Path $base 'resources.pb' }
        'res/*' { Join-Path $base $entry.FullName.Replace('/', '\') }
        default { $null }
    }
    if ($target) {
        New-Item -ItemType Directory -Force (Split-Path $target) | Out-Null
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $true)
    }
}
$proto.Dispose()

$apkZip = [IO.Compression.ZipFile]::OpenRead($apk)
foreach ($entry in $apkZip.Entries) {
    if ($entry.FullName -eq 'classes.dex') {
        $target = Join-Path $base 'dex\classes.dex'
    } elseif ($entry.FullName -like 'lib/*') {
        $target = Join-Path $base ('lib\' + $entry.FullName.Substring(4).Replace('/', '\'))
        New-Item -ItemType Directory -Force (Split-Path $target) | Out-Null
    } else {
        continue
    }
    [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $true)
}
$apkZip.Dispose()

# The other APKs contribute only lib/<abi>/: manifest, resources and dex already
# came from the primary APK, and a second copy would overwrite the primary files
# or add ones the module cannot use.
foreach ($extraAbi in $extraApks.Keys) {
    $extraApk = $extraApks[$extraAbi]
    $prefix = "lib/$extraAbi/"
    $copied = 0
    $extraZip = [IO.Compression.ZipFile]::OpenRead($extraApk)
    try {
        foreach ($entry in $extraZip.Entries) {
            if (-not $entry.FullName.StartsWith($prefix)) {
                continue
            }
            $target = Join-Path $base ('lib\' + $entry.FullName.Substring(4).Replace('/', '\'))
            New-Item -ItemType Directory -Force (Split-Path $target) | Out-Null
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $true)
            $copied++
        }
    } finally {
        $extraZip.Dispose()
    }
    if ($copied -eq 0) {
        throw "the release APK of ${extraAbi} has no ${prefix} entries: $extraApk"
    }
    Write-Host "added $prefix ($copied files) from $extraApk"
}

# native.pb tells bundletool which ABI each library directory belongs to. Without
# it the module has no native targeting: every generated APK carries every
# library and each device downloads all of them.
$nativeHelper = Join-Path $repo 'tools\MakeNativePb.java'
& $javac -cp $bundletool -d $helperOut $nativeHelper
if ($LASTEXITCODE -ne 0) {
    throw 'could not compile MakeNativePb.java against the bundletool jar'
}
$nativeDirectories = $bundleAbis | ForEach-Object { "lib/$_" }
& $java -cp ($bundletool + ';' + $helperOut) `
    MakeNativePb (Join-Path $base 'native.pb') @nativeDirectories
if ($LASTEXITCODE -ne 0) {
    throw 'could not write native.pb'
}

Write-Host "assembling $aab"
Remove-Item $aab -Force -ErrorAction SilentlyContinue
$bundle = [IO.Compression.ZipFile]::Open($aab, 'Create')
foreach ($file in Get-ChildItem $base -Recurse -File) {
    # Every module lives under its own name at the archive root; this script
    # builds "base", and an unprefixed entry makes bundletool read "dex" or
    # "manifest" as a module name.
    $relative = 'base/' + $file.FullName.Substring($base.Length + 1).Replace('\', '/')
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($bundle, $file.FullName, $relative) | Out-Null
}
# BundleConfig.pb describes the whole bundle: archive root, not inside the base
# module.
[IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
    $bundle, (Join-Path $work 'BundleConfig.pb'), 'BundleConfig.pb') | Out-Null
$bundle.Dispose()

# The written archive is read back instead of trusting the extraction: a bundle
# carrying one ABI builds and validates fine while limiting Play to that ABI, the
# failure this check catches.
$archive = [IO.Compression.ZipFile]::OpenRead($aab)
try {
    $nativeEntries = @(
        $archive.Entries |
            Where-Object { $_.FullName -like 'base/lib/*' } |
            ForEach-Object { $_.FullName }
    )
} finally {
    $archive.Dispose()
}
$archiveAbis = @(
    $nativeEntries |
        ForEach-Object { ($_ -split '/')[2] } |
        Sort-Object -Unique
)
foreach ($expectedAbi in $bundleAbis) {
    if ($archiveAbis -notcontains $expectedAbi) {
        throw "the bundle has no lib/$expectedAbi entries (archive has: $($archiveAbis -join ', '))"
    }
}

# Signed with the upload key: Play refuses an unsigned upload and verifies this
# signature against the app's registered upload certificate, not the app signing
# key it holds.
Write-Host "signing with the upload key $KeyAlias"
& $jarsigner -keystore $Keystore -storepass $StorePass -keypass $KeyPass $aab $KeyAlias | Out-Null
if ($LASTEXITCODE -ne 0) {
    throw 'jarsigner could not sign the bundle with the upload key'
}
& $jarsigner -verify $aab | Out-Null
if ($LASTEXITCODE -ne 0) {
    throw 'jarsigner could not verify the bundle signature'
}

Write-Host 'validating with bundletool'
& $java -jar $bundletool validate --bundle=$aab
if ($LASTEXITCODE -ne 0) {
    throw 'bundletool rejected the bundle'
}

$size = (Get-Item $aab).Length
Write-Host "aab     : $aab"
Write-Host "size    : $($size.ToString('N0')) bytes"
Write-Host ("abis    : " + ($archiveAbis -join ', '))
Write-Host ("native  : " + ($nativeEntries -join ', '))

if (-not $UniversalApk) {
    exit 0
}

$apksPath = Join-Path $work 'universal.apks'
& $java -jar $bundletool build-apks --bundle=$aab --output=$apksPath --mode=universal `
    --ks=$Keystore --ks-key-alias=$KeyAlias `
    --ks-pass=pass:$StorePass --key-pass=pass:$KeyPass
if ($LASTEXITCODE -ne 0) {
    throw 'bundletool could not build the universal APK set'
}

$apksZip = [IO.Compression.ZipFile]::OpenRead($apksPath)
try {
    $universal = $apksZip.Entries | Where-Object { $_.FullName -eq 'universal.apk' }
    if (-not $universal) {
        throw 'the APK set has no universal.apk'
    }
    $universalPath = Join-Path (Split-Path $aab) 'iced-android-demo-universal.apk'
    [IO.Compression.ZipFileExtensions]::ExtractToFile($universal, $universalPath, $true)
} finally {
    $apksZip.Dispose()
}

# A universal APK fuses every ABI of the bundle: install it to check that all of
# them reached the archive.
$universalZip = [IO.Compression.ZipFile]::OpenRead($universalPath)
try {
    $universalNative = @(
        $universalZip.Entries |
            Where-Object { $_.FullName -like 'lib/*' } |
            ForEach-Object { $_.FullName }
    )
} finally {
    $universalZip.Dispose()
}
foreach ($expectedAbi in $bundleAbis) {
    if (-not ($universalNative | Where-Object { $_ -like "lib/$expectedAbi/*" })) {
        throw "the universal APK has no lib/$expectedAbi entries"
    }
}

Write-Host "universal: $universalPath"
Write-Host "usize    : $((Get-Item $universalPath).Length.ToString('N0')) bytes"
Write-Host ("unative  : " + ($universalNative -join ', '))

<#
.SYNOPSIS
Builds winit/android/classes.dex: the APK-root bridge classes of an iced session.

.DESCRIPTION
Compiles the Kotlin and Java sources under winit/android/classes-src (custom
activity) and winit/android/service (foreground audio service) against the
android-34 platform jar, converts them with d8 into one DEX, then proves through
dexdump that the DEX holds exactly the classes the compilers emitted plus the
classes the loaders resolve by name. Kotlin is compiled first with the pinned
distribution in `-KotlinHome`; its standard library ships in the same DEX as a
d8 program input. The expected class set is the union of compiled classes and
stdlib classes, so a dropped or extra class is still a hard failure.

The three runtime bridges (ImeBridge, SystemUiBridge, PlatformBridge) are not
compiled here: they ship in winit/src/android/ime.dex and load at runtime through
InMemoryDexClassLoader. Copying them into classes.dex would give the process two
unrelated definitions of the same class name under different class loaders, the
silent contract break this script exists to prevent.

Every input is pinned and no timestamp is written into the output: a repeated run
produces identical bytes and therefore the same SHA-256. Runs from any directory;
when the execution policy refuses unsigned scripts, invoke it as
powershell -NoProfile -ExecutionPolicy Bypass -File build-classes-dex.ps1.

.PARAMETER TempRoot
Directory for the intermediate class files and the d8 output. It must stay
outside the repository or inside the repository's own .tmp directory: the sandbox
sandbox grants writes inside the workspace only, and .tmp is excluded from cargo
and asset inputs, so intermediates kept there cannot leak into the APK.

Exit: prints the DEX path, size, SHA-256, class count and desugared count; throws
on failure.
#>
[CmdletBinding()]
param(
    # Defaults derive from the environment and the script location: the
    # workspace's tools\android-sdk (or $env:ANDROID_HOME), the JDK from
    # $env:JAVA_HOME or the machine's installation, `<repo>\.tmp\classes-dex`,
    # and the workspace's tools\kotlin-home (or $env:KOTLIN_HOME).
    [string]$AndroidHome = '',
    [string]$JavaHome = '',
    [string]$TempRoot = '',
    # Kotlin compiler distribution (kotlin-compiler.jar, stdlib, reflect and the
    # compiler's runtime jars under lib/). Required only when a *.kt source
    # exists; it lives beside the workspace toolchains, outside the repository,
    # because the distribution is hundreds of megabytes.
    [string]$KotlinHome = ''
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# Build inputs, not app behaviour: bytecode version 8 and API level 26 are the
# floors the shipped DEX must respect, and the platform/build-tools pair is
# pinned so the committed file does not drift when the machine SDK is upgraded.
$javaBytecodeVersion = 8
$minDexApiLevel = 26
$platform = 'android-34'
$buildToolsVersion = '34.0.0'

$scriptDirectory = $PSScriptRoot
$winitDirectory = Split-Path -Parent $scriptDirectory
$repositoryRoot = Split-Path -Parent $winitDirectory
$workspaceRoot = Split-Path -Parent $repositoryRoot

# The JDK has no repository-local copy. JAVA_HOME from the caller wins; otherwise
# use the machine's Java installation convention, so no machine path is baked in.
function Resolve-JavaHome {
    if (-not [string]::IsNullOrWhiteSpace($env:JAVA_HOME) -and
        (Test-Path -LiteralPath ([IO.Path]::Combine($env:JAVA_HOME, 'bin', 'javac.exe')))) {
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
        if (Test-Path -LiteralPath ([IO.Path]::Combine($candidate, 'bin', 'javac.exe'))) {
            return $candidate
        }
    }

    $javac = Get-Command javac -ErrorAction SilentlyContinue
    if ($null -ne $javac) {
        return (Split-Path -Parent (Split-Path -Parent $javac.Source))
    }

    throw 'no JDK found: set JAVA_HOME or install one under %ProgramFiles%\Java'
}

if ([string]::IsNullOrWhiteSpace($AndroidHome)) {
    $AndroidHome = if (-not [string]::IsNullOrWhiteSpace($env:ANDROID_HOME)) {
        $env:ANDROID_HOME
    } else {
        Join-Path $workspaceRoot 'tools\android-sdk'
    }
}
if ([string]::IsNullOrWhiteSpace($JavaHome)) {
    $JavaHome = Resolve-JavaHome
}
if ([string]::IsNullOrWhiteSpace($TempRoot)) {
    $TempRoot = Join-Path $repositoryRoot '.tmp\classes-dex'
}
if ([string]::IsNullOrWhiteSpace($KotlinHome)) {
    $KotlinHome = if (-not [string]::IsNullOrWhiteSpace($env:KOTLIN_HOME)) {
        $env:KOTLIN_HOME
    } else {
        Join-Path $workspaceRoot 'tools\kotlin-home'
    }
}

$sourceRoots = @(
    (Join-Path $scriptDirectory 'classes-src'),
    (Join-Path $scriptDirectory 'service')
)
$dexOutput = Join-Path $scriptDirectory 'classes.dex'

$classesDirectory = Join-Path $TempRoot 'classes'
$dexDirectory = Join-Path $TempRoot 'dex'

$androidJar = Join-Path $AndroidHome "platforms\$platform\android.jar"
$javac = Join-Path $JavaHome 'bin\javac.exe'
$d8 = Join-Path $AndroidHome "build-tools\$buildToolsVersion\d8.bat"
$dexdump = Join-Path $AndroidHome "build-tools\$buildToolsVersion\dexdump.exe"

foreach ($requiredInput in @($androidJar, $javac, $d8, $dexdump) + $sourceRoots) {
    if (-not (Test-Path -LiteralPath $requiredInput)) {
        throw "missing build input: $requiredInput"
    }
}

# Intermediate class files must not land in a cargo-scanned part of the
# repository. The check is explicit: this machine's TEMP points next to the
# repository, not inside the system temp directory, and the sandbox denies
# writes outside the workspace.
$directorySeparator = [System.IO.Path]::DirectorySeparatorChar
$resolvedTemp = [System.IO.Path]::GetFullPath($TempRoot)
$repositoryTempRoot = [System.IO.Path]::GetFullPath((Join-Path $repositoryRoot '.tmp'))
$insideRepository = $resolvedTemp.StartsWith(
    "$repositoryRoot$directorySeparator", [System.StringComparison]::OrdinalIgnoreCase)
$insideRepositoryTemp = $resolvedTemp.Equals(
        $repositoryTempRoot, [System.StringComparison]::OrdinalIgnoreCase) -or
    $resolvedTemp.StartsWith(
        "$repositoryTempRoot$directorySeparator", [System.StringComparison]::OrdinalIgnoreCase)
if ($insideRepository -and -not $insideRepositoryTemp) {
    throw "temp directory $resolvedTemp must stay outside the repository $repositoryRoot or inside $repositoryTempRoot"
}

# Classes the loaders resolve by name; they must exist in every build. The rest
# of the class set derives from javac's output: classes-src is shared with the
# file-sharing, notification and theme work packages, which add their own
# packages without touching this script, and the "DEX equals javac output" check
# still catches a class d8 dropped.
$requiredDescriptors = @(
    'Lrs/iced/activity/IcedActivity;',
    'Lrs/iced/activity/IcedActivity$Event;',
    'Lrs/iced/service/AudioService;'
)

# This script owns the activity package, so every class javac emits for it must
# be one of these explicit names. Nested helpers are listed, not accepted by
# prefix: an anonymous Runnable would appear as IcedActivity$1 and silently
# change what the Rust side can resolve.
$pinnedActivityDescriptors = @(
    'Lrs/iced/activity/IcedActivity$BackCallback;',
    'Lrs/iced/activity/IcedActivity$Companion;',
    'Lrs/iced/activity/IcedActivity$BackCallbackRegistrar;',
    'Lrs/iced/activity/IcedActivity$CreateDocumentAction;',
    'Lrs/iced/activity/IcedActivity$DragListener;',
    'Lrs/iced/activity/IcedActivity$OpenDirectoryAction;',
    'Lrs/iced/activity/IcedActivity$EnterPictureInPictureAction;',
    'Lrs/iced/activity/IcedActivity$Event;',
    'Lrs/iced/activity/IcedActivity$ExitPictureInPictureAction;',
    'Lrs/iced/activity/IcedActivity$OpenAppSettingsAction;',
    'Lrs/iced/activity/IcedActivity$OpenDocumentAction;',
    'Lrs/iced/activity/IcedActivity$PickImageAction;',
    'Lrs/iced/activity/IcedActivity$RequestPermissionsAction;',
    'Lrs/iced/activity/IcedActivity$SetPictureInPictureActionsAction;',
    'Lrs/iced/activity/IcedActivity;'
)

# The media work package owns the service package and extends AudioService with
# nested classes; only the top-level name is pinned, and any other class in the
# package is rejected.
$pinnedServiceDescriptorPrefix = 'Lrs/iced/service/AudioService'

Remove-Item -LiteralPath $classesDirectory, $dexDirectory -Recurse -Force -ErrorAction SilentlyContinue
# -Path/-Force instead of -LiteralPath: New-Item only accepts the former under
# Windows PowerShell 5.1, which is the interpreter the build machines run.
New-Item -Path $classesDirectory -ItemType Directory -Force | Out-Null
New-Item -Path $dexDirectory -ItemType Directory -Force | Out-Null

# Sorted so javac and d8 get the same argument order on every machine: DEX byte
# order follows input order, and the committed file is compared by hash between
# reruns.
# Java stays a supported source language although the shipped bridge is Kotlin:
# Java-only, Kotlin-only and mixed trees are accepted (both directions were built
# by hand, a Java class calling Kotlin and Kotlin calling Java). With no Java file
# the list is empty and javac is skipped; with both present, kotlinc first reads
# the Java sources for symbol resolution and javac then compiles them against the
# Kotlin output.
$sourceFiles = @(
    Get-ChildItem -Path $sourceRoots -Filter '*.java' -Recurse -File |
        Sort-Object FullName |
        ForEach-Object { $_.FullName }
)

# Kotlin and Java reference each other: Java sources use Kotlin classes and vice
# versa. No compiler resolves the cycle alone, so kotlinc receives the Java
# sources as resolution inputs (it reads them and compiles only the .kt files),
# then javac compiles the Java sources against the Kotlin class files kotlinc
# emitted. Both write into $classesDirectory, so the descriptor set below covers
# both languages without a second bookkeeping path. kotlinc runs through its own
# `java` launch because this machine has no `kotlinc` shim; JAVA_HOME is pinned
# for the duration so the child JVM matches javac.
$kotlinFiles = @(
    Get-ChildItem -Path $sourceRoots -Filter '*.kt' -Recurse -File |
        Sort-Object FullName |
        ForEach-Object { $_.FullName }
)
$stdlibJar = $null
if ($kotlinFiles.Count -gt 0) {
    $kotlinCompiler = Join-Path $KotlinHome 'lib\kotlin-compiler.jar'
    $stdlibJar = Join-Path $KotlinHome 'lib\kotlin-stdlib.jar'
    $java = Join-Path $JavaHome 'bin\java.exe'
    if (-not (Test-Path -LiteralPath $kotlinCompiler)) {
        throw "missing Kotlin compiler: $kotlinCompiler (pass -KotlinHome with a kotlinc lib directory)"
    }
    if (-not (Test-Path -LiteralPath $stdlibJar)) {
        throw "missing Kotlin standard library: $stdlibJar"
    }
    if (-not (Test-Path -LiteralPath $java)) {
        throw "missing java: $java"
    }

    $previousJavaHome = $env:JAVA_HOME
    $env:JAVA_HOME = $JavaHome
    try {
        & $java '-cp' (Join-Path $KotlinHome 'lib\*') `
            org.jetbrains.kotlin.cli.jvm.K2JVMCompiler `
            '-kotlin-home' $KotlinHome `
            '-classpath' $androidJar `
            '-jvm-target' "1.$javaBytecodeVersion" `
            '-Xmetadata-version=1.9.0' `
            '-d' $classesDirectory @kotlinFiles @sourceFiles
    } finally {
        $env:JAVA_HOME = $previousJavaHome
    }
    if ($LASTEXITCODE -ne 0) {
        throw 'kotlinc failed'
    }
}

# -source/-target 8 only stamp the class file version; the platform API surface
# comes from the explicit bootclasspath, and -Xlint:-options hides the
# obsolete-option note. -encoding UTF-8 is required: AudioService carries a
# Chinese literal and the default Windows platform encoding would silently mangle
# it. The output directory is on the classpath too, so Java sources can reference
# the Kotlin classes compiled there above. A Kotlin-only tree has no Java source
# and skips this step.
if ($sourceFiles.Count -gt 0) {
    & $javac -source $javaBytecodeVersion -target $javaBytecodeVersion -Xlint:-options `
        -encoding UTF-8 -bootclasspath $androidJar -classpath $classesDirectory `
        -d $classesDirectory $sourceFiles
    if ($LASTEXITCODE -ne 0) {
        throw 'javac failed'
    }
}


$classFiles = @(
    Get-ChildItem -Path $classesDirectory -Filter '*.class' -Recurse -File |
        Sort-Object FullName |
        ForEach-Object { $_.FullName }
)
if ($classFiles.Count -eq 0) {
    throw 'javac produced no class file'
}

# Descriptors of exactly what javac emitted; the DEX must match one for one, so a
# class dropped by d8 or an unexpected extra fails the build.
$compiledDescriptors = @(
    $classFiles | ForEach-Object {
        $relativePath = $_.Substring($classesDirectory.Length + 1)
        $classPath = $relativePath.Substring(0, $relativePath.Length - '.class'.Length)
        'L' + $classPath.Replace('\', '/') + ';'
    }
)

# With Kotlin sources the standard library is a d8 program input: every class it
# carries lands in the DEX and belongs in the expected set. The jar is enumerated
# rather than counted by hand, which would rot on the next Kotlin upgrade.
$stdlibDescriptors = @()
if ($null -ne $stdlibJar) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $stdlibArchive = [System.IO.Compression.ZipFile]::OpenRead($stdlibJar)
    try {
        $stdlibDescriptors = @(
            $stdlibArchive.Entries |
                Where-Object {
                    $_.FullName.EndsWith('.class') -and
                    -not $_.FullName.StartsWith('META-INF/') -and
                    $_.Name -ne 'module-info.class'
                } |
                ForEach-Object {
                    'L' + $_.FullName.Substring(
                        0, $_.FullName.Length - '.class'.Length) + ';'
                }
        )
    } finally {
        $stdlibArchive.Dispose()
    }
    if ($stdlibDescriptors.Count -eq 0) {
        throw "the Kotlin standard library carries no class file: $stdlibJar"
    }
}

$expectedDescriptors = @($compiledDescriptors + $stdlibDescriptors)

# Fast fail before d8: the pinned packages must not grow unexpected classes, and
# the classes Rust resolves by name must have been compiled.
foreach ($descriptor in $compiledDescriptors) {
    if ($descriptor.StartsWith('Lrs/iced/activity/') -and
        $pinnedActivityDescriptors -notcontains $descriptor) {
        throw "unexpected class in the activity package: $descriptor (anonymous classes are not allowed there)"
    }
    if ($descriptor.StartsWith('Lrs/iced/service/') -and
        -not $descriptor.StartsWith($pinnedServiceDescriptorPrefix)) {
        throw "unexpected class in the service package: $descriptor (only AudioService and its nested classes are allowed)"
    }
}
foreach ($requiredDescriptor in $requiredDescriptors) {
    if ($compiledDescriptors -notcontains $requiredDescriptor) {
        throw "javac did not produce the required class $requiredDescriptor"
    }
}

# d8.bat starts java through JAVA_HOME, so pin it to the JDK javac just used.
$env:JAVA_HOME = $JavaHome
$d8Inputs = @($classFiles)
if ($null -ne $stdlibJar) {
    $d8Inputs += $stdlibJar
}

# The pinned d8 (build-tools 34) predates Kotlin 2.4 metadata and prints one
# warning per stdlib class it cannot rewrite. Rewriting only optimises
# reflection, so the build stays green; the lines are counted into one summary
# and the full log kept.
$d8Log = Join-Path $TempRoot 'd8.log'
$previousErrorAction = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
try {
    $d8Output = & $d8 --min-api $minDexApiLevel --lib $androidJar `
        --output $dexDirectory $d8Inputs 2>&1
    $d8ExitCode = $LASTEXITCODE
} finally {
    $ErrorActionPreference = $previousErrorAction
}
$d8Output = @($d8Output | ForEach-Object { "$_" })
$d8Output | Set-Content -LiteralPath $d8Log -Encoding UTF8

if ($d8ExitCode -ne 0) {
    $d8Output | ForEach-Object { Write-Output $_ }
    throw 'd8 failed'
}

$metadataWarnings = @(
    $d8Output | Where-Object {
        $_ -match 'Unexpected error during rewriting of Kotlin metadata' -or
        $_ -match 'has malformed kotlin.Metadata'
    }
)
if ($metadataWarnings.Count -gt 0) {
    Write-Output "d8 metadata  : $($metadataWarnings.Count) Kotlin metadata rewrites skipped (full log: $d8Log)"
}

$builtDex = Join-Path $dexDirectory 'classes.dex'
if (-not (Test-Path -LiteralPath $builtDex)) {
    throw 'd8 produced no classes.dex'
}
Copy-Item -LiteralPath $builtDex -Destination $dexOutput -Force

# dexdump is the only independent check that the committed file holds exactly the
# classes javac emitted; a stray or dropped class is a silent contract break, so
# the header count and the sorted descriptor list are compared item by item.
$header = & $dexdump -f $dexOutput
if ($LASTEXITCODE -ne 0) {
    throw 'dexdump -f failed'
}
$classDefsSize = $null
foreach ($headerLine in $header) {
    if ($headerLine -match '^\s*class_defs_size\s*:\s*(\d+)') {
        $classDefsSize = [int]$Matches[1]
    }
}
if ($null -eq $classDefsSize) {
    throw 'dexdump -f did not report class_defs_size'
}

$dump = & $dexdump $dexOutput
if ($LASTEXITCODE -ne 0) {
    throw 'dexdump failed'
}
$actualDescriptors = @(
    $dump | ForEach-Object {
        if ($_ -match "Class descriptor\s+:\s+'(L[^']+;)'") {
            $Matches[1]
        }
    }
)

$expectedSorted = @($expectedDescriptors | Sort-Object -Unique)
$actualSorted = @($actualDescriptors | Sort-Object -Unique)

# Desugaring is the one deterministic way d8 adds a class no input names: Kotlin
# stdlib lambdas become `$$ExternalSyntheticLambda*`, a few API-level backports
# arrive as `$$ExternalSyntheticBackportWithForwarding*`. Accept exactly that
# pattern and nothing else, so a dropped input class or unexplained extra still
# fails the build.
$syntheticPattern = '\$\$ExternalSynthetic'

if ($classDefsSize -ne $actualSorted.Count) {
    throw "dexdump reported $classDefsSize class definitions but listed $($actualSorted.Count) unique descriptors"
}

$missing = @($expectedSorted | Where-Object { $actualSorted -notcontains $_ })
if ($missing.Count -gt 0) {
    throw "DEX is missing $($missing.Count) class(es): $($missing -join ', ')"
}

$unexpected = @(
    $actualSorted | Where-Object {
        $expectedSorted -notcontains $_ -and $_ -notmatch $syntheticPattern
    }
)
if ($unexpected.Count -gt 0) {
    throw "DEX holds $($unexpected.Count) unexpected class(es): $($unexpected -join ', ')"
}

$syntheticCount = @(
    $actualSorted | Where-Object { $expectedSorted -notcontains $_ }
).Count

$dexFile = Get-Item -LiteralPath $dexOutput
$dexHash = (Get-FileHash -LiteralPath $dexOutput -Algorithm SHA256).Hash

Write-Output ''
Write-Output "dex path       : $($dexFile.FullName)"
Write-Output "dex size       : $($dexFile.Length) bytes"
Write-Output "dex sha256     : $dexHash"
Write-Output "class_defs_size: $classDefsSize"
Write-Output "desugared      : $syntheticCount classes synthesized by d8"
if ($actualSorted.Count -le 64) {
    Write-Output "classes        : $($actualSorted -join ', ')"
} else {
    Write-Output "classes        : $($actualSorted.Count) (full list: dexdump $dexOutput)"
}

# Builds the Android helper DEX that lets the Rust side run view work on the UI
# thread. The output is committed to src/android/ime.dex so cargo builds do not
# need a JDK or d8. The DEX carries the three rs.iced.ime bridges: input method,
# system UI and platform actions.
param(
    # Empty defaults: the SDK and the JDK are resolved below from the
    # environment and the workspace layout.
    [string]$AndroidHome = '',
    [string]$JavaHome = ''
)

$ErrorActionPreference = 'Stop'

$repositoryRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$workspaceRoot = Split-Path -Parent $repositoryRoot

if ([string]::IsNullOrWhiteSpace($AndroidHome)) {
    $AndroidHome = if (-not [string]::IsNullOrWhiteSpace($env:ANDROID_HOME)) {
        $env:ANDROID_HOME
    } else {
        Join-Path $workspaceRoot 'tools\android-sdk'
    }
}

if ([string]::IsNullOrWhiteSpace($JavaHome)) {
    $candidate = Join-Path $env:ProgramFiles 'Java\latest\jdk-21'
    $JavaHome = if (-not [string]::IsNullOrWhiteSpace($env:JAVA_HOME)) {
        $env:JAVA_HOME
    } elseif (Test-Path -LiteralPath ([IO.Path]::Combine($candidate, 'bin', 'javac.exe'))) {
        $candidate
    } else {
        $javac = Get-Command javac -ErrorAction Stop
        Split-Path -Parent (Split-Path -Parent $javac.Source)
    }
}

# Both values are build inputs, not app behaviour: Java 8 bytecode keeps the
# committed DEX reproducible, and 21 is the DEX API floor for the bridge classes.
$javaBytecodeVersion = 8
$minDexApiLevel = 21

# Pinned so the committed DEX is always built against the same platform surface
# the app targets.
$platform = 'android-34'
$buildToolsVersion = '34.0.0'

$root = Split-Path -Parent $PSScriptRoot
$sources = @(
    (Join-Path $PSScriptRoot 'ImeBridge.java'),
    (Join-Path $PSScriptRoot 'SystemUiBridge.java'),
    (Join-Path $PSScriptRoot 'PlatformBridge.java')
)
$output = Join-Path $root 'src\android\ime.dex'
$classesDirectory = Join-Path $env:TEMP 'iced-ime-classes'
$dexDirectory = Join-Path $env:TEMP 'iced-ime-dex'

Remove-Item $classesDirectory, $dexDirectory -Recurse -Force -ErrorAction SilentlyContinue
New-Item $classesDirectory, $dexDirectory -ItemType Directory | Out-Null

$androidJar = Join-Path $AndroidHome "platforms\$platform\android.jar"
$javac = Join-Path $JavaHome 'bin\javac.exe'
$d8 = Join-Path $AndroidHome "build-tools\$buildToolsVersion\d8.bat"

# Source/target 8 only marks the class file version; the platform APIs come from
# the explicit bootclasspath, and -Xlint:-options hides the obsolete-option notes.
& $javac -nowarn -Xlint:-options -source $javaBytecodeVersion -target $javaBytecodeVersion -bootclasspath $androidJar -d $classesDirectory $sources
if ($LASTEXITCODE -ne 0) { throw 'javac failed' }

# One top-level class per file and no inner/anonymous classes: d8 gets an
# explicit input list, so an unlisted class would silently be left out of the
# DEX. Fail instead of committing a DEX the loader cannot resolve.
$inputs = @(
    (Join-Path $classesDirectory 'rs\iced\ime\ImeBridge.class'),
    (Join-Path $classesDirectory 'rs\iced\ime\SystemUiBridge.class'),
    (Join-Path $classesDirectory 'rs\iced\ime\PlatformBridge.class')
)
$compiled = @(
    Get-ChildItem -Path (Join-Path $classesDirectory 'rs\iced\ime') -Filter '*.class' -File
)
$unlisted = @($compiled | Where-Object { $inputs -notcontains $_.FullName })
if ($unlisted.Count -gt 0) {
    throw "unlisted class files (inner/anonymous classes are not supported): $($unlisted.Name -join ', ')"
}

& $d8 --min-api $minDexApiLevel --lib $androidJar --output $dexDirectory $inputs
if ($LASTEXITCODE -ne 0) { throw 'd8 failed' }

$classesDex = Join-Path $dexDirectory 'classes.dex'
if (-not (Test-Path $classesDex)) { throw 'd8 produced no classes.dex' }
Copy-Item $classesDex $output -Force

Get-Item $output | Select-Object FullName, Length

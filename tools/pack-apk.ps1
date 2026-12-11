# Repackages a cargo-apk debug APK with a root `classes.dex`, the custom activity
# and the foreground-service declarations cargo-apk 0.10 cannot express.
#
# cargo-apk builds the manifest itself and never emits a dex; the only reliable
# path is to decode the signed APK, patch the decoded manifest, drop the dex in,
# rebuild, align and re-sign. Patching after the fact keeps the work independent
# of cargo-apk internals; revisit if cargo-apk grows activity/service/dex
# support.
[CmdletBinding()]
param(
    [string]$BaseApk = "target\debug\apk\iced-android-demo.apk",
    [string]$OutputApk = "target\debug\apk\iced-android-demo-service.apk",
    # The option name stays although the file now carries every APK-root
    # component (activity and service); renaming it would break existing callers and
    # shell history for no functional gain.
    [string]$ServiceDex = "winit\android\classes.dex",
    # Intermediate directory; default: <repo>\.tmp\pack. A relative value is
    # resolved against the repository, so no machine path is baked in.
    [string]$WorkDir = '',
    # Verified https App Links need a developer-controlled domain, hence a
    # parameter: empty keeps the APK free of an autoVerify filter that could
    # never verify, non-empty adds that filter.
    [string]$AppLinkHost = '',
    # Package name the manifest declares; feeds the App Links check and the
    # provider authority.
    [string]$PackageName = 'rs.iced.android_demo',
    # Drops `orientation` and `screenSize` from the activity's configChanges, so a
    # rotation destroys and recreates the activity. Off by default: the demo
    # handles rotation in place, and only a build meant to exercise re-creation
    # lets the platform rebuild it.
    [switch]$AllowActivityRecreate,

    # Exposes the audio service to other applications. Test builds only: it lets
    # `adb shell am start-foreground-service` drive playback when the demo's own
    # buttons are out of reach; a shipped build keeps the service private.
    [switch]$ExportAudioService,

    # Signing key. Empty keeps the shared debug keystore the device scripts
    # expect; a release build passes its own.
    [string]$Keystore = '',
    [string]$KeyAlias = 'androiddebugkey',
    [string]$StorePass = 'android',
    [string]$KeyPass = 'android'
)

Set-StrictMode -Version Latest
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

$javaHome = Resolve-JavaHome
# apksigner.bat and apktool launch their own JVM; pin it to the JDK resolved
# above instead of relying on the caller's PATH.
$env:JAVA_HOME = $javaHome
$java = Join-Path $javaHome 'bin\java.exe'
$jar = Join-Path $javaHome 'bin\jar.exe'
$apktool = Join-Path $workspaceRoot 'tools\apktool\apktool.jar'
$androidHome = if (-not [string]::IsNullOrWhiteSpace($env:ANDROID_HOME)) {
    $env:ANDROID_HOME
} else {
    Join-Path $workspaceRoot 'tools\android-sdk'
}
$buildTools = Join-Path $androidHome 'build-tools\34.0.0'
$aapt2 = Join-Path $buildTools 'aapt2.exe'
$zipalign = Join-Path $buildTools 'zipalign.exe'
$apksigner = Join-Path $buildTools 'apksigner.bat'
$androidUserHome = if (-not [string]::IsNullOrWhiteSpace($env:ANDROID_USER_HOME)) {
    $env:ANDROID_USER_HOME
} else {
    Join-Path $workspaceRoot 'tools\android-home'
}
$keystore = if ([string]::IsNullOrWhiteSpace($Keystore)) {
    Join-Path $androidUserHome 'debug.keystore'
} elseif ([System.IO.Path]::IsPathRooted($Keystore)) {
    $Keystore
} else {
    Join-Path $repo $Keystore
}

if ([string]::IsNullOrWhiteSpace($WorkDir)) {
    $WorkDir = Join-Path $repo '.tmp\pack'
} elseif (-not [System.IO.Path]::IsPathRooted($WorkDir)) {
    $WorkDir = Join-Path $repo $WorkDir
}

function Resolve-RepoPath([string]$path) {
    if ([System.IO.Path]::IsPathRooted($path)) { return $path }
    return Join-Path $repo $path
}

function Assert-File([string]$path, [string]$label) {
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        throw "$label not found: $path"
    }
}

function Assert-Directory([string]$path, [string]$label) {
    if (-not (Test-Path -LiteralPath $path -PathType Container)) {
        throw "$label not found: $path"
    }
}

$base = Resolve-RepoPath $BaseApk
$output = Resolve-RepoPath $OutputApk
$dex = Resolve-RepoPath $ServiceDex

Assert-File $base 'base APK'
Assert-File $dex 'classes dex'
Assert-File $java 'java'
Assert-File $apktool 'apktool jar'
Assert-Directory $buildTools 'build-tools'
Assert-File $aapt2 'aapt2'
Assert-File $zipalign 'zipalign'
Assert-File $apksigner 'apksigner'
Assert-File $keystore 'keystore'

$outputDir = Split-Path -Parent $output
if (-not (Test-Path -LiteralPath $outputDir)) {
    New-Item -ItemType Directory -Path $outputDir -Force | Out-Null
}

# The activity is declared here once: NativeName is the value cargo-apk emits,
# Name the subclass replacing it. The four attributes are the WP0/WP10 contract:
# singleTask keeps onNewIntent alive for shares and deep links, resizeable and PiP
# serve the PiP work package, the back callback flag makes the API 33 dispatcher
# the only back path.
$activity = [pscustomobject]@{
    Name = 'rs.iced.activity.IcedActivity'
    NativeName = 'android.app.NativeActivity'
    LaunchMode = 'singleTask'
    Resizeable = 'true'
    SupportsPictureInPicture = 'true'
    EnableOnBackInvokedCallback = 'true'
}

# The services are declared here once; a later receiver/provider is a new entry
# in the matching table plus the class in winit/android/classes-src.
$services = @(
    [pscustomobject]@{
        Name = 'rs.iced.service.AudioService'
        # A test build may expose the service so adb can start playback when the
        # demo controls are unreachable; a normal build keeps it private.
        Exported = if ($ExportAudioService) { 'true' } else { 'false' }
        ForegroundServiceType = 'mediaPlayback'
    }
)

# All three component tables share Name/Authorities/Exported/GrantUriPermissions,
# so one insertion path serves any of them. Authorities and GrantUriPermissions
# mean something only for a provider; a receiver entry leaves them unset.
$providers = @(
    [pscustomobject]@{
        # Authority is the package name plus a suffix: Android 11+ resolves a
        # provider by authority, so it must be unique per installed app and stable
        # across launches. FileProvider reads it back from the manifest instead of
        # repeating the string in Java.
        Name = 'rs.iced.files.FileProvider'
        Authorities = "$PackageName.files"
        Exported = 'false'
        GrantUriPermissions = 'true'
    }
)
$receivers = @(
    [pscustomobject]@{
        # Exported=false: every broadcast reaches this class through an explicit
        # PendingIntent the app sends itself, and an exported receiver would let
        # another app forge a notification action.
        Name = 'rs.iced.notify.ActionReceiver'
        Authorities = $null
        Exported = 'false'
        GrantUriPermissions = $null
    }
)

$servicePermissions = @(
    'android.permission.FOREGROUND_SERVICE',
    'android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK',
    'android.permission.WAKE_LOCK'
)

# apktool re-emits the decoded manifest, so attribute order and line breaks are
# unstable; the activity is located by its android:name value and edited in place
# rather than matched as full tag text.
function Set-ActivityElement([string]$text) {
    $activityTags = [regex]::Matches($text, '<activity(?=\s)[^>]*>')
    $target = $null
    $acceptedNames = @(
        [regex]::Escape('android:name="' + $activity.NativeName + '"'),
        [regex]::Escape('android:name="' + $activity.Name + '"')
    )
    foreach ($tag in $activityTags) {
        $isTarget = $false
        foreach ($acceptedName in $acceptedNames) {
            if ($tag.Value -match $acceptedName) { $isTarget = $true }
        }
        if ($isTarget) {
            if ($null -ne $target) {
                throw 'manifest declares more than one iced activity element'
            }
            $target = $tag
        }
    }
    if ($null -eq $target) {
        throw "manifest has no <activity> named $($activity.NativeName)"
    }

    $tagText = $target.Value
    $tagText = $tagText.Replace(
        'android:name="' + $activity.NativeName + '"',
        'android:name="' + $activity.Name + '"')

    # Appends only absent attributes, so a previously patched manifest is accepted
    # instead of growing duplicates.
    $wantedAttributes = [ordered]@{
        'android:launchMode' = $activity.LaunchMode
        'android:resizeableActivity' = $activity.Resizeable
        'android:supportsPictureInPicture' = $activity.SupportsPictureInPicture
        'android:enableOnBackInvokedCallback' = $activity.EnableOnBackInvokedCallback
    }
    $missingAttributes = @()
    foreach ($attributeName in $wantedAttributes.Keys) {
        if ($tagText -notmatch [regex]::Escape($attributeName + '=')) {
            $missingAttributes += ($attributeName + '="' + $wantedAttributes[$attributeName] + '"')
        }
    }
    if ($missingAttributes.Count -gt 0) {
        $tagText = '<activity ' + ($missingAttributes -join ' ') +
            $tagText.Substring('<activity'.Length)
    }

    return $text.Remove($target.Index, $target.Length).Insert($target.Index, $tagText)
}

# Inserts one element before </application> unless it is declared already. Fails
# when the anchor is missing: skipping the insert would produce an APK that
# installs but never registers the component.
function Add-ComponentElement([string]$text, [string]$elementName, [string]$name, [string]$attributes) {
    if ($text -match [regex]::Escape('android:name="' + $name + '"')) {
        return $text
    }
    if ($text -notmatch [regex]::Escape('    </application>')) {
        throw 'manifest has no </application>'
    }

    $element = '<' + $elementName + ' android:name="' + $name + '" ' + $attributes + '/>'
    return $text.Replace(
        '    </application>',
        '        ' + $element + "`n" + '    </application>')
}

# Shares arrive through an intent filter inside the activity element; the
# self-closing component helper cannot express children, so the block goes before
# </activity>. Two data entries share one filter: action and category match, and
# only the type differs.
function Add-ShareIntakeFilter([string]$text) {
    if ($text -match [regex]::Escape('android.intent.action.SEND')) {
        return $text
    }
    if ($text -notmatch [regex]::Escape('    </activity>')) {
        throw 'manifest has no </activity>'
    }

    $filter = "            <intent-filter>`n" +
        "                <action android:name=`"android.intent.action.SEND`"/>`n" +
        "                <action android:name=`"android.intent.action.SEND_MULTIPLE`"/>`n" +
        "                <category android:name=`"android.intent.category.DEFAULT`"/>`n" +
        "                <data android:mimeType=`"text/plain`"/>`n" +
        "                <data android:mimeType=`"image/*`"/>`n" +
        "            </intent-filter>`n"

    return $text.Replace('    </activity>', $filter + '    </activity>')
}

# Verified https App Links need an autoVerify intent filter inside the activity
# element, added only when a host is configured: an unverified autoVerify filter
# makes the system retry verification forever and never open the link directly.
function Add-AppLinkFilter([string]$text) {
    if ([string]::IsNullOrWhiteSpace($AppLinkHost)) {
        return $text
    }
    if ($text -match [regex]::Escape('android:host="' + $AppLinkHost + '"')) {
        return $text
    }
    if ($text -notmatch [regex]::Escape('    </activity>')) {
        throw 'manifest has no </activity>'
    }

    $filter = "            <intent-filter android:autoVerify=`"true`">`n" +
        "                <action android:name=`"android.intent.action.VIEW`"/>`n" +
        "                <category android:name=`"android.intent.category.DEFAULT`"/>`n" +
        "                <category android:name=`"android.intent.category.BROWSABLE`"/>`n" +
        "                <data android:scheme=`"https`" android:host=`"" + $AppLinkHost + "`"/>`n" +
        "            </intent-filter>`n"

    return $text.Replace('    </activity>', $filter + '    </activity>')
}

# Removes the two configuration changes that decide whether a rotation recreates
# the activity. Tokens split on `|` and compared exactly: `smallestScreenSize`
# contains `screenSize` as a substring.
function Remove-ActivityRotationConfigChanges([string]$text) {
    $activityTags = [regex]::Matches($text, '<activity(?=\s)[^>]*>')
    foreach ($tag in $activityTags) {
        if ($tag.Value -notmatch [regex]::Escape('android:name="' + $activity.Name + '"')) {
            continue
        }

        $attribute = [regex]::Match($tag.Value, 'android:configChanges="([^"]*)"')
        if (-not $attribute.Success) {
            throw "activity $($activity.Name) declares no android:configChanges to trim"
        }

        $kept = @($attribute.Groups[1].Value -split '\|' |
            Where-Object { $_ -ne 'orientation' -and $_ -ne 'screenSize' })
        if ($kept.Count -eq 0) {
            throw 'trimming orientation and screenSize left configChanges empty'
        }

        $replacement = 'android:configChanges="' + ($kept -join '|') + '"'
        $newTag = $tag.Value.Remove($attribute.Index, $attribute.Length).
            Insert($attribute.Index, $replacement)

        return $text.Remove($tag.Index, $tag.Length).Insert($tag.Index, $newTag)
    }

    throw "manifest has no <activity> named $($activity.Name)"
}

function Write-Manifest([string]$path) {    $text = [IO.File]::ReadAllText($path)
    if ($text -match 'android:hasCode="false"') {
        $text = $text.Replace('android:hasCode="false"', 'android:hasCode="true"')
    } elseif ($text -notmatch 'android:hasCode="true"') {
        throw 'manifest has neither hasCode="false" nor hasCode="true"'
    }

    foreach ($permission in $servicePermissions) {
        if ($text -notmatch [regex]::Escape($permission)) {
            $anchor = '<uses-permission android:name="android.permission.VIBRATE"/>'
            if ($text -match [regex]::Escape($anchor)) {
                $text = $text.Replace(
                    $anchor,
                    $anchor + "`n    " + '<uses-permission android:name="' + $permission + '"/>'
                )
            } else {
                # A base APK declaring no permissions has no anchor to grow from,
                # and the declaration must be a child of <manifest>: insert it
                # before the application element.
                $applicationIndex = $text.IndexOf('<application')
                if ($applicationIndex -lt 0) {
                    throw "cannot find <application> to insert $permission before"
                }

                $text = $text.Insert(
                    $applicationIndex,
                    '<uses-permission android:name="' + $permission + '"/>' + "`n    "
                )
            }
        }
    }

# Sets one attribute on the single <application> element, appended only when
# absent, so a previously patched manifest stays valid.
function Set-ApplicationAttribute([string]$text, [string]$name, [string]$value) {
    if ($text -match [regex]::Escape($name + '=')) {
        return $text
    }

    $match = [regex]::Match($text, '<application\b')
    if (-not $match.Success) {
        throw 'manifest has no <application> element to patch'
    }

    $insertion = ' ' + $name + '="' + $value + '"'
    return $text.Insert($match.Index + $match.Length, $insertion)
}

    $text = Set-ApplicationAttribute $text 'android:supportsRtl' 'true'
    # The demo keeps state in memory and loads no network content: no backup copy,
    # no cleartext traffic. Both opt out of permissive platform defaults.
    $text = Set-ApplicationAttribute $text 'android:allowBackup' 'false'
    $text = Set-ApplicationAttribute $text 'android:usesCleartextTraffic' 'false'
    $text = Set-ApplicationAttribute $text 'android:roundIcon' '@mipmap/ic_launcher'
    # Per-app language selector; res/values resources follow it.
    $text = Set-ApplicationAttribute $text 'android:localeConfig' '@xml/locales_config'
    $text = Set-ActivityElement $text
    if ($AllowActivityRecreate) {
        $text = Remove-ActivityRotationConfigChanges $text
    }
    $text = Add-ShareIntakeFilter $text
    $text = Add-AppLinkFilter $text

    foreach ($service in $services) {
        $text = Add-ComponentElement $text 'service' $service.Name `
            ('android:exported="' + $service.Exported +
                '" android:foregroundServiceType="' + $service.ForegroundServiceType + '" android:stopWithTask="false"')
    }

# Puts the application in the text selection menu.
#
# ACTION_PROCESS_TEXT carries the selection in EXTRA_PROCESS_TEXT; the activity
# reads it into the same text field a share uses.
function Add-ProcessTextFilter([string]$text) {
    if ($text -match [regex]::Escape('android.intent.action.PROCESS_TEXT')) {
        return $text
    }
    if ($text -notmatch [regex]::Escape('    </activity>')) {
        throw 'manifest has no </activity>'
    }

    $filter = "            <intent-filter>`n" +
        "                <action android:name=`"android.intent.action.PROCESS_TEXT`"/>`n" +
        "                <category android:name=`"android.intent.category.DEFAULT`"/>`n" +
        "                <data android:mimeType=`"text/plain`"/>`n" +
        "            </intent-filter>`n"

    return $text.Replace('    </activity>', $filter + '    </activity>')
}
# Puts the application in the "Open with" list for images.
#
# A VIEW filter differs from a share filter: categories DEFAULT and BROWSABLE, and
# data entries naming schemes as well as mime types. The activity receives the
# image URI as launch data, which the demo already reports; no extra intent
# handling is needed.
function Add-ViewImageFilter([string]$text) {
    # The demo already declares a VIEW filter for its deep link scheme; the guard
    # looks for the content scheme this function adds.
    if ($text -match [regex]::Escape('android:scheme="content"')) {
        return $text
    }
    if ($text -notmatch [regex]::Escape('    </activity>')) {
        throw 'manifest has no </activity>'
    }

    $filter = "            <intent-filter>`n" +
        "                <action android:name=`"android.intent.action.VIEW`"/>`n" +
        "                <category android:name=`"android.intent.category.DEFAULT`"/>`n" +
        "                <category android:name=`"android.intent.category.BROWSABLE`"/>`n" +
        "                <data android:scheme=`"content`"/>`n" +
        "                <data android:scheme=`"file`"/>`n" +
        "                <data android:mimeType=`"image/*`"/>`n" +
        "                <data android:mimeType=`"video/*`"/>`n" +
        "                <data android:mimeType=`"audio/*`"/>`n" +
        "            </intent-filter>`n"

    return $text.Replace('    </activity>', $filter + '    </activity>')
}

# Declares the static launcher shortcuts in `res/xml/shortcuts.xml`.
#
# cargo-apk compiles the resource with the rest of `res`; the meta-data is what
# makes the launcher read it: an APK without it silently shows no shortcuts.
function Add-ShortcutsMetadata([string]$text) {
    if ($text -match [regex]::Escape('android.app.shortcuts')) {
        return $text
    }
    if ($text -notmatch [regex]::Escape('    </activity>')) {
        throw 'manifest has no </activity>'
    }

    $metadata = "            <meta-data android:name=`"android.app.shortcuts`" " +
        "android:resource=`"@xml/shortcuts`"/>`n"

    return $text.Replace('    </activity>', $metadata + '    </activity>')
}
# Declares the quick settings tile.
#
# A tile service needs BIND_QUICK_SETTINGS_TILE and a filter naming the tile
# action; the component helper inserts childless elements only, so the block goes
# before </application>.
function Add-TileService([string]$text, [string]$serviceName) {
    if ($text -match [regex]::Escape($serviceName)) {
        return $text
    }
    if ($text -notmatch [regex]::Escape('    </application>')) {
        throw 'manifest has no </application>'
    }

    $service = "    <service android:name=`"$serviceName`" android:exported=`"true`"" +
        " android:permission=`"android.permission.BIND_QUICK_SETTINGS_TILE`">`n" +
        "        <intent-filter>`n" +
        "            <action android:name=`"android.service.quicksettings.action.QS_TILE`"/>`n" +
        "        </intent-filter>`n" +
        "    </service>`n"

    return $text.Replace('    </application>', $service + '    </application>')
}
# Declares the home-screen widget provider.
#
# A widget needs an update filter and meta-data naming the provider info; the
# component helper inserts neither, so the block goes before </application>.
function Add-WidgetProvider([string]$text, [string]$providerName) {
    if ($text -match [regex]::Escape($providerName)) {
        return $text
    }
    if ($text -notmatch [regex]::Escape('    </application>')) {
        throw 'manifest has no </application>'
    }

    $receiver = "    <receiver android:name=`"$providerName`" android:exported=`"true`">`n" +
        "        <intent-filter>`n" +
        "            <action android:name=`"android.appwidget.action.APPWIDGET_UPDATE`"/>`n" +
        "        </intent-filter>`n" +
        "        <meta-data android:name=`"android.appwidget.provider`" " +
        "android:resource=`"@xml/widget_info`"/>`n" +
        "    </receiver>`n"

    return $text.Replace('    </application>', $receiver + '    </application>')
}
# Declares the media browser service contract on the audio service.
#
# Media resumption re-binds the service as a browser client; without the filter
# the platform never considers it, even though the class derives from
# MediaBrowserService. The element was inserted self-closing above, so this
# rewrites it with the filter as its only child.
function Add-MediaBrowserFilter([string]$text, [string]$serviceName) {
    $pattern = '<service[^>]*android:name="' + [regex]::Escape($serviceName) + '"[^>]*/>'
    $match = [regex]::Match($text, $pattern)
    if (-not $match.Success) {
        throw "manifest has no self-closing service element for $serviceName"
    }
    if ($match.Value -match 'MediaBrowserService') {
        return $text
    }

    $open = $match.Value.Substring(0, $match.Value.Length - 2)
    $replacement = $open + '><intent-filter>' +
        '<action android:name="android.media.browse.MediaBrowserService"/>' +
        '</intent-filter></service>'

    return $text.Remove($match.Index, $match.Length).Insert($match.Index, $replacement)
}

    foreach ($service in $services) {
        $text = Add-MediaBrowserFilter $text $service.Name
    }

    foreach ($provider in $providers) {
        $text = Add-ComponentElement $text 'provider' $provider.Name `
            ('android:authorities="' + $provider.Authorities +
                '" android:exported="' + $provider.Exported +
                '" android:grantUriPermissions="' + $provider.GrantUriPermissions + '"')
    }

    foreach ($receiver in $receivers) {
        $text = Add-ComponentElement $text 'receiver' $receiver.Name `
            ('android:exported="' + $receiver.Exported + '"')
    }

    # These helpers are defined inside this function after the calls above, so
    # they run last: PowerShell has a definition only once the statement creating
    # it has executed.
    $text = Add-ViewImageFilter $text
    $text = Add-ShortcutsMetadata $text
    $text = Add-ProcessTextFilter $text
    $text = Add-TileService $text 'rs.iced.system.DemoTileService'
    $text = Add-WidgetProvider $text 'rs.iced.system.DemoWidgetProvider'

    [IO.File]::WriteAllText($path, $text, (New-Object System.Text.UTF8Encoding($false)))
}

function Invoke-Native([string]$exe, [string[]]$arguments) {
    & $exe @arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$exe failed with exit code $LASTEXITCODE"
    }
}

if (Test-Path -LiteralPath $WorkDir) {
    Remove-Item -LiteralPath $WorkDir -Recurse -Force
}
New-Item -ItemType Directory -Path $WorkDir -Force | Out-Null

$decoded = Join-Path $WorkDir 'decoded'
$decodedManifest = Join-Path $decoded 'AndroidManifest.xml'
$unsigned = Join-Path $WorkDir 'unsigned.apk'
$aligned = Join-Path $WorkDir 'aligned.apk'

Write-Host "Decoding $base"
# The work directory is shared between runs and apktool's force flag overwrites
# only the files it writes; leftovers from a different APK (resources, lib/,
# apktool.yml) would otherwise be rebuilt into the result.
Remove-Item $decoded -Recurse -Force -ErrorAction SilentlyContinue
Invoke-Native $java @('-jar', $apktool, 'd', '-f', '-o', $decoded, $base)

# An APK without resources decodes to an apktool.yml lacking a framework entry:
# the rebuild would link without `-I android.jar` and report every framework
# attribute in the manifest as unknown. The bridge always needs the framework, so
# the entry is restored when apktool omitted it.
$apktoolYml = Join-Path $decoded 'apktool.yml'
if (Test-Path $apktoolYml) {
    $ymlText = [IO.File]::ReadAllText($apktoolYml)
    if ($ymlText -notmatch 'usesFramework') {
        $ymlText = $ymlText.Replace(
            "apkFileName: ",
            "usesFramework:`n  ids:`n  - 1`napkFileName: "
        )
        [IO.File]::WriteAllText($apktoolYml, $ymlText, (New-Object System.Text.UTF8Encoding($false)))
    }
}

Write-Host 'Patching AndroidManifest.xml'
Write-Manifest $decodedManifest

Write-Host "Installing $dex as classes.dex"
Copy-Item -LiteralPath $dex -Destination (Join-Path $decoded 'classes.dex') -Force

Write-Host 'Rebuilding APK'
Invoke-Native $java @('-jar', $apktool, 'b', $decoded, '-o', $unsigned)

Write-Host 'Aligning'
Invoke-Native $zipalign @('-f', '-p', '4', $unsigned, $aligned)

Write-Host 'Signing'
Invoke-Native $apksigner @(
    'sign',
    '--ks', $keystore,
    '--ks-pass', "pass:$StorePass",
    '--key-pass', "pass:$KeyPass",
    '--ks-key-alias', $KeyAlias,
    '--out', $output,
    $aligned
)

Write-Host 'Verifying'
$manifestDump = & $aapt2 'dump' 'xmltree' $output '--file' 'AndroidManifest.xml' | Out-String

# The base APK decides what must survive packaging: library name, whether it
# declared the demo deep link, and the activity's configChanges. Captured before
# patching, so the checks hold for any base rather than assuming the demo's
# values.
$baseDump = & $aapt2 'dump' 'xmltree' $base '--file' 'AndroidManifest.xml' | Out-String
$baseLibNameMatch = [regex]::Match($baseDump, 'lib_name[\s\S]{0,200}?android:value\([^)]*\)="([^"]*)"')
if (-not $baseLibNameMatch.Success) {
    throw 'base APK declares no android.app.lib_name value'
}
$baseLibName = $baseLibNameMatch.Groups[1].Value
$baseHasDemoScheme = $baseDump -match [regex]::Escape('iceddemo')
$baseConfigMatch = [regex]::Match($baseDump, 'configChanges\([^)]*\)=0x[0-9a-fA-F]+ \(Raw: "([^"]*)"\)')
# A base APK may declare no configChanges; then there is nothing to preserve and
# the platform rebuilds the activity for every change.
if ($baseConfigMatch.Success) {
    $baseConfigChanges = $baseConfigMatch.Groups[1].Value
    $signedConfigMatch = [regex]::Match($manifestDump, 'configChanges\([^)]*\)=0x[0-9a-fA-F]+ \(Raw: "([^"]*)"\)')
    if (-not $signedConfigMatch.Success) {
        throw 'signed APK lost the activity configChanges'
    }
    $signedConfigChanges = $signedConfigMatch.Groups[1].Value
    $expectedConfigChanges = $baseConfigChanges
    if ($AllowActivityRecreate) {
        $expectedConfigChanges = (@($baseConfigChanges -split '\|' |
            Where-Object { $_ -ne 'orientation' -and $_ -ne 'screenSize' }) -join '|')
    }

    if ($signedConfigChanges -ne $expectedConfigChanges) {
        throw "signed APK configChanges '$signedConfigChanges' differ from '$expectedConfigChanges'"
    }
}
if ($manifestDump -notmatch 'hasCode\(0x0101000c\)=true') {
    throw 'signed APK does not declare hasCode=true'
}

if ($manifestDump -notmatch [regex]::Escape($activity.Name)) {
    throw "signed APK does not declare activity $($activity.Name)"
}
if ($manifestDump -match [regex]::Escape('android.app.NativeActivity')) {
    throw 'signed APK still references android.app.NativeActivity'
}

# aapt2 prints enum/bool values numerically: the value proves the attribute
# survived. The numeric resource id is not pinned, since it may change with the
# platform version used to rebuild.
if ($manifestDump -notmatch 'launchMode\([^)]*\)=2') {
    throw 'signed APK does not declare launchMode=singleTask'
}
if ($manifestDump -notmatch 'resizeableActivity\([^)]*\)=true') {
    throw 'signed APK does not declare resizeableActivity=true'
}
if ($manifestDump -notmatch 'supportsPictureInPicture\([^)]*\)=true') {
    throw 'signed APK does not declare supportsPictureInPicture=true'
}
if ($manifestDump -notmatch 'android.media.browse.MediaBrowserService') {
    throw 'signed APK does not declare the MediaBrowserService filter'
}
if ($manifestDump -notmatch 'supportsRtl\([^)]*\)=true') {
    throw 'signed APK does not declare supportsRtl=true'
}
if ($manifestDump -notmatch 'enableOnBackInvokedCallback\([^)]*\)=true') {
    throw 'signed APK does not declare enableOnBackInvokedCallback=true'
}

# The native glue and the original intent filters must survive the activity
# rewrite; a lost lib_name meta-data makes the app fail at launch.
if ($manifestDump -notmatch [regex]::Escape('android.app.lib_name')) {
    throw 'signed APK lost the android.app.lib_name meta-data'
}
if ($manifestDump -notmatch [regex]::Escape($baseLibName)) {
    throw 'signed APK lost the native library name'
}
if ($baseHasDemoScheme -and $manifestDump -notmatch [regex]::Escape('iceddemo')) {
    throw 'signed APK lost the original deep-link intent filter'
}
if ($manifestDump -notmatch [regex]::Escape('android.intent.action.MAIN')) {
    throw 'signed APK lost the launcher intent filter'
}

# Share intake is added here, not preserved: without the filter this script
# inserts, the app cannot appear in the system share sheet.
if ($manifestDump -notmatch [regex]::Escape('android.intent.action.SEND')) {
    throw 'signed APK does not accept shared content'
}

# The App Links filter exists only when a host is configured; the verifier reads
# the signed manifest, so the check runs on the APK dump.
if (-not [string]::IsNullOrWhiteSpace($AppLinkHost)) {
    # aapt2 prints attributes as `name(0x…)="value"`: the resource id is part of
    # the line and the check has to allow it.
    $hostPattern = 'host\([^)]*\)="' + [regex]::Escape($AppLinkHost) + '"'
    if ($manifestDump -notmatch $hostPattern) {
        throw "signed APK does not declare the App Links host $AppLinkHost"
    }
    if ($manifestDump -notmatch 'autoVerify\([^)]*\)=true') {
        throw 'signed APK does not declare an autoVerify intent filter'
    }
    if ($manifestDump -notmatch [regex]::Escape($PackageName)) {
        throw "signed APK does not declare the package $PackageName"
    }
}

foreach ($service in $services) {
    if ($manifestDump -notmatch [regex]::Escape($service.Name)) {
        throw "signed APK does not declare $($service.Name)"
    }
}

# Empty tables iterate zero times today; the loops keep a future table entry from
# escaping the APK check.
foreach ($provider in $providers) {
    if ($manifestDump -notmatch [regex]::Escape($provider.Name)) {
        throw "signed APK does not declare $($provider.Name)"
    }
}

foreach ($receiver in $receivers) {
    if ($manifestDump -notmatch [regex]::Escape($receiver.Name)) {
        throw "signed APK does not declare $($receiver.Name)"
    }
}

foreach ($permission in $servicePermissions) {
    if ($manifestDump -notmatch [regex]::Escape($permission)) {
        throw "signed APK does not declare $permission"
    }
}

$entries = & $jar 'tf' $output | Out-String
if ($entries -notmatch '(^|\r?\n)classes\.dex(\r?\n|$)') {
    throw 'signed APK does not contain classes.dex'
}

Invoke-Native $apksigner @('verify', $output)

$size = (Get-Item -LiteralPath $output).Length
Write-Host ''
Write-Host "Signed APK: $output"
Write-Host "Size: $size bytes"
Write-Host 'Checks: activity name/attributes, hasCode=true, services, providers, receivers, permissions, classes.dex, signature'

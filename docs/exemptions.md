# NERVA-E exemptions

`detekt-baseline.xml` froze 30 findings that existed when detekt first ran on
the Kotlin bridge (the Kotlin migration). Each one is a **NERVA-E** exemption:
it is tolerated only with a written reason and an expiry date, and a new finding
still fails `tools/detekt-check.ps1` (`build.maxIssues: 0`). During this review
NERVA-E-030 was fixed, so 29 active exemptions remain in the baseline.

- Review date: 2026-12-11
- Expiry for every active entry: **2027-06-11** (NERVA-E-030 is resolved)
- IDs: NERVA-E-001 … NERVA-E-030, assigned in baseline order.

Policy:

1. A baseline entry without a row here (or an entry whose row has expired) must
   be fixed, not merged. Expired rows are removed together with their baseline
   entries.
2. Fixing an entry before its expiry is always preferred; the row is then
   deleted. NERVA-E-030 is already in that state (see below).
3. Re-reviewing an expiry requires a new review date, a new reason and a new
   date in both this file and the `NERVA-E` comment in `detekt.yml`.

Why the rules are tolerated in this code: the Kotlin files are JNI bridges. A
single entry point receives a wide, nullable wire record from Rust and must
return a result code instead of letting a platform exception cross the JNI
boundary, so early returns, wide parameter lists, typed exception inspection and
generic catches are the contract, not incidental complexity. The per-entry
reason below states the concrete case.

## Baseline entries

| ID | detekt rule | Location | Reason | Expiry |
| --- | --- | --- | --- | --- |
| NERVA-E-001 | ComplexCondition | `NotificationBridge.kt`, `post` input guard | One guard checks the four nullable notification inputs; splitting it would hide which field is missing. | 2027-06-11 |
| NERVA-E-002 | CyclomaticComplexMethod | `NotificationBridge.kt`, `post` | JNI entry point branches over optional channel, deep-link, group and action payloads. | 2027-06-11 |
| NERVA-E-003 | CyclomaticComplexMethod | `UriAccess.kt`, `readToFile` | Content-URI copy opens the stream and maps three distinct failure paths in one place. | 2027-06-11 |
| NERVA-E-004 | InstanceOfCheckForException | `NotificationBridge.kt`, `error is IllegalArgumentException` | The JNI boundary maps an invalid argument to its own result code, so the type must be inspected. | 2027-06-11 |
| NERVA-E-005 | InstanceOfCheckForException | `NotificationBridge.kt`, `error is SecurityException` | The same boundary maps a permission failure to a different result code than an invalid argument. | 2027-06-11 |
| NERVA-E-006 | LongParameterList | `NotificationBridge.kt`, `post` | The ten parameters mirror the notification wire record the Rust side sends, field for field. | 2027-06-11 |
| NERVA-E-007 | NestedBlockDepth | `AccessibilityBridge.kt`, `parse` | The wire-format parser walks records with explicit bounds checks, which nests the cursors. | 2027-06-11 |
| NERVA-E-008 | NestedBlockDepth | `UriAccess.kt`, `displayName` | Cursor query nests the nullable cursor/column checks, then falls back to the URI's last path segment. | 2027-06-11 |
| NERVA-E-009 | NestedBlockDepth | `UriAccess.kt`, `size` | The `SIZE` column query nests its null/column checks before the file-descriptor fallback. | 2027-06-11 |
| NERVA-E-010 | ReturnCount | `NotificationBridge.kt`, `post` | Each rejected payload has its own result code, expressed as an early return. | 2027-06-11 |
| NERVA-E-011 | ReturnCount | `PhotoCapture.kt`, `prepare` | Camera-intent setup returns early for a missing activity, target, provider, cache directory or child path. | 2027-06-11 |
| NERVA-E-012 | ReturnCount | `UriAccess.kt`, `displayName` | Metadata lookup falls back from `DISPLAY_NAME` to the URI path through early returns. | 2027-06-11 |
| NERVA-E-013 | ReturnCount | `UriAccess.kt`, `readToFile` | Early returns cover missing/parse-failed input, mkdir failure, a null stream and the three exception paths. | 2027-06-11 |
| NERVA-E-014 | ReturnCount | `UriAccess.kt`, `writeBytes` | Early returns cover missing/parse-failed input, a null stream and the two exception paths. | 2027-06-11 |
| NERVA-E-015 | SwallowedException | `AudioService.kt`, `IllegalStateException` | `MediaPlayer` calls can race release; the exception is logged and the published state left unchanged. | 2027-06-11 |
| NERVA-E-016 | TooGenericExceptionCaught | `IcedActivity.kt`, activity dispatch | JNI entry point converts any runtime failure into an error result instead of crashing the app. | 2027-06-11 |
| NERVA-E-017 | TooGenericExceptionCaught | `IcedActivity.CreateDocumentAction` | SAF create-document intent failure becomes an error code at the JNI boundary. | 2027-06-11 |
| NERVA-E-018 | TooGenericExceptionCaught | `IcedActivity.EnterPictureInPictureAction` | PiP entry is best-effort; an OEM build without it must not crash the activity. | 2027-06-11 |
| NERVA-E-019 | TooGenericExceptionCaught | `IcedActivity.ExitPictureInPictureAction` | PiP exit is best-effort for the same reason as entry. | 2027-06-11 |
| NERVA-E-020 | TooGenericExceptionCaught | `IcedActivity.OpenAppSettingsAction` | Settings intent is best-effort; a missing handler becomes an error code. | 2027-06-11 |
| NERVA-E-021 | TooGenericExceptionCaught | `IcedActivity.OpenDocumentAction` | SAF open-document intent failure becomes an error code. | 2027-06-11 |
| NERVA-E-022 | TooGenericExceptionCaught | `IcedActivity.PickImageAction` | Image-picker intent failure becomes an error code. | 2027-06-11 |
| NERVA-E-023 | TooGenericExceptionCaught | `IcedActivity.RequestPermissionsAction` | Permission-request failure becomes an error code. | 2027-06-11 |
| NERVA-E-024 | TooGenericExceptionCaught | `IcedActivity.SetPictureInPictureActionsAction` | Updating PiP actions is best-effort on API levels without the call. | 2027-06-11 |
| NERVA-E-025 | TooGenericExceptionCaught | `NotificationBridge.kt`, `post` | JNI entry point logs the platform failure and returns an error code. | 2027-06-11 |
| NERVA-E-026 | TooGenericExceptionCaught | `PhotoCapture.CameraLaunch` | Camera-activity launch failure becomes an error code. | 2027-06-11 |
| NERVA-E-027 | TooGenericExceptionCaught | `PhotoCapture.kt`, capture setup | Camera capture setup failure becomes an error code. | 2027-06-11 |
| NERVA-E-028 | TooGenericExceptionCaught | `UriAccess.kt`, resolver calls | Content-resolver failure is mapped to a result code at the JNI boundary. | 2027-06-11 |
| NERVA-E-029 | TooManyFunctions | `AudioService.kt` | One service owns the session, player, notification and browser callbacks; splitting would spread one lifecycle over several files. | 2027-06-11 |
| NERVA-E-030 | UnusedPrivateProperty | `AudioService.kt`, `SNAPSHOT_LENGTH` (removed) | Fixed by the Kotlin pass: the dead constant is gone and `readSnapshot` keeps its two literals; the baseline entry was retired. | Resolved 2026-12-11 |

## Status of the trivially fixable entry

NERVA-E-030 was the only entry fixable without redesign: the array
`readSnapshot` returns is built with two literals, so `SNAPSHOT_LENGTH` was dead
code kept alive only by its own KDoc. The Kotlin pass removed the constant, the
baseline entry is deleted, and `tools/detekt-check.ps1` now proves the finding
stays gone. The row above is kept as the historical record of the resolved
exemption; it is the only row without an expiry date.

## Formatting gate

`tools/gate.ps1` runs the plain `cargo fmt --all --check`; there is **no**
formatting allowlist. The gate is expected to pass on the committed tree. At
review time the fork-authored Rust files still differed from rustfmt 1.11; the
Rust pass formats them before the final gate run. No file is exempt: if the
check fails, format the reported files.

## Kotlin lint in CI

The ktlint and detekt CLI jars are ~70 MB each and are **not committed**. They
live beside the checkout in the developer toolchain (`<workspace>/tools/`), so
`tools/ktlint-check.ps1` and `tools/detekt-check.ps1` run offline on a machine
that has them.

`.github/workflows/gate.yml` therefore gates the Kotlin job behind the
repository variable `NERVA_KOTLIN_LINT=1`. Before enabling it, make both jars
available to the job at `tools/ktlint-cli-all.jar` and
`tools/detekt-cli-all.jar` (for example on a self-hosted runner with the
toolchain, a private setup step, or a cache restore). No download step is
invented here: the workflow must not depend on network access that the offline
build does not have. Until the variable is set, the Rust `host` and `android`
jobs remain the CI signal, and the two Kotlin gates run locally in
`tools/gate.ps1`.

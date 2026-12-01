# Android integration

Aaykra Office is split so the document layer is portable:

- `office-core` (with `default-features = false`) contains document models,
  geometry, colour, and command history. It does not link GPUI.
- `office-io` contains all parsing, writing, PDF rendering, and conversion.
  It is view-free and runs on any Rust target.
- `office-android` is a `cdylib` exposing a small JNI surface to Kotlin. It
  never links the GPUI desktop shell.
- The GPUI desktop shell lives in `office-app` and is built for Linux/X11.

## Build the native library

Install the Android NDK and `cargo-ndk`, then:

```bash
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -p office-android build --release
```

Copy the resulting `liboffice_android.so` files into:

```
app/src/main/jniLibs/<abi>/
```

Add the Kotlin facade in `android/OfficeBridge.kt` to your project. The
package must be `com.aaykra.office` because the exported JNI symbols use that
class name.

## Threading

Parsing, export, and PDF rendering are CPU-bound. Call `OfficeBridge` from
`Dispatchers.IO` (or a Kotlin coroutine on a background thread), never from
the main thread. Handles are plain integers and are not tied to a JNI thread.

## What is exposed

`open`, `kind`, `title`, `pageCount`, `pageText`, `exportPdf`, `saveAs`,
`imagesToPdf`, `lastError`, and `close`.

Errors return negative codes (`-1` invalid handle, `-2` invalid argument,
`-3` IO failure, `-4` unsupported format). Call `lastError()` for details.

## Desktop vs Android UI

GPUI 0.2.2 does not ship an Android platform backend. The Android app should
render its own Jetpack Compose UI on top of this native bridge. All document
logic, file IO, PDF generation, and conversion are shared with the desktop
app through `office-core` and `office-io`.

# Visual workspace on Windows

Open **Preview and capture** in the context panel. The panel controls one on-demand Windows preview. Closing the panel, changing threads or destroying the main window also closes the preview. If Windows is still releasing the previous window, wait for it to close before opening another.

## Website preview

Enter a full HTTP or HTTPS URL or a local address like `localhost:3000`. **Open** starts a private preview. The panel shows loading until WebView2 finishes navigation. You can cancel a slow load, retry a failed site with **Reload preview** or close the window to change addresses. Select a device size or enter a width and height in CSS pixels. The presets change viewport size only. The browser user agent, touch support and device pixel ratio still reflect the computer. You can also resize the native window.

Choose **Pick element**, then click a page element. Escape or a 30-second timeout cancels selection. Review its selector, dimensions, position, font and color. **Add to draft** appends the information as untrusted JSON. The picker does not collect field values, page text or a screenshot. A page can falsify its data, so review it before sending.

The selected website has network access for its scripts and resources. Top-level navigation must stay on the original scheme, host and port. Embedded frames, popups, downloads, external protocol launches, browser permissions, screen sharing, basic authentication prompts, password saving and autofill are disabled. Applications that need these features or a cross-site sign-in redirect may not work.

## HTML answers

Open an HTML block from a reply or paste HTML or SVG into the **HTML** tab. The sanitized document renders directly in a sandboxed panel after a short pause in typing. Switch between a fitted view and actual size, or choose **Open in window** to use a separate private window. The renderer accepts at most 256 KiB of input, with limits on element count, nesting and expanded output. It reconstructs approved tags and attributes from a parsed document. Inline styles, SVG shapes, disclosure controls, radio buttons, checkboxes, range inputs and select menus can provide interaction. Use CSS selectors such as `:checked` to switch views.

Scripts, event attributes, forms, external images, navigation links, browser resource hints and nested documents are excluded. Inline PNG, JPEG and WebP data URLs are supported. The inline view uses an empty iframe sandbox and a document policy that blocks external content. Only the native renderer's reconstructed HTML goes into `srcdoc`. The separate window additionally blocks external resources through WebView2, disables page JavaScript and allows only the initial host-created document to load. This mode cannot execute JavaScript applications.

## Capture and privacy

**Screenshot** and **Record** open the system target picker from the trusted workspace. Select the intended window or screen. Audio is disabled. The recording display shows elapsed time and a stop control. Recording ends at 60 seconds or when accumulated chunks reach 32 MiB. Windows can also stop sharing.

Review a screenshot, or play the recording and use **Keep frame** at up to four points. Draw on an image and undo individual strokes. **Attach image** or **Attach frames** adds one PNG to the current draft through the same attachment store as pasted images. Multiple frames are combined with timestamps. The 8 MiB attachment limit applies. Use **Save WebM** to download the original video locally. The full video is never submitted to Codex.

Unattached captures stay in renderer memory. **Discard**, closing the panel and switching threads stop the tracks and release the playback URL. A recording explicitly downloaded to disk remains there. A successful attachment follows the normal conversation retention policy.

## Integration

- Windows only. Use a current Evergreen WebView2 runtime supporting `ICoreWebView2_27`. Preview creation fails closed when required controls are unavailable or the configured profile is overridden.
- Rust uses Wry, Tao, webview2-com, windows and scraper. No extra frontend packages or application permissions are needed. Keep Tauri IPC scoped to the trusted `main` window. Never add a capability, application protocol, host object or message handler to the preview.
- The preview owns a standalone Wry WebView2 controller and a dedicated Windows event loop. Each opening gets a fresh InPrivate profile in a unique temporary directory. The controller's user data folder is verified before navigation. Cleanup retries after the controller closes. A crash or persistent Windows file lock can leave a temporary directory.
- The main window needs `img-src 'self' data: blob:` and `media-src 'self' blob:`. Keep `frame-src 'none'`. Forward `visual` to the Rust dispatcher and call `visual::shutdown()` when the main window is destroyed. Only the main window receives `zero:visual` events. The preview uses host-initiated script evaluation for picking and never receives a privileged bridge.
- Pass a fresh `html` object with the `source` of a prefilled reply and an async `attach` callback accepting a PNG data URL. A rejected attachment keeps the reviewed image available for retry.
- The native settings follow [Microsoft’s WebView2 security guidance](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/security).

## Verification

Run from the repository root with the workspace dependencies installed.

```powershell
cargo test --locked -p zero visual:: -- --include-ignored --test-threads=1
node src-tauri/src/visual/panel.test.mjs
bun run check
```

The opt-in native test opens hidden synthetic documents, checks isolation and the picker, resizes, closes, verifies profile removal and repeats. The panel test uses a temporary local file, Playwright Chromium and an animated canvas stream. Set `PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH` to an installed compatible Chromium executable if needed. It exercises cancellation, discard, ink pixels, failed attachment recovery, review, frame composition and track shutdown. Neither test selects a real screen or sends a Codex request.

For packaged validation, use an intentionally disposable test window. Verify Windows target selection, focus return, the actual saved WebM, and visible-idle process and memory measurements after closing the preview. Synthetic tests do not establish those results.

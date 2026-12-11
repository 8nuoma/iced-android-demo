//! Access the clipboard.

use crate::core::clipboard::Kind;
use std::sync::Arc;
use winit::window::{Window, WindowId};

/// A buffer for short-term storage and transfer within and between
/// applications.
pub struct Clipboard {
    state: State,
}

enum State {
    #[cfg(not(target_os = "android"))]
    Connected {
        clipboard: window_clipboard::Clipboard,
        // Held until drop to satisfy the safety invariants of
        // `window_clipboard::Clipboard`.
        //
        // Note that the field ordering is load-bearing.
        #[allow(dead_code)]
        window: Arc<Window>,
    },
    #[cfg(target_os = "android")]
    Android {
        // Kept so `window_id` can report which window owns this clipboard and
        // the runtime reuses it when another window opens.
        window: Arc<Window>,
    },
    Unavailable,
}

impl Clipboard {
    /// Creates a new [`Clipboard`] for the given window.
    pub fn connect(window: Arc<Window>) -> Clipboard {
        #[cfg(target_os = "android")]
        // The Android backend keeps its JNI handles in a process-wide bridge,
        // so there is nothing to connect per window; the window is retained
        // only so the runtime does not rebuild the clipboard for every window
        // that opens.
        let state = State::Android { window };

        #[cfg(not(target_os = "android"))]
        let state = {
            // SAFETY: The window handle will stay alive throughout the entire
            // lifetime of the `window_clipboard::Clipboard` because we hold
            // the `Arc<Window>` together with `State`, and enum variant fields
            // get dropped in declaration order.
            #[allow(unsafe_code)]
            let clipboard =
                unsafe { window_clipboard::Clipboard::connect(&window) };

            match clipboard {
                Ok(clipboard) => State::Connected { clipboard, window },
                Err(_) => State::Unavailable,
            }
        };

        Clipboard { state }
    }

    /// Creates a new [`Clipboard`] that isn't associated with a window.
    /// This clipboard will never contain a copied value.
    pub fn unconnected() -> Clipboard {
        Clipboard {
            state: State::Unavailable,
        }
    }

    /// Reads the current content of the [`Clipboard`] as text.
    ///
    /// Returns `None` when the clipboard offers no text: there is no clip, the
    /// clip holds no text, or access is denied. On Android a clip that holds an
    /// empty string is reported as `Some("")`, and both `Kind` values address
    /// the single system clipboard.
    pub fn read(&self, kind: Kind) -> Option<String> {
        match &self.state {
            #[cfg(not(target_os = "android"))]
            State::Connected { clipboard, .. } => match kind {
                Kind::Standard => clipboard.read().ok(),
                Kind::Primary => clipboard.read_primary().and_then(Result::ok),
            },
            #[cfg(target_os = "android")]
            // Android has a single system clipboard and no separate primary
            // selection like X11, so both kinds address that one buffer.
            State::Android { .. } => match kind {
                Kind::Standard | Kind::Primary => {
                    crate::android::clipboard::read()
                }
            },
            State::Unavailable => None,
        }
    }

    /// Writes the given text contents to the [`Clipboard`].
    ///
    /// Platform failures are logged here because the trait contract has no
    /// error channel; a caller cannot observe whether the write succeeded.
    pub fn write(&mut self, kind: Kind, contents: String) {
        match &mut self.state {
            #[cfg(not(target_os = "android"))]
            State::Connected { clipboard, .. } => {
                let result = match kind {
                    Kind::Standard => clipboard.write(contents),
                    Kind::Primary => {
                        clipboard.write_primary(contents).unwrap_or(Ok(()))
                    }
                };

                match result {
                    Ok(()) => {}
                    Err(error) => {
                        log::warn!("error writing to clipboard: {error}");
                    }
                }
            }
            #[cfg(target_os = "android")]
            State::Android { .. } => match kind {
                // See `read`: both kinds share the one system clipboard.
                Kind::Standard | Kind::Primary => {
                    if let Err(error) =
                        crate::android::clipboard::write(&contents)
                    {
                        log::warn!("error writing to clipboard: {error}");
                    }
                }
            },
            State::Unavailable => {}
        }
    }

    /// Returns the identifier of the window used to create the [`Clipboard`], if any.
    pub fn window_id(&self) -> Option<WindowId> {
        match &self.state {
            #[cfg(not(target_os = "android"))]
            State::Connected { window, .. } => Some(window.id()),
            #[cfg(target_os = "android")]
            State::Android { window } => Some(window.id()),
            State::Unavailable => None,
        }
    }
}

impl crate::core::Clipboard for Clipboard {
    fn read(&self, kind: Kind) -> Option<String> {
        self.read(kind)
    }

    fn write(&mut self, kind: Kind, contents: String) {
        self.write(kind, contents);
    }
}

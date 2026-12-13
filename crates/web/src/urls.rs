//! Bytes the page shows at an address of their own ([`object_url`]): a picture the program holds
//! (an icon of its data) put in a page as a short `blob:` address, made once per name, rather
//! than as a data URI of all its bytes in every element that shows it. A sheet naming the same
//! picture twenty times then carries twenty short addresses, not twenty copies of the picture: its
//! markup stays small to build, to compare with the last drawing and to patch in
//! (`ui::View`), and the browser decodes the picture once.
//!
//! In a browser the bytes are a `Blob`, its address made by `URL.createObjectURL` once, and kept
//! for the page's life (never revoked: a name stands for the same bytes as long as the program
//! runs). Anywhere else (headless clients, tools, tests) the address is the bytes' data URI, so a
//! page written out stands on its own and markup is the same from run to run.

use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    /// The addresses made, by name.
    static URLS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// The address of the bytes named `name` (of type `mime`, e.g. `image/svg+xml`): the one made the
/// first time it was asked for, else made now from what `bytes` gives (none: no address, and the
/// next ask tries again).
pub fn object_url<B: AsRef<[u8]>>(name: &str, mime: &str, bytes: impl FnOnce() -> Option<B>) -> Option<String> {
    if let Some(url) = URLS.with_borrow(|urls| urls.get(name).cloned()) {
        return Some(url);
    }
    let url = make(mime, bytes()?.as_ref());
    URLS.with_borrow_mut(|urls| urls.insert(name.to_owned(), url.clone()));
    Some(url)
}

/// A `blob:` address of `bytes`, kept for the page's life.
#[cfg(target_arch = "wasm32")]
fn make(mime: &str, bytes: &[u8]) -> String {
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options)
        .and_then(|blob| web_sys::Url::create_object_url_with_blob(&blob))
        // A page that can make no blob still shows the picture, as its bytes.
        .unwrap_or_else(|_| data_uri(mime, bytes))
}

/// The bytes' data URI: off the browser, the same markup every run.
#[cfg(not(target_arch = "wasm32"))]
fn make(mime: &str, bytes: &[u8]) -> String {
    data_uri(mime, bytes)
}

fn data_uri(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", crate::journal::base64(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_made_once_per_name_and_never_from_nothing() {
        let mut made = 0;
        let mut bytes = || {
            made += 1;
            Some(b"<svg/>".to_vec())
        };
        let first = object_url("tests/a.svg", "image/svg+xml", &mut bytes).expect("made");
        assert_eq!(first, "data:image/svg+xml;base64,PHN2Zy8+");
        assert_eq!(object_url("tests/a.svg", "image/svg+xml", &mut bytes), Some(first), "kept");
        assert_eq!(made, 1);
        assert_eq!(object_url("tests/none.svg", "image/svg+xml", || None::<&[u8]>), None);
        assert!(object_url("tests/none.svg", "image/svg+xml", || Some(b"x")).is_some(), "asked again");
    }
}

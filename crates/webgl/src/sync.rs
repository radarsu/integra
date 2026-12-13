//! Interior mutability that is as cheap as each target allows. wgpu's backend traits take `&self`
//! and, natively, require `Send + Sync`, so state behind them is a [`std::sync::Mutex`] there. In
//! the browser nothing is shared between threads (the traits ask for neither), so the same state
//! is a [`RefCell`](std::cell::RefCell): one flag check per access.
//!
//! Nothing calls into user code (callbacks, error handlers) while holding a [`Lock`]: on wasm
//! that would be a double borrow, natively a deadlock.

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Lock<T>(std::sync::Mutex<T>);

#[cfg(not(target_arch = "wasm32"))]
impl<T> Lock<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(std::sync::Mutex::new(value))
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, T> {
        // A panic while locked (a failed assertion in a test) leaves the state usable for
        // inspection; nothing here relies on unwinding to restore an invariant.
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) struct Lock<T>(std::cell::RefCell<T>);

#[cfg(target_arch = "wasm32")]
impl<T> Lock<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(std::cell::RefCell::new(value))
    }

    pub(crate) fn lock(&self) -> std::cell::RefMut<'_, T> {
        self.0.borrow_mut()
    }
}

impl<T: Default> Default for Lock<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T> std::fmt::Debug for Lock<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lock(..)")
    }
}

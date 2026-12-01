//! A simulation-owned value that can be published to a renderer by reference.
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

#[derive(Clone, Default, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Shared<T>(Arc<T>);

impl<T> Shared<T> {
    pub fn snapshot(&self) -> Arc<T> {
        self.0.clone()
    }
}

impl<T> Deref for Shared<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        // APP-TICK: a write while a reader holds the value clones it whole; with the frame log
        // on, that clone is timed as a named spot (the type's name). Measurement only.
        if Arc::strong_count(&self.0) > 1 && cow_meter_on() {
            crate::voxel_spot!(std::any::type_name::<T>(), {
                let _ = Arc::make_mut(&mut self.0);
            });
        }
        Arc::make_mut(&mut self.0)
    }
}

/// APP-TICK: whether a copy-on-write clone of a published value is timed
/// ([`crate::profile::spot`]): only with the frame log's switch (`CUBARIUM_FRAME_LOG`) set.
pub fn cow_meter_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CUBARIUM_FRAME_LOG").is_some())
}

impl<'a, T> IntoIterator for &'a Shared<Vec<T>> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: crate::memory::HeapBytes> crate::memory::HeapBytes for Shared<T> {
    fn heap_bytes(&self, r: &mut crate::memory::Report, path: &str) {
        self.0.heap_bytes(r, path);
    }
}

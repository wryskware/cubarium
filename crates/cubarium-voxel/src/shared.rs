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
        Arc::make_mut(&mut self.0)
    }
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

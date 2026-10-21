//! Read-only retained-heap accounting. Capacities exclude allocator metadata and
//! driver allocations; map payloads are lower bounds. RSS is reported separately.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, Hash};
use std::mem::size_of;

#[derive(Clone, Copy, Default, Debug)]
pub struct Usage {
    pub allocated: usize,
    pub used: usize,
}

#[derive(Default)]
pub struct Report {
    pub rows: BTreeMap<String, Usage>,
    /// The larger allocations' address ranges, `(row, start, bytes)`, for a resident-page
    /// reading (`/proc/self/pagemap`): addresses as numbers, never dereferenced.
    pub spans: Vec<(String, usize, usize)>,
    seen: BTreeSet<usize>,
}

/// Allocations smaller than this carry no span: the resident reading is for the big ones.
const SPAN_MIN_BYTES: usize = 1 << 20;

pub fn child(path: &str, field: &str) -> String {
    format!("{path}.{field}")
}

impl Report {
    pub fn record(&mut self, path: &str, allocated: usize, used: usize) {
        let row = self.rows.entry(path.to_owned()).or_default();
        row.allocated += allocated;
        row.used += used;
    }

    pub fn vec<T>(&mut self, path: &str, value: &Vec<T>) {
        self.record(
            path,
            value.capacity() * size_of::<T>(),
            value.len() * size_of::<T>(),
        );
        self.span(path, value.as_ptr(), value.capacity() * size_of::<T>());
    }

    /// Note `bytes` at `start` as row `path`'s allocation, when it is big enough to read for
    /// resident pages. The address is an identity only: it is never dereferenced.
    pub fn span<T: ?Sized>(&mut self, path: &str, start: *const T, bytes: usize) {
        self.span_at(path, start.cast::<()>() as usize, bytes);
    }

    /// [`Report::span`] with the address already a number.
    pub fn span_at(&mut self, path: &str, start: usize, bytes: usize) {
        if bytes >= SPAN_MIN_BYTES {
            self.spans.push((path.to_owned(), start, bytes));
        }
    }

    /// The address is an identity only: it is never dereferenced.
    pub fn shared<T: ?Sized>(&mut self, ptr: *const T) -> bool {
        self.seen.insert(ptr.cast::<()>() as usize)
    }

    pub fn total(&self) -> usize {
        self.rows.values().map(|r| r.allocated).sum()
    }
}

pub trait HeapBytes {
    const HAS_HEAP: bool = true;
    fn heap_bytes(&self, report: &mut Report, path: &str);
}

/// Explicit fields keep accounting reviewable alongside the allocation owner.
#[macro_export]
macro_rules! heap_struct {
    ($ty:ty {}) => {
        impl $crate::memory::HeapBytes for $ty {
            const HAS_HEAP: bool = false;
            fn heap_bytes(&self, _: &mut $crate::memory::Report, _: &str) {}
        }
    };
    ($ty:ty { $($field:tt),* $(,)? }) => {
        impl $crate::memory::HeapBytes for $ty {
            fn heap_bytes(&self, report: &mut $crate::memory::Report, path: &str) {
                let _ = (&report, &path);
                $($crate::memory::HeapBytes::heap_bytes(&self.$field, report,
                    &$crate::memory::child(path, stringify!($field)));)*
            }
        }
    };
}

macro_rules! plain {
    ($($ty:ty),*) => {$ (
        impl HeapBytes for $ty {
            const HAS_HEAP: bool = false;
            fn heap_bytes(&self, _: &mut Report, _: &str) {}
        }
    )*};
}
plain!(
    u8,
    u16,
    u32,
    u64,
    u128,
    usize,
    i8,
    i16,
    i32,
    i64,
    i128,
    isize,
    f32,
    f64,
    bool,
    char,
    (),
    std::sync::atomic::AtomicU64,
    std::sync::atomic::AtomicU32,
    std::sync::atomic::AtomicUsize,
    std::sync::atomic::AtomicBool
);

impl<T: HeapBytes> HeapBytes for Vec<T> {
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        r.vec(p, self);
        if T::HAS_HEAP {
            let q = child(p, "items");
            for v in self {
                v.heap_bytes(r, &q);
            }
        }
    }
}
impl<T: HeapBytes> HeapBytes for VecDeque<T> {
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        r.record(
            p,
            self.capacity() * size_of::<T>(),
            self.len() * size_of::<T>(),
        );
        if T::HAS_HEAP {
            for v in self {
                v.heap_bytes(r, &child(p, "items"));
            }
        }
    }
}
impl HeapBytes for String {
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        r.record(p, self.capacity(), self.len());
    }
}
impl<T: HeapBytes> HeapBytes for Option<T> {
    const HAS_HEAP: bool = T::HAS_HEAP;
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        if let Some(v) = self {
            v.heap_bytes(r, p);
        }
    }
}
impl<T: HeapBytes, const N: usize> HeapBytes for [T; N] {
    const HAS_HEAP: bool = T::HAS_HEAP;
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        if T::HAS_HEAP {
            for v in self {
                v.heap_bytes(r, p);
            }
        }
    }
}
impl<T: HeapBytes> HeapBytes for [T] {
    const HAS_HEAP: bool = T::HAS_HEAP;
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        if T::HAS_HEAP {
            for v in self {
                v.heap_bytes(r, p);
            }
        }
    }
}
impl<T: HeapBytes + ?Sized> HeapBytes for Box<T> {
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        r.record(
            p,
            std::mem::size_of_val(&**self),
            std::mem::size_of_val(&**self),
        );
        r.span(p, &**self as *const T, std::mem::size_of_val(&**self));
        (**self).heap_bytes(r, p);
    }
}
impl<T: HeapBytes + ?Sized> HeapBytes for std::sync::Arc<T> {
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        if r.shared(std::sync::Arc::as_ptr(self)) {
            let n = std::mem::size_of_val(&**self) + 2 * size_of::<usize>();
            r.record(p, n, n);
            (**self).heap_bytes(r, p);
        }
    }
}
impl<T: HeapBytes> HeapBytes for std::sync::OnceLock<T> {
    const HAS_HEAP: bool = T::HAS_HEAP;
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        if let Some(v) = self.get() {
            v.heap_bytes(r, p);
        }
    }
}
impl<T: HeapBytes> HeapBytes for std::sync::Mutex<T> {
    const HAS_HEAP: bool = T::HAS_HEAP;
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        self.lock()
            .unwrap_or_else(|e| e.into_inner())
            .heap_bytes(r, p);
    }
}
impl<T: HeapBytes> HeapBytes for std::cell::RefCell<T> {
    const HAS_HEAP: bool = T::HAS_HEAP;
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        self.borrow().heap_bytes(r, p);
    }
}
impl<K: HeapBytes + Eq + Hash, V: HeapBytes, S: BuildHasher> HeapBytes for HashMap<K, V, S> {
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        r.record(
            &child(p, "payload_lower_bound"),
            self.capacity() * size_of::<(K, V)>(),
            self.len() * size_of::<(K, V)>(),
        );
        if K::HAS_HEAP {
            for k in self.keys() {
                k.heap_bytes(r, &child(p, "keys"));
            }
        }
        if V::HAS_HEAP {
            for v in self.values() {
                v.heap_bytes(r, &child(p, "values"));
            }
        }
    }
}
impl<T: HeapBytes + Eq + Hash, S: BuildHasher> HeapBytes for HashSet<T, S> {
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        r.record(
            &child(p, "payload_lower_bound"),
            self.capacity() * size_of::<T>(),
            self.len() * size_of::<T>(),
        );
        if T::HAS_HEAP {
            for v in self {
                v.heap_bytes(r, &child(p, "items"));
            }
        }
    }
}
impl<K: HeapBytes + Ord, V: HeapBytes> HeapBytes for BTreeMap<K, V> {
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        r.record(
            &child(p, "payload_lower_bound"),
            self.len() * size_of::<(K, V)>(),
            self.len() * size_of::<(K, V)>(),
        );
        if K::HAS_HEAP {
            for k in self.keys() {
                k.heap_bytes(r, &child(p, "keys"));
            }
        }
        if V::HAS_HEAP {
            for v in self.values() {
                v.heap_bytes(r, &child(p, "values"));
            }
        }
    }
}
macro_rules! tuple {
    ($($t:ident:$i:tt),*) => {
        impl<$($t:HeapBytes),*> HeapBytes for ($($t,)*) {
            const HAS_HEAP:bool=false $(|| $t::HAS_HEAP)*;
            fn heap_bytes(&self,r:&mut Report,p:&str) {$(self.$i.heap_bytes(r,&child(p,stringify!($i)));)*}
        }
    };
}
tuple!(A:0,B:1);
tuple!(A:0,B:1,C:2);
tuple!(A:0,B:1,C:2,D:3);

/// Release capacity slack without changing elements or their order.
/// Returns bytes actually released (allocators may retain a larger capacity).
pub fn trim_vec<T>(value: &mut Vec<T>) -> usize {
    let before = value.capacity();
    value.shrink_to_fit();
    (before - value.capacity()) * size_of::<T>()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trimming_preserves_nested_values_and_order() {
        let mut values = Vec::with_capacity(64);
        values.extend([vec![3, 1], vec![4, 2]]);
        let expected = values.clone();
        let before = values.capacity() * size_of::<Vec<i32>>();
        let saved = trim_vec(&mut values);
        assert_eq!(values, expected);
        assert_eq!(saved, before - values.capacity() * size_of::<Vec<i32>>());
        assert_eq!(trim_vec(&mut values), 0);
    }
    #[test]
    fn capacity_nested_and_shared_are_distinct() {
        let mut v = Vec::with_capacity(17);
        v.push(3u32);
        let expected = v.capacity() * size_of::<u32>();
        let shared = std::sync::Arc::new(v);
        let pair = (shared.clone(), shared);
        let mut r = Report::default();
        pair.heap_bytes(&mut r, "test");
        assert_eq!(
            r.total(),
            expected + size_of::<Vec<u32>>() + 2 * size_of::<usize>()
        );
        assert_eq!(
            r.rows["test.0"].used,
            4 + size_of::<Vec<u32>>() + 2 * size_of::<usize>()
        );
    }
}

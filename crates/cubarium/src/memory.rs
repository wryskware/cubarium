//! Read-only CPU heap accounting helpers for presenter containers.
use cubarium_voxel::memory::Report;
use std::collections::{HashMap, HashSet, VecDeque};
use std::mem::size_of;

pub(crate) fn map<K, V, S>(r: &mut Report, path: &str, value: &HashMap<K, V, S>) {
    // Payload capacity is observable; allocator rounding and hash control bytes are
    // deliberately left in the RSS remainder rather than presented as exact bytes.
    r.record(
        path,
        value.capacity() * size_of::<(K, V)>(),
        value.len() * size_of::<(K, V)>(),
    );
}

pub(crate) fn set<T, S>(r: &mut Report, path: &str, value: &HashSet<T, S>) {
    r.record(
        path,
        value.capacity() * size_of::<T>(),
        value.len() * size_of::<T>(),
    );
}

pub(crate) fn deque<T>(r: &mut Report, path: &str, value: &VecDeque<T>) {
    r.record(
        path,
        value.capacity() * size_of::<T>(),
        value.len() * size_of::<T>(),
    );
}

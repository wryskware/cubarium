//! Read-only retained-heap accounting. Container payloads use their actual capacities;
//! hash/B-tree bookkeeping and opaque controller-owned buffers remain in the RSS remainder.
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::mem::{size_of, size_of_val};

use cubarium_voxel::memory::{HeapBytes, Report, child};

pub(crate) fn map<K, V, S: BuildHasher>(r: &mut Report, p: &str, map: &HashMap<K, V, S>) {
    r.record(
        &child(p, "payload_lower_bound"),
        map.capacity() * size_of::<(K, V)>(),
        map.len() * size_of::<(K, V)>(),
    );
}

pub(crate) fn controller(r: &mut Report, p: &str, value: &dyn crate::Controller) {
    let n = size_of_val(value);
    r.record(&child(p, "object_lower_bound"), n, n);
}

// `vectors` and `maps` are shallow: their element/value types have no owned
// allocations. A container with nested allocations belongs in `fields` instead.
macro_rules! owner {
    ($ty:ty { vectors [$($v:ident),* $(,)?] maps [$($m:ident),* $(,)?] fields [$($f:tt),* $(,)?] }) => {
        impl cubarium_voxel::memory::HeapBytes for $ty {
            fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
                use cubarium_voxel::memory::child;
                $(r.vec(&child(p, stringify!($v)), &self.$v);)*
                $(crate::memory::map(r, &child(p, stringify!($m)), &self.$m);)*
                $(self.$f.heap_bytes(r, &child(p, stringify!($f)));)*
            }
        }
    };
}
pub(crate) use owner;

impl HeapBytes for crate::Fauna {
    fn heap_bytes(&self, r: &mut Report, p: &str) {
        crate::ecs::heap_bytes(self.ecs(), r, p);
    }
}

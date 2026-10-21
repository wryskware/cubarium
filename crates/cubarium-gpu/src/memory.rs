//! Observable retained CPU containers. Driver-owned storage is deliberately excluded.
use std::mem::size_of;

pub type Visitor<'a> = dyn FnMut(&str, usize, usize) + 'a;

pub(crate) fn vec<T>(visit: &mut Visitor<'_>, path: &str, value: &Vec<T>) {
    visit(
        path,
        value.capacity() * size_of::<T>(),
        value.len() * size_of::<T>(),
    );
}

pub(crate) fn deque<T>(visit: &mut Visitor<'_>, path: &str, value: &std::collections::VecDeque<T>) {
    visit(
        path,
        value.capacity() * size_of::<T>(),
        value.len() * size_of::<T>(),
    );
}

pub(crate) fn map<K, V, S>(
    visit: &mut Visitor<'_>,
    path: &str,
    value: &std::collections::HashMap<K, V, S>,
) {
    visit(
        path,
        value.capacity() * size_of::<(K, V)>(),
        value.len() * size_of::<(K, V)>(),
    );
}

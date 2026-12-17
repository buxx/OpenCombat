//! Values computed only when they are needed.
use std::{cell::OnceCell, collections::HashMap, fmt::Debug, hash::Hash, rc::Rc};

/// Values computed (once) the first time they are asked: they are expensive and most decisions
/// don't need them
#[derive(Clone)]
pub struct Lazy<'a, K, V> {
    values: HashMap<K, OnceCell<V>>,
    compute: Option<Rc<dyn Fn(K) -> V + 'a>>,
}

impl<'a, K: Eq + Hash + Copy, V> Lazy<'a, K, V> {
    /// Values of given `keys`, computed with `compute`
    pub fn new(keys: impl IntoIterator<Item = K>, compute: impl Fn(K) -> V + 'a) -> Self {
        Self {
            values: keys.into_iter().map(|k| (k, OnceCell::new())).collect(),
            compute: Some(Rc::new(compute)),
        }
    }

    /// Value of `key` (computed at first call), None if it is not a known key
    pub fn get(&self, key: K) -> Option<&V> {
        let compute = self.compute.as_ref()?;
        Some(self.values.get(&key)?.get_or_init(|| compute(key)))
    }
}

impl<K, V> Default for Lazy<'_, K, V> {
    fn default() -> Self {
        Self {
            values: HashMap::new(),
            compute: None,
        }
    }
}

impl<K: Debug, V: Debug> Debug for Lazy<'_, K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lazy")
            .field("values", &self.values)
            .finish_non_exhaustive()
    }
}

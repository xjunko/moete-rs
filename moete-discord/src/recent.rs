use std::collections::BTreeMap;

const LIMIT: usize = 5000;

/// remembers things by message id, drops the oldest ones once it's full
pub struct Recent<V>(BTreeMap<u64, V>);

impl<V> Default for Recent<V> {
    fn default() -> Self { Self(BTreeMap::new()) }
}

impl<V> Recent<V> {
    pub fn get(&self, id: u64) -> Option<&V> { self.0.get(&id) }

    pub fn insert(&mut self, id: u64, value: V) {
        self.0.insert(id, value);
        while self.0.len() > LIMIT {
            self.0.pop_first();
        }
    }
}

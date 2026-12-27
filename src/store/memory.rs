use std::{
    collections::BTreeMap,
    fmt,
    sync::{Mutex, MutexGuard, PoisonError},
};

use async_trait::async_trait;

use super::{AuthenticationStateStore, StoreError};

/// A store that keeps its entries in memory, for tests.
///
/// It does not persist anything: the entries are lost when the value is
/// dropped or the process ends. They are not encrypted.
#[derive(Default)]
pub struct InMemoryStateStore {
    entries: Mutex<BTreeMap<String, String>>,
}

impl InMemoryStateStore {
    /// Creates an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    fn entries(&self) -> MutexGuard<'_, BTreeMap<String, String>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Prints the number of entries, never a key or a value.
impl fmt::Debug for InMemoryStateStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InMemoryStateStore")
            .field("entries", &self.entries().len())
            .finish()
    }
}

#[async_trait]
impl AuthenticationStateStore for InMemoryStateStore {
    async fn load(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self.entries().get(key).cloned())
    }

    async fn save(&self, key: &str, serialized_state: &str) -> Result<(), StoreError> {
        self.entries()
            .insert(key.to_owned(), serialized_state.to_owned());
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        self.entries().remove(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn debug_output_contains_neither_keys_nor_values() {
        let store = InMemoryStateStore::new();
        store.save("secret-key", "secret-value").await.unwrap();
        assert_eq!(format!("{store:?}"), "InMemoryStateStore { entries: 1 }");
    }
}

use std::{future::poll_fn, task::Poll};

use super::{AuthenticationStateStore, StoreError};

/// The size of the value for the large-value check, above the limit of
/// some OS credential stores.
const LARGE_VALUE_BYTES: usize = 16 * 1024;

/// A failed check of [`check_state_store_conformance`].
///
/// `check` describes the expected behavior. The checks use only made-up
/// values, and the error contains neither a value nor a key.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum StoreConformanceError {
    /// The store returned a result that the contract does not allow.
    #[error("store conformance check failed: {check}")]
    UnexpectedResult {
        /// The behavior that the store did not show.
        check: &'static str,
    },
    /// The store returned an error where the contract requires success.
    #[error("store conformance check failed: {check}: {error}")]
    StoreFailed {
        /// The behavior that the store did not show.
        check: &'static str,
        /// The error that the store returned.
        error: StoreError,
    },
}

/// Checks a store against the [`AuthenticationStateStore`] contract.
///
/// Intended for the tests of store authors. The checks write made-up values
/// to two keys that start with `key_prefix`, and delete both entries at the
/// end, also after a failed check. Use a prefix that no real entry uses.
///
/// The check for an abandoned save reads once, directly after the delete, so
/// it cannot detect a write that lands later. Test that order separately,
/// with a test of your backend that controls when the pending write
/// completes.
///
/// The checks cannot show that a store persists its entries, protects them,
/// or keeps values out of logs. Test persistence by loading an entry from a
/// new store instance, and review the rest.
pub async fn check_state_store_conformance(
    store: &dyn AuthenticationStateStore,
    key_prefix: &str,
) -> Result<(), StoreConformanceError> {
    let first = format!("{key_prefix}.conformance-1");
    let second = format!("{key_prefix}.conformance-2");
    let mut result = run_checks(store, &first, &second).await;
    // Delete both entries in any case, and report the first failure. The
    // entries should be gone after a successful run, but an abandoned save
    // that lands late can write one back.
    let check = "the test entries are deleted at the end";
    for key in [&first, &second] {
        let deleted = store.delete(key).await.map_err(failed(check));
        result = result.and(deleted);
    }
    result
}

async fn run_checks(
    store: &dyn AuthenticationStateStore,
    first: &str,
    second: &str,
) -> Result<(), StoreConformanceError> {
    // Entries may remain from an interrupted earlier run, so this also
    // checks that deleting a missing entry succeeds.
    let check = "deleting a missing entry succeeds";
    for key in [first, second] {
        store.delete(key).await.map_err(failed(check))?;
        store.delete(key).await.map_err(failed(check))?;
    }
    expect(store, first, None, "a missing entry loads as no value").await?;

    let check = "a saved value loads unchanged";
    let value = "{\"text\": \"\\\"quoted\\\" \\\\ \u{3042} \u{1f511}\"}\r\n\t ";
    store.save(first, value).await.map_err(failed(check))?;
    expect(store, first, Some(value), check).await?;

    let check = "saving again replaces the whole value";
    store.save(first, "short").await.map_err(failed(check))?;
    expect(store, first, Some("short"), check).await?;

    let check = "entries with different keys are independent";
    expect(store, second, None, check).await?;
    let (saved_first, saved_second) =
        tokio::join!(store.save(first, "one"), store.save(second, "two"));
    saved_first.map_err(failed(check))?;
    saved_second.map_err(failed(check))?;
    expect(store, first, Some("one"), check).await?;
    expect(store, second, Some("two"), check).await?;

    let check = "a large value is saved, or rejected as too large without changing the entry";
    let large = "x".repeat(LARGE_VALUE_BYTES);
    let expected = match store.save(first, &large).await {
        Ok(()) => large.as_str(),
        Err(StoreError::ValueTooLarge) => "one",
        Err(error) => return Err(failed(check)(error)),
    };
    expect(store, first, Some(expected), check).await?;

    let check = "deleting removes only the entry for the key";
    store.delete(first).await.map_err(failed(check))?;
    expect(store, first, None, check).await?;
    expect(store, second, Some("two"), check).await?;

    let check = "a delete takes effect after a save that the caller abandoned";
    let mut save = store.save(second, "abandoned");
    let finished = poll_fn(|context| {
        Poll::Ready(match save.as_mut().poll(context) {
            Poll::Ready(result) => Some(result),
            Poll::Pending => None,
        })
    })
    .await;
    drop(save);
    finished.unwrap_or(Ok(())).map_err(failed(check))?;
    store.delete(second).await.map_err(failed(check))?;
    expect(store, second, None, check).await
}

fn failed(check: &'static str) -> impl Fn(StoreError) -> StoreConformanceError {
    move |error| StoreConformanceError::StoreFailed { check, error }
}

async fn expect(
    store: &dyn AuthenticationStateStore,
    key: &str,
    expected: Option<&str>,
    check: &'static str,
) -> Result<(), StoreConformanceError> {
    let loaded = store.load(key).await.map_err(failed(check))?;
    if loaded.as_deref() == expected {
        Ok(())
    } else {
        Err(StoreConformanceError::UnexpectedResult { check })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };

    use async_trait::async_trait;

    use super::*;
    use crate::store::InMemoryStateStore;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Fault {
        None,
        RejectsLargeValues,
        MissingEntryIsAnError,
        DeletingMissingEntryFails,
        TrimsValues,
        KeepsTheFirstValue,
        IgnoresTheKey,
        DeletesEverything,
        TruncatesLargeValues,
        LosesTheEntryWhenRejecting,
        IgnoresDelete,
        AbandonedSaveLandsAfterDelete,
        /// Fails only the delete call with this number, counted from 1.
        FailsDeleteCall(usize),
    }

    /// An in-memory store that breaks one rule of the contract.
    struct FaultyStore {
        fault: Fault,
        inner: InMemoryStateStore,
        pending: Mutex<Vec<(String, String)>>,
        delete_calls: AtomicUsize,
    }

    impl FaultyStore {
        fn new(fault: Fault) -> Self {
            Self {
                fault,
                inner: InMemoryStateStore::new(),
                pending: Mutex::new(Vec::new()),
                delete_calls: AtomicUsize::new(0),
            }
        }

        fn key<'a>(&self, key: &'a str) -> &'a str {
            if self.fault == Fault::IgnoresTheKey {
                "same"
            } else {
                key
            }
        }

        async fn write_pending(&self) {
            let pending = std::mem::take(&mut *self.pending.lock().unwrap());
            for (key, value) in pending {
                self.inner.save(&key, &value).await.unwrap();
            }
        }
    }

    #[async_trait]
    impl AuthenticationStateStore for FaultyStore {
        async fn load(&self, key: &str) -> Result<Option<String>, StoreError> {
            let value = self.inner.load(self.key(key)).await?;
            if value.is_none() && self.fault == Fault::MissingEntryIsAnError {
                return Err(StoreError::Other);
            }
            Ok(value)
        }

        async fn save(&self, key: &str, value: &str) -> Result<(), StoreError> {
            let key = self.key(key);
            let large = value.len() > 1024;
            match self.fault {
                Fault::RejectsLargeValues if large => Err(StoreError::ValueTooLarge),
                Fault::LosesTheEntryWhenRejecting if large => {
                    self.inner.delete(key).await?;
                    Err(StoreError::ValueTooLarge)
                }
                Fault::TruncatesLargeValues if large => self.inner.save(key, &value[..1024]).await,
                Fault::TrimsValues => self.inner.save(key, value.trim()).await,
                Fault::KeepsTheFirstValue if self.inner.load(key).await?.is_some() => Ok(()),
                Fault::AbandonedSaveLandsAfterDelete => {
                    let entry = (key.to_owned(), value.to_owned());
                    self.pending.lock().unwrap().push(entry);
                    tokio::task::yield_now().await;
                    self.write_pending().await;
                    Ok(())
                }
                _ => self.inner.save(key, value).await,
            }
        }

        async fn delete(&self, key: &str) -> Result<(), StoreError> {
            let key = self.key(key);
            let call = self.delete_calls.fetch_add(1, Ordering::Relaxed) + 1;
            match self.fault {
                Fault::FailsDeleteCall(number) if number == call => {
                    return Err(StoreError::Unavailable)
                }
                Fault::DeletingMissingEntryFails if self.inner.load(key).await?.is_none() => {
                    return Err(StoreError::Other)
                }
                Fault::IgnoresDelete => return Ok(()),
                Fault::DeletesEverything => {
                    for key in ["test.conformance-1", "test.conformance-2"] {
                        self.inner.delete(key).await?;
                    }
                }
                _ => self.inner.delete(key).await?,
            }
            self.write_pending().await;
            Ok(())
        }
    }

    #[tokio::test]
    async fn conforming_stores_pass_and_keep_no_test_entries() {
        for fault in [Fault::None, Fault::RejectsLargeValues] {
            let store = FaultyStore::new(fault);
            store.save("test", "real entry").await.unwrap();
            // The second run shows that the first one cleaned up.
            for _ in 0..2 {
                assert_eq!(check_state_store_conformance(&store, "test").await, Ok(()));
            }
            assert_eq!(
                store.load("test").await.unwrap().as_deref(),
                Some("real entry")
            );
            assert_eq!(
                format!("{:?}", store.inner),
                "InMemoryStateStore { entries: 1 }"
            );
        }
    }

    #[tokio::test]
    async fn a_failed_final_delete_is_reported_after_both_are_attempted() {
        let store = FaultyStore::new(Fault::None);
        assert_eq!(check_state_store_conformance(&store, "test").await, Ok(()));
        let calls = store.delete_calls.load(Ordering::Relaxed);

        for number in [calls - 1, calls] {
            let store = FaultyStore::new(Fault::FailsDeleteCall(number));
            assert_eq!(
                check_state_store_conformance(&store, "test").await,
                Err(StoreConformanceError::StoreFailed {
                    check: "the test entries are deleted at the end",
                    error: StoreError::Unavailable,
                })
            );
            assert_eq!(store.delete_calls.load(Ordering::Relaxed), calls);
        }
    }

    #[tokio::test]
    async fn the_in_memory_store_conforms() {
        let store = InMemoryStateStore::new();
        assert_eq!(check_state_store_conformance(&store, "test").await, Ok(()));
    }

    #[tokio::test]
    async fn each_contract_violation_is_reported() {
        let missing_delete = "deleting a missing entry succeeds";
        let missing_load = "a missing entry loads as no value";
        let unchanged = "a saved value loads unchanged";
        let replaces = "saving again replaces the whole value";
        let independent = "entries with different keys are independent";
        let large = "a large value is saved, or rejected as too large without changing the entry";
        let deletes = "deleting removes only the entry for the key";
        let abandoned = "a delete takes effect after a save that the caller abandoned";
        for (fault, check, error) in [
            (
                Fault::DeletingMissingEntryFails,
                missing_delete,
                Some(StoreError::Other),
            ),
            (
                Fault::MissingEntryIsAnError,
                missing_load,
                Some(StoreError::Other),
            ),
            (Fault::TrimsValues, unchanged, None),
            (Fault::KeepsTheFirstValue, replaces, None),
            (Fault::IgnoresTheKey, independent, None),
            (Fault::TruncatesLargeValues, large, None),
            (Fault::LosesTheEntryWhenRejecting, large, None),
            (Fault::DeletesEverything, deletes, None),
            (Fault::IgnoresDelete, deletes, None),
            (Fault::AbandonedSaveLandsAfterDelete, abandoned, None),
        ] {
            let store = FaultyStore::new(fault);
            let expected = match error {
                Some(error) => StoreConformanceError::StoreFailed { check, error },
                None => StoreConformanceError::UnexpectedResult { check },
            };
            assert_eq!(
                check_state_store_conformance(&store, "test").await,
                Err(expected),
                "{fault:?}"
            );
        }
    }
}

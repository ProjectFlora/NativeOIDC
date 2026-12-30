//! Ordering tests for the prototype's blocking-pool ordering, for the
//! evaluation in Issue #493.
//!
//! These tests live inside the crate so that they exercise the production
//! [`run_ordered`] helper: the gated inner store below runs every operation
//! through it, with the same owned-guard blocking pattern
//! `KeyringStateStore` uses. A regression in the helper — the ordering guard
//! released before the work finishes, or the ordering removed — fails these
//! tests; a test carrying its own copy of the ordering could not catch it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use native_oidc::{AuthenticationStateStore, StoreError};

use crate::run_ordered;
use crate::split::SplitStateStore;

/// The gate state of [`GatedBlockingInner`]: `Pending` until the gated save's
/// blocking task starts, `Entered` when it waits for the release, `Released`
/// when the test lets it finish. Saves after the release pass through.
#[derive(PartialEq)]
enum GateState {
    Pending,
    Entered,
    Released,
}

/// How long the gated blocking task waits for the release before proceeding
/// anyway. The bound exists so that a test which fails before releasing still
/// lets the task finish and the runtime tear down.
const GATE_TIMEOUT: Duration = Duration::from_secs(15);

/// How long the follow-up test gives the delete to finish after the gate is
/// released. The delete walks the committed generation entry by entry, and the
/// noop waker the test polls with cannot wake a task, so the test re-polls on
/// a short interval; the window only bounds a delete that hangs, so the test
/// fails instead of blocking forever. On the correct path the delete finishes
/// in well under a second.
const FOLLOWUP_FINISH_WINDOW: Duration = Duration::from_secs(5);

/// An inner store that holds one write at metadata publication until the test
/// releases it.
///
/// Every operation runs through the production [`run_ordered`] helper: an
/// operation keeps its place until its work finishes even when the caller
/// drops its future, and a later operation waits behind it. The gated save's
/// work waits for the release inside the blocking task, so the gate sits
/// under the actual ordering path.
struct GatedBlockingInner {
    entries: Arc<Mutex<HashMap<String, String>>>,
    /// The key whose second save is gated (the split store's meta entry).
    gated_key: String,
    /// How many saves of the gated key arrived.
    gated_count: AtomicUsize,
    gate: Arc<Mutex<GateState>>,
    released: Arc<Condvar>,
    /// The production ordering mutex, as `KeyringStateStore` holds it.
    lock: Arc<tokio::sync::Mutex<()>>,
}

impl GatedBlockingInner {
    fn new(gated_key: &str) -> Self {
        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
            gated_key: gated_key.to_owned(),
            gated_count: AtomicUsize::new(0),
            gate: Arc::new(Mutex::new(GateState::Pending)),
            released: Arc::new(Condvar::new()),
            lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// Whether the gated save's blocking task has started and waits for the
    /// release.
    fn has_entered(&self) -> bool {
        *self.gate.lock().expect("the gate locks") != GateState::Pending
    }

    /// The current value of an entry, for the test's polling.
    fn value(&self, key: &str) -> Option<String> {
        self.entries
            .lock()
            .expect("the entries lock")
            .get(key)
            .cloned()
    }

    /// Lets the gated blocking task finish its write.
    fn release(&self) {
        let mut gate = self.gate.lock().expect("the gate locks");
        *gate = GateState::Released;
        self.released.notify_all();
    }
}

#[async_trait]
impl AuthenticationStateStore for GatedBlockingInner {
    async fn load(&self, key: &str) -> Result<Option<String>, StoreError> {
        let entries = Arc::clone(&self.entries);
        let key = key.to_owned();
        run_ordered(&self.lock, move || {
            Ok(entries.lock().expect("the entries lock").get(&key).cloned())
        })
        .await
    }

    async fn save(&self, key: &str, value: &str) -> Result<(), StoreError> {
        let gated = key == self.gated_key;
        // Only the second save of the gated key blocks, so the first save can
        // complete normally before the test abandons the second one.
        let block = gated && self.gated_count.fetch_add(1, Ordering::SeqCst) == 1;
        let entries = Arc::clone(&self.entries);
        let value = value.to_owned();
        let key = key.to_owned();
        let gate = if block {
            Some((Arc::clone(&self.gate), Arc::clone(&self.released)))
        } else {
            None
        };
        // Like the prototype adapter: the work runs on a blocking task through
        // the production ordering helper, so dropping the caller cannot stop
        // the task once it is queued, and a later operation waits behind it.
        run_ordered(&self.lock, move || {
            if let Some((gate, released)) = gate {
                let mut state = gate.lock().expect("the gate locks");
                *state = GateState::Entered;
                let deadline = Instant::now() + GATE_TIMEOUT;
                while *state != GateState::Released && Instant::now() < deadline {
                    state = released
                        .wait_timeout(state, Duration::from_millis(50))
                        .expect("the gate wait")
                        .0;
                }
            }
            entries.lock().expect("the entries lock").insert(key, value);
            Ok(())
        })
        .await
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        let entries = Arc::clone(&self.entries);
        let key = key.to_owned();
        run_ordered(&self.lock, move || {
            entries.lock().expect("the entries lock").remove(&key);
            Ok(())
        })
        .await
    }
}

/// Polls `pred` until it holds, failing the test after 10 seconds.
async fn wait_for(what: &str, mut pred: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !pred() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The commit boundary of an abandoned save: once the split store's meta
/// write is submitted to the inner store's blocking pool, dropping the caller
/// does not stop it — `spawn_blocking` runs the task even when the caller was
/// cancelled, so the new generation commits, a later load reads it, and a
/// delete still removes it. The contract allows this ("operations take effect
/// in the order they started"). A save that ends before its meta write is
/// submitted never commits either: the meta entry keeps naming the previous
/// generation. The conformance suite covers that failure path — the
/// first-chunk test fails a chunked save with `StoreError::Unavailable`
/// before the meta write, after which the previous value stays readable —
/// but no test exercises the abandoned variant of the same path.
#[tokio::test]
async fn an_abandoned_save_commits_when_its_meta_write_started() {
    // The split store writes its meta entry as "state#meta".
    let inner = Arc::new(GatedBlockingInner::new("state#meta"));
    let inner_dyn: Arc<dyn AuthenticationStateStore> = inner.clone();
    let store = Arc::new(SplitStateStore::new(inner_dyn, 64).expect("the split store constructs"));

    store
        .save("state", "first")
        .await
        .expect("the first save succeeds");
    assert_eq!(
        store.load("state").await.expect("load").as_deref(),
        Some("first")
    );
    let first_meta = inner
        .value("state#meta")
        .expect("the first save wrote the meta entry");

    // Start the replacement and abandon the caller once the meta write has
    // entered the blocking task, gated and holding the ordering mutex.
    let big = "x".repeat(5000);
    let big_for_caller = big.clone();
    let store_for_caller = Arc::clone(&store);
    let caller = tokio::spawn(async move {
        let _ = store_for_caller.save("state", &big_for_caller).await;
    });
    wait_for("the gated meta write to start", || inner.has_entered()).await;
    caller.abort();
    let join = caller
        .await
        .expect_err("the aborted caller must not complete");
    assert!(join.is_cancelled(), "the caller must be cancelled");

    // The abandoned write completes anyway and commits its generation: the
    // meta entry moves to the abandoned save's tag.
    inner.release();
    wait_for("the abandoned meta write to land", || {
        inner.value("state#meta").as_deref() != Some(first_meta.as_str())
    })
    .await;
    // The caller is gone, so the split store's lock is free: a later load
    // reads the committed generation, and a delete still removes it.
    assert_eq!(
        store.load("state").await.expect("load").as_deref(),
        Some(big.as_str())
    );
    store.delete("state").await.expect("delete");
    assert_eq!(store.load("state").await.expect("load"), None);
}

/// A follow-up issued while an abandoned save's meta write is gated is
/// ordered behind it: the gated task holds the production ordering mutex, so
/// the follow-up's operations wait for the write to finish before they take
/// effect. The test polls the delete future directly and observes it park at
/// the gate, then releases the gate and drives the same future to completion:
/// the delete reads the committed generation and removes it — the entry does
/// not resurrect. Without the ordering, the delete could run against the
/// previous generation while the gated write is still in flight, and the
/// committed generation would survive the delete.
#[tokio::test]
async fn a_followup_started_during_a_gated_meta_write_is_ordered_behind_it() {
    let inner = Arc::new(GatedBlockingInner::new("state#meta"));
    let inner_dyn: Arc<dyn AuthenticationStateStore> = inner.clone();
    let store = Arc::new(SplitStateStore::new(inner_dyn, 64).expect("the split store constructs"));

    store
        .save("state", "first")
        .await
        .expect("the first save succeeds");

    // Start the replacement and abandon the caller once its meta write is
    // gated inside the blocking task, holding the ordering mutex.
    let store_for_caller = Arc::clone(&store);
    let caller = tokio::spawn(async move {
        let _ = store_for_caller.save("state", &"x".repeat(5000)).await;
    });
    wait_for("the gated meta write to start", || inner.has_entered()).await;
    caller.abort();
    let join = caller
        .await
        .expect_err("the aborted caller must not complete");
    assert!(join.is_cancelled(), "the caller must be cancelled");

    // Start a delete while the write is still gated and poll the delete
    // future directly, instead of spawning a task for it: the first poll must
    // return `Pending`, which establishes that the delete reached the gate.
    // The split store's own lock is free once the caller was cancelled, and
    // the probe below shows the ordering mutex is held, so the only await
    // point the delete future can park at is the ordering mutex. A delete
    // that completed instead was never ordered behind the write.
    let mut followup = store.delete("state");
    let mut cx = Context::from_waker(Waker::noop());
    assert!(
        matches!(followup.as_mut().poll(&mut cx), Poll::Pending),
        "the follow-up delete must wait at the gate, not complete before the release"
    );

    // The gated write holds the ordering mutex across the gate: an early
    // guard release or a removed mutex would let this probe take it.
    assert!(
        inner.lock.try_lock().is_err(),
        "the gated write must hold the ordering mutex while it is gated"
    );

    // Release the gate: the abandoned write commits its generation, then the
    // follow-up's delete proceeds against the committed generation. The noop
    // waker cannot wake a task, so the test re-polls the same future until it
    // completes, within the finish window.
    inner.release();
    let deadline = tokio::time::Instant::now() + FOLLOWUP_FINISH_WINDOW;
    let result = loop {
        match followup.as_mut().poll(&mut cx) {
            Poll::Ready(result) => break result,
            Poll::Pending => {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "the follow-up delete did not finish after the gate was released"
                );
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
    };
    result.expect("the follow-up delete succeeds");

    // The delete removed the committed generation: the entry is gone and
    // does not resurrect.
    assert_eq!(store.load("state").await.expect("load"), None);
}

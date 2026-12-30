use crate::arena::{ArenaFull, arena_for, read_lock, write_lock};
use bytemuck::Pod;
use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

type Subscriber<T> = Arc<dyn Fn(T) + Send + Sync + 'static>;

struct SignalCell<T> {
    value: Arc<T>,
    subscribers: HashMap<u64, Subscriber<T>>,
    next_subscriber_id: Option<u64>,
}

impl<T> SignalCell<T> {
    fn new(value: T) -> Self {
        Self {
            value: Arc::new(value),
            subscribers: HashMap::new(),
            next_subscriber_id: Some(1),
        }
    }
}

/// A copyable, generational handle to application state.
///
/// A dead handle is inert: reads return `None`, and writes return `false`.
/// Use [`Signal::new_owned`] when a containing view or component should own
/// the signal's lifetime. Dropping its lease invalidates every copied handle.
pub struct Signal<T> {
    slot: u32,
    generation: u32,
    marker: PhantomData<fn() -> T>,
}

impl<T> Copy for Signal<T> {}

impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> PartialEq for Signal<T> {
    fn eq(&self, other: &Self) -> bool {
        self.slot == other.slot && self.generation == other.generation
    }
}

impl<T> Eq for Signal<T> {}

impl<T> std::hash::Hash for Signal<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.slot.hash(state);
        self.generation.hash(state);
    }
}

impl<T> fmt::Debug for Signal<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Signal")
            .field("slot", &self.slot)
            .field("generation", &self.generation)
            .finish()
    }
}

impl<T> Signal<T>
where
    T: Send + Sync + 'static,
{
    /// Allocate a signal. The returned handle must eventually be invalidated.
    pub fn new(value: T) -> Self {
        Self::try_new(value).expect("signal arena capacity exhausted")
    }

    /// Fallible version of [`Signal::new`].
    pub fn try_new(value: T) -> Result<Self, ArenaFull> {
        let arena = arena_for::<SignalCell<T>>();
        let (slot, generation) = write_lock(&arena).insert(SignalCell::new(value))?;
        Ok(Self {
            slot,
            generation,
            marker: PhantomData,
        })
    }

    /// Allocate a signal and return a lease that invalidates it on drop.
    /// Keep the lease in the owning component; pass the copyable `Signal`
    /// value to child widgets and callbacks.
    pub fn new_owned(value: T) -> (Self, SignalLease<T>) {
        let signal = Self::new(value);
        (signal, SignalLease { signal })
    }

    /// Invalidate the slot. All copied handles become safely inert.
    pub fn invalidate(self) -> bool {
        let arena = arena_for::<SignalCell<T>>();
        let removed = {
            let mut guard = write_lock(&arena);
            guard.remove(self.slot, self.generation)
        };
        removed.is_some()
    }

    pub fn is_alive(self) -> bool {
        let arena = arena_for::<SignalCell<T>>();
        read_lock(&arena).contains(self.slot, self.generation)
    }

    fn remove_subscriber(self, subscriber_id: u64) {
        let arena = arena_for::<SignalCell<T>>();
        let removed = {
            let mut guard = write_lock(&arena);
            guard
                .get_mut(self.slot, self.generation)
                .and_then(|cell| cell.subscribers.remove(&subscriber_id))
        };
        drop(removed);
    }
}

impl<T> Signal<T>
where
    T: Clone + Send + Sync + 'static,
{
    /// Read a snapshot of the current value. Returns `None` after invalidation.
    pub fn try_get(self) -> Option<T> {
        let arena = arena_for::<SignalCell<T>>();
        let value = {
            let guard = read_lock(&arena);
            guard
                .get(self.slot, self.generation)
                .map(|cell| Arc::clone(&cell.value))?
        };
        Some((*value).clone())
    }

    /// Replace the value and notify subscribers after releasing the arena lock.
    /// Returns `false` instead of panicking when the handle is no longer alive.
    pub fn try_set(self, value: T) -> bool {
        let arena = arena_for::<SignalCell<T>>();
        let (old_value, snapshot, subscribers) = {
            let mut guard = write_lock(&arena);
            let Some(cell) = guard.get_mut(self.slot, self.generation) else {
                return false;
            };
            let new_value = Arc::new(value);
            let old_value = std::mem::replace(&mut cell.value, Arc::clone(&new_value));
            (
                old_value,
                new_value,
                cell.subscribers.values().cloned().collect::<Vec<_>>(),
            )
        };

        // User destructors, Clone implementations, and callbacks must never
        // run under the arena lock (they may re-enter this signal).
        drop(old_value);
        for subscriber in subscribers {
            subscriber((*snapshot).clone());
        }
        true
    }

    /// Callback-safe setter. Its return value is `false` if unmount has already
    /// invalidated the signal; it never panics for that lifecycle race.
    pub fn set_if_alive(self, value: T) -> bool {
        self.try_set(value)
    }

    /// Subscribe a leaf renderer or another state observer. The callback is
    /// invoked synchronously on the thread that calls `try_set`, but never
    /// while the arena lock is held. Dropping the returned token unsubscribes.
    pub fn subscribe(
        self,
        callback: impl Fn(T) + Send + Sync + 'static,
    ) -> Option<SignalSubscription<T>> {
        let arena = arena_for::<SignalCell<T>>();
        let mut guard = write_lock(&arena);
        let cell = guard.get_mut(self.slot, self.generation)?;
        let subscriber_id = cell.next_subscriber_id?;
        cell.next_subscriber_id = subscriber_id.checked_add(1);
        cell.subscribers.insert(subscriber_id, Arc::new(callback));
        Some(SignalSubscription {
            signal: self,
            subscriber_id,
        })
    }
}

/// RAII token for a normal UI signal subscription.
pub struct SignalSubscription<T>
where
    T: Send + Sync + 'static,
{
    signal: Signal<T>,
    subscriber_id: u64,
}

impl<T> Drop for SignalSubscription<T>
where
    T: Send + Sync + 'static,
{
    fn drop(&mut self) {
        self.signal.remove_subscriber(self.subscriber_id);
    }
}

/// RAII lifetime owner for a [`Signal`]. The lightweight handle remains Copy.
pub struct SignalLease<T>
where
    T: Send + Sync + 'static,
{
    signal: Signal<T>,
}

impl<T> SignalLease<T>
where
    T: Send + Sync + 'static,
{
    pub fn signal(&self) -> Signal<T> {
        self.signal
    }

    pub fn invalidate(&mut self) -> bool {
        self.signal.invalidate()
    }
}

impl<T> Drop for SignalLease<T>
where
    T: Send + Sync + 'static,
{
    fn drop(&mut self) {
        self.signal.invalidate();
    }
}

struct GpuCell<T> {
    value: T,
    subscribers: HashMap<u64, Subscriber<T>>,
    next_subscriber_id: Option<u64>,
}

impl<T> GpuCell<T> {
    fn new(value: T) -> Self {
        Self {
            value,
            subscribers: HashMap::new(),
            next_subscriber_id: Some(1),
        }
    }
}

/// A copyable POD signal intended for GPU-side consumers.
///
/// Its subscribers are a separate channel from normal UI [`Signal`]s. Updating
/// it invokes only registered GPU callbacks; it has no layout invalidation or
/// UI subscription path. A renderer can subscribe once and write the new POD
/// value into a `wgpu::Buffer` from inside its callback without exposing any
/// `wgpu` type through this crate's public API.
pub struct GpuSignal<T: Pod> {
    slot: u32,
    generation: u32,
    marker: PhantomData<fn() -> T>,
}

impl<T: Pod> Copy for GpuSignal<T> {}

impl<T: Pod> Clone for GpuSignal<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Pod> PartialEq for GpuSignal<T> {
    fn eq(&self, other: &Self) -> bool {
        self.slot == other.slot && self.generation == other.generation
    }
}

impl<T: Pod> Eq for GpuSignal<T> {}

impl<T: Pod> fmt::Debug for GpuSignal<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GpuSignal")
            .field("slot", &self.slot)
            .field("generation", &self.generation)
            .finish()
    }
}

impl<T> GpuSignal<T>
where
    T: Pod + Send + Sync,
{
    pub fn new(value: T) -> Self {
        Self::try_new(value).expect("GPU signal arena capacity exhausted")
    }

    pub fn try_new(value: T) -> Result<Self, ArenaFull> {
        let arena = arena_for::<GpuCell<T>>();
        let (slot, generation) = write_lock(&arena).insert(GpuCell::new(value))?;
        Ok(Self {
            slot,
            generation,
            marker: PhantomData,
        })
    }

    pub fn new_owned(value: T) -> (Self, GpuSignalLease<T>) {
        let signal = Self::new(value);
        (signal, GpuSignalLease { signal })
    }

    pub fn invalidate(self) -> bool {
        let arena = arena_for::<GpuCell<T>>();
        let removed = {
            let mut guard = write_lock(&arena);
            guard.remove(self.slot, self.generation)
        };
        removed.is_some()
    }

    pub fn is_alive(self) -> bool {
        let arena = arena_for::<GpuCell<T>>();
        read_lock(&arena).contains(self.slot, self.generation)
    }

    fn remove_subscriber(self, subscriber_id: u64) {
        let arena = arena_for::<GpuCell<T>>();
        let removed = {
            let mut guard = write_lock(&arena);
            guard
                .get_mut(self.slot, self.generation)
                .and_then(|cell| cell.subscribers.remove(&subscriber_id))
        };
        drop(removed);
    }

    pub fn try_get(self) -> Option<T> {
        let arena = arena_for::<GpuCell<T>>();
        let guard = read_lock(&arena);
        guard.get(self.slot, self.generation).map(|cell| cell.value)
    }

    pub fn try_set(self, value: T) -> bool {
        let arena = arena_for::<GpuCell<T>>();
        let subscribers = {
            let mut guard = write_lock(&arena);
            let Some(cell) = guard.get_mut(self.slot, self.generation) else {
                return false;
            };
            cell.value = value;
            cell.subscribers.values().cloned().collect::<Vec<_>>()
        };

        // `T: Copy` because Pod is Copy. Invoke outside the lock so a renderer
        // callback can safely unsubscribe or interact with other signals.
        for subscriber in subscribers {
            subscriber(value);
        }
        true
    }

    pub fn set_if_alive(self, value: T) -> bool {
        self.try_set(value)
    }

    /// Register a GPU-only subscriber (for example, a queue/buffer writer).
    /// Notifications are synchronous and happen after the internal lock drops.
    pub fn subscribe(
        self,
        callback: impl Fn(T) + Send + Sync + 'static,
    ) -> Option<GpuSignalSubscription<T>> {
        let arena = arena_for::<GpuCell<T>>();
        let mut guard = write_lock(&arena);
        let cell = guard.get_mut(self.slot, self.generation)?;
        let subscriber_id = cell.next_subscriber_id?;
        cell.next_subscriber_id = subscriber_id.checked_add(1);
        cell.subscribers.insert(subscriber_id, Arc::new(callback));
        Some(GpuSignalSubscription {
            signal: self,
            subscriber_id,
        })
    }
}

/// RAII token for a GPU signal subscription.
pub struct GpuSignalSubscription<T>
where
    T: Pod + Send + Sync,
{
    signal: GpuSignal<T>,
    subscriber_id: u64,
}

impl<T> Drop for GpuSignalSubscription<T>
where
    T: Pod + Send + Sync,
{
    fn drop(&mut self) {
        self.signal.remove_subscriber(self.subscriber_id);
    }
}

/// RAII lifetime owner for a [`GpuSignal`].
pub struct GpuSignalLease<T>
where
    T: Pod + Send + Sync,
{
    signal: GpuSignal<T>,
}

impl<T> GpuSignalLease<T>
where
    T: Pod + Send + Sync,
{
    pub fn signal(&self) -> GpuSignal<T> {
        self.signal
    }

    pub fn invalidate(&mut self) -> bool {
        self.signal.invalidate()
    }
}

impl<T> Drop for GpuSignalLease<T>
where
    T: Pod + Send + Sync,
{
    fn drop(&mut self) {
        self.signal.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::{GpuSignal, Signal};
    use std::sync::{Arc, Mutex};

    fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        mutex
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn signal_round_trip_and_dead_handle_are_safe() {
        let (signal, lease) = Signal::new_owned(10_u32);
        assert_eq!(signal.try_get(), Some(10));
        assert!(signal.set_if_alive(20));
        assert_eq!(signal.try_get(), Some(20));
        drop(lease);
        assert_eq!(signal.try_get(), None);
        assert!(!signal.set_if_alive(30));
    }

    #[test]
    fn signal_reuses_slot_with_a_new_generation() {
        let first = Signal::new(1_u32);
        let first_slot = (first.slot, first.generation);
        assert!(first.invalidate());

        let second = Signal::new(2_u32);
        assert_eq!(second.slot, first_slot.0);
        assert_ne!(second.generation, first_slot.1);
        assert_eq!(first.try_get(), None);
        assert_eq!(second.try_get(), Some(2));
        second.invalidate();
    }

    #[test]
    fn signal_subscriber_is_not_called_under_the_arena_lock() {
        let signal = Signal::new(0_u32);
        let observed = Arc::new(Mutex::new(Vec::new()));
        let observed_by_callback = Arc::clone(&observed);
        let signal_in_callback = signal;
        let subscription = signal
            .subscribe(move |value| {
                assert_eq!(signal_in_callback.try_get(), Some(value));
                lock(&observed_by_callback).push(value);
            })
            .expect("signal should be alive");

        assert!(signal.try_set(7));
        assert_eq!(*lock(&observed), vec![7]);
        drop(subscription);
        assert!(signal.try_set(8));
        assert_eq!(*lock(&observed), vec![7]);
        signal.invalidate();
    }

    #[test]
    fn gpu_signal_notifies_its_own_subscribers() {
        let (signal, lease) = GpuSignal::new_owned(1.25_f32);
        let observed = Arc::new(Mutex::new(Vec::new()));
        let observed_by_callback = Arc::clone(&observed);
        let signal_in_callback = signal;
        let subscription = signal
            .subscribe(move |value| {
                assert_eq!(signal_in_callback.try_get(), Some(value));
                lock(&observed_by_callback).push(value);
            })
            .expect("GPU signal should be alive");

        assert!(signal.set_if_alive(2.5));
        assert_eq!(signal.try_get(), Some(2.5));
        assert_eq!(*lock(&observed), vec![2.5]);
        drop(subscription);
        drop(lease);
        assert!(!signal.set_if_alive(3.0));
    }

    #[test]
    fn gpu_signal_type_is_pod_constrained() {
        let signal = GpuSignal::new([1.0_f32, 2.0, 3.0, 4.0]);
        assert_eq!(signal.try_get(), Some([1.0, 2.0, 3.0, 4.0]));
        signal.invalidate();
    }
}

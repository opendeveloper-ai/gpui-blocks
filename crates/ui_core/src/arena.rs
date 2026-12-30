use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{
    Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
};

/// Returned when the arena can no longer represent another slot with a `u32` index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArenaFull;

impl std::fmt::Display for ArenaFull {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("generational arena capacity exhausted")
    }
}

impl std::error::Error for ArenaFull {}

struct Slot<T> {
    generation: u32,
    value: Option<T>,
}

/// A compact arena whose indices remain safe to reuse because every reuse
/// advances the slot generation.
pub(crate) struct GenerationalArena<T> {
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
}

impl<T> GenerationalArena<T> {
    pub(crate) fn new() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
        }
    }

    pub(crate) fn insert(&mut self, value: T) -> Result<(u32, u32), ArenaFull> {
        while let Some(index) = self.free.pop() {
            if let Some(slot) = self.slots.get_mut(index as usize)
                && slot.value.is_none()
            {
                slot.value = Some(value);
                return Ok((index, slot.generation));
            }
        }

        let index = u32::try_from(self.slots.len()).map_err(|_| ArenaFull)?;
        self.slots.push(Slot {
            generation: 1,
            value: Some(value),
        });
        Ok((index, 1))
    }

    pub(crate) fn get(&self, index: u32, generation: u32) -> Option<&T> {
        let slot = self.slots.get(index as usize)?;
        if slot.generation != generation {
            return None;
        }
        slot.value.as_ref()
    }

    pub(crate) fn get_mut(&mut self, index: u32, generation: u32) -> Option<&mut T> {
        let slot = self.slots.get_mut(index as usize)?;
        if slot.generation != generation {
            return None;
        }
        slot.value.as_mut()
    }

    pub(crate) fn contains(&self, index: u32, generation: u32) -> bool {
        self.get(index, generation).is_some()
    }

    pub(crate) fn remove(&mut self, index: u32, generation: u32) -> Option<T> {
        let slot = self.slots.get_mut(index as usize)?;
        if slot.generation != generation {
            return None;
        }

        let value = slot.value.take()?;

        // A slot at generation u32::MAX is retired permanently. Wrapping the
        // generation would make an ancient handle valid again (an ABA bug).
        if let Some(next_generation) = slot.generation.checked_add(1) {
            slot.generation = next_generation;
            self.free.push(index);
        }

        Some(value)
    }
}

/// Returns one process-wide typed arena per value type. The registry itself
/// stores only type-erased `Arc`s; the public handles remain two `u32`s.
pub(crate) fn arena_for<T>() -> Arc<RwLock<GenerationalArena<T>>>
where
    T: Send + Sync + 'static,
{
    static REGISTRIES: OnceLock<Mutex<HashMap<TypeId, Box<dyn Any + Send + Sync>>>> =
        OnceLock::new();

    let registries = REGISTRIES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut registries = mutex_lock(registries);
    let type_id = TypeId::of::<GenerationalArena<T>>();

    let entry = registries
        .entry(type_id)
        .or_insert_with(|| Box::new(Arc::new(RwLock::new(GenerationalArena::<T>::new()))));

    entry
        .downcast_ref::<Arc<RwLock<GenerationalArena<T>>>>()
        .expect("typed arena registry contained a value under the wrong TypeId")
        .clone()
}

pub(crate) fn mutex_lock<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn read_lock<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn write_lock<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::GenerationalArena;

    #[test]
    fn removed_slots_are_reused_with_a_new_generation() {
        let mut arena = GenerationalArena::new();
        let (first_slot, first_generation) = arena.insert(1).unwrap();
        assert_eq!(arena.remove(first_slot, first_generation), Some(1));

        let (second_slot, second_generation) = arena.insert(2).unwrap();
        assert_eq!(second_slot, first_slot);
        assert_ne!(second_generation, first_generation);
        assert_eq!(arena.get(first_slot, first_generation), None);
        assert_eq!(arena.get(second_slot, second_generation), Some(&2));
    }
}

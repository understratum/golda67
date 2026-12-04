//! Reference arena for incremental compiler migration. Handles are nominal in T,
//! arena-owned and generation checked. No raw pointers, unchecked indexing, ABA
//! reuse on generation overflow, or externally constructible integer handles.
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ARENA: AtomicU64 = AtomicU64::new(1);

// Use the long-stable compare-exchange API rather than fetch_update/try_update:
// this avoids deprecation warnings on new Rust without raising the minimum
// toolchain version. Relaxed ordering suffices for allocating unique IDs.
fn allocate_arena_id(counter: &AtomicU64) -> Option<u64> {
    let mut current = counter.load(Ordering::Relaxed);
    loop {
        let next = current.checked_add(1)?;
        match counter.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Some(current),
            Err(observed) => current = observed,
        }
    }
}
#[derive(Debug,PartialEq,Eq)]
pub struct Handle<T> { arena:u64, index:usize, generation:u64, marker:PhantomData<fn()->T> }
impl<T> Copy for Handle<T> {}
impl<T> Clone for Handle<T> { fn clone(&self)->Self { *self } }
struct Entry<T> { generation:u64, value:Option<T> }
/// Nominal handles cannot be used with a different entity kind:
/// ```compile_fail
/// use golda::checked_arena::CheckedArena;
/// struct Local;
/// struct Block;
/// let mut locals = CheckedArena::<Local>::new().unwrap();
/// let mut blocks = CheckedArena::<Block>::new().unwrap();
/// let local = locals.insert(Local);
/// blocks.get(local);
/// ```
pub struct CheckedArena<T> { id:u64, entries:Vec<Entry<T>>, free:Vec<usize> }
impl<T> CheckedArena<T> {
    pub fn new() -> Option<Self> {
        let id = allocate_arena_id(&NEXT_ARENA)?;
        Some(Self { id,entries:Vec::new(),free:Vec::new() })
    }
    pub fn insert(&mut self,value:T) -> Handle<T> {
        let index = if let Some(i)=self.free.pop() { self.entries[i].value=Some(value); i }
        else { self.entries.push(Entry { generation:0,value:Some(value) }); self.entries.len()-1 };
        Handle { arena:self.id,index,generation:self.entries[index].generation,marker:PhantomData }
    }
    pub fn get(&self,h:Handle<T>)->Option<&T> {
        if h.arena!=self.id { return None; }
        let e=self.entries.get(h.index)?;
        if e.generation!=h.generation { return None; }
        e.value.as_ref()
    }
    pub fn get_mut(&mut self,h:Handle<T>)->Option<&mut T> {
        if h.arena!=self.id { return None; }
        let e=self.entries.get_mut(h.index)?;
        if e.generation!=h.generation { return None; }
        e.value.as_mut()
    }
    pub fn remove(&mut self,h:Handle<T>)->Option<T> {
        if h.arena!=self.id { return None; }
        let e=self.entries.get_mut(h.index)?;
        if e.generation!=h.generation { return None; }
        let v=e.value.take()?;
        // Exhausted slots are retired permanently rather than resurrecting old IDs.
        if let Some(next)=e.generation.checked_add(1) { e.generation=next; self.free.push(h.index); }
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arena_id_exhaustion_never_wraps() {
        let counter = AtomicU64::new(u64::MAX - 1);
        assert_eq!(allocate_arena_id(&counter), Some(u64::MAX - 1));
        assert_eq!(allocate_arena_id(&counter), None);
        assert_eq!(allocate_arena_id(&counter), None);
        assert_eq!(counter.load(Ordering::Relaxed), u64::MAX);
    }
    #[test]
    fn concurrent_arena_ids_are_unique() {
        let counter = AtomicU64::new(1);
        let mut ids = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..4).map(|_| {
                let counter = &counter;
                scope.spawn(move || (0..64).map(|_| allocate_arena_id(counter).unwrap()).collect::<Vec<_>>())
            }).collect();
            workers.into_iter().flat_map(|w| w.join().unwrap()).collect::<Vec<_>>()
        });
        ids.sort_unstable();
        assert_eq!(ids, (1..=256).collect::<Vec<u64>>());
    }
    #[test]
    fn generation_exhaustion_retires_slot() {
        let mut a=CheckedArena::new().unwrap();
        let h=a.insert(7);
        a.entries[h.index].generation=u64::MAX;
        let last=Handle { generation:u64::MAX,..h };
        assert_eq!(a.remove(last),Some(7));
        let new=a.insert(8);
        assert_ne!(new.index,last.index);
        assert!(a.get(last).is_none());
        assert!(a.get(h).is_none());
    }
}

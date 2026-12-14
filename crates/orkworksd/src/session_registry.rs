use crate::SessionHandle;
use std::{
    collections::{hash_map, BTreeSet, HashMap},
    ops::Deref,
};

/// The sessions mutex protects handles and the derived live inventory together.
/// Retained ended handles stay in the map after leaving the inventory.
#[derive(Default)]
pub(crate) struct SessionRegistry {
    handles: HashMap<String, SessionHandle>,
    live_ids: BTreeSet<String>,
}

impl Deref for SessionRegistry {
    type Target = HashMap<String, SessionHandle>;

    fn deref(&self) -> &Self::Target {
        &self.handles
    }
}

impl SessionRegistry {
    pub(crate) fn live_ids(&self) -> &BTreeSet<String> {
        &self.live_ids
    }

    pub(crate) fn insert(&mut self, id: String, handle: SessionHandle) -> Option<SessionHandle> {
        self.set_live_membership(&id, handle.info.has_live_runtime());
        self.handles.insert(id, handle)
    }

    pub(crate) fn remove(&mut self, id: &str) -> Option<SessionHandle> {
        self.live_ids.remove(id);
        self.handles.remove(id)
    }

    // Lifecycle publishers call refresh_live_membership before releasing the
    // sessions lock. Other mutations preserve the membership predicate.
    pub(crate) fn get_mut(&mut self, id: &str) -> Option<&mut SessionHandle> {
        self.handles.get_mut(id)
    }

    pub(crate) fn refresh_live_membership(&mut self, id: &str) {
        let live = self
            .handles
            .get(id)
            .is_some_and(|h| h.info.has_live_runtime());
        self.set_live_membership(id, live);
    }

    fn set_live_membership(&mut self, id: &str, live: bool) {
        if live {
            if !self.live_ids.contains(id) {
                self.live_ids.insert(id.to_owned());
            }
        } else {
            self.live_ids.remove(id);
        }
    }

    pub(crate) fn iter_mut(&mut self) -> hash_map::IterMut<'_, String, SessionHandle> {
        self.handles.iter_mut()
    }

    pub(crate) fn values_mut(&mut self) -> hash_map::ValuesMut<'_, String, SessionHandle> {
        self.handles.values_mut()
    }

    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.handles.clear();
        self.live_ids.clear();
    }
}

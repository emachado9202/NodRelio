use iroh::EndpointId;
use serde::{Deserialize, Serialize};
const MAX_DEVICES: usize = 12;
const MAX_FAVORITES: usize = MAX_DEVICES - 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    pub id: EndpointId,
    pub name: String,
    pub favorite: bool,
}

#[derive(Default, Serialize, Deserialize)]
pub struct History(Vec<Device>);

impl History {
    pub fn load(storage: Option<&dyn eframe::Storage>) -> Self {
        let mut list: Self = storage
            .and_then(|s| s.get_string("recent.v1"))
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        list.0.truncate(MAX_DEVICES);
        list
    }

    pub fn save(&self, storage: &mut dyn eframe::Storage) {
        if let Ok(value) = serde_json::to_string(self) {
            storage.set_string("recent.v1", value);
        }
    }

    pub fn remember(&mut self, id: EndpointId) {
        let entry = if let Some(i) = self.0.iter().position(|item| item.id == id) {
            self.0.remove(i)
        } else {
            Device {
                id,
                name: String::new(),
                favorite: false,
            }
        };
        self.0.insert(0, entry);
        if self.0.len() > MAX_DEVICES {
            let last = self
                .0
                .iter()
                .rposition(|item| !item.favorite)
                .unwrap_or(MAX_DEVICES);
            self.0.remove(last);
        }
    }

    pub fn ordered(&self) -> Vec<&Device> {
        let mut items: Vec<_> = self.0.iter().collect();
        items.sort_by_key(|item| !item.favorite);
        items
    }

    pub fn get_mut(&mut self, id: EndpointId) -> Option<&mut Device> {
        self.0.iter_mut().find(|entry| entry.id == id)
    }

    pub fn forget(&mut self, id: EndpointId) {
        self.0.retain(|entry| entry.id != id);
    }

    pub fn toggle(&mut self, id: EndpointId) -> bool {
        let available = self.0.iter().filter(|item| item.favorite).count() < MAX_FAVORITES;
        if let Some(item) = self.get_mut(id)
            && (item.favorite || available)
        {
            item.favorite = !item.favorite;
            return true;
        }
        false
    }
}

#[test]
fn deduplicate_pin_evict_and_restore() {
    let mut list = History::default();
    let ids: Vec<_> = (0..MAX_DEVICES + 1)
        .map(|_| iroh::SecretKey::generate().public())
        .collect();
    list.remember(ids[0]);
    list.get_mut(ids[0]).unwrap().name = "Desk".to_string();
    list.toggle(ids[0]);
    for id in &ids[1..] {
        list.remember(*id);
    }
    list.remember(ids[2]);
    let mut list: History = serde_json::from_str(&serde_json::to_string(&list).unwrap()).unwrap();
    assert_eq!(list.ordered().len(), MAX_DEVICES);
    assert_eq!(list.ordered()[0].name, "Desk");
    assert_eq!(list.ordered()[1].id, ids[2]);
    assert!(list.get_mut(ids[1]).is_none());
    list.forget(ids[0]);
    assert_eq!(list.ordered()[0].id, ids[2]);
}

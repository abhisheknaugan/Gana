use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

const MAX_ENTITIES: usize = 4096;
const MAX_COMPONENTS: usize = 64;
const MAX_COMPONENT_BYTES: usize = 4096;
const MAX_WORLD_BYTES: usize = 16 * 1024 * 1024;
const HISTORY: usize = 32;

pub type EntityId = u64;
pub type ComponentId = u16;
type Components = BTreeMap<ComponentId, Arc<[u8]>>;
type Entities = BTreeMap<EntityId, Components>;

#[derive(Clone, Default)]
pub struct ReplicationWorld {
    entities: Entities,
    next: EntityId,
    bytes: usize,
}
impl ReplicationWorld {
    pub fn spawn(&mut self) -> Result<EntityId, String> {
        if self.entities.len() >= MAX_ENTITIES {
            return Err("Replication entity limit".into());
        }
        let id = self.next.max(1);
        self.next = id.checked_add(1).ok_or("Entity IDs exhausted")?;
        self.entities.insert(id, BTreeMap::new());
        Ok(id)
    }
    pub fn despawn(&mut self, id: EntityId) -> bool {
        let Some(components) = self.entities.remove(&id) else {
            return false;
        };
        self.bytes -= components.values().map(|v| v.len()).sum::<usize>();
        true
    }
    pub fn set(
        &mut self,
        entity: EntityId,
        component: ComponentId,
        data: &[u8],
    ) -> Result<(), String> {
        if data.len() > MAX_COMPONENT_BYTES {
            return Err("Component exceeds size limit".into());
        }
        let components = self.entities.get_mut(&entity).ok_or("Unknown entity")?;
        let old = components.get(&component).map_or(0, |v| v.len());
        if (!components.contains_key(&component) && components.len() >= MAX_COMPONENTS)
            || self.bytes - old + data.len() > MAX_WORLD_BYTES
        {
            return Err("Replication world limit".into());
        }
        if components
            .get(&component)
            .is_some_and(|v| v.as_ref() == data)
        {
            return Ok(());
        }
        components.insert(component, Arc::from(data));
        self.bytes = self.bytes - old + data.len();
        Ok(())
    }
    pub fn remove(&mut self, entity: EntityId, component: ComponentId) -> bool {
        let Some(value) = self
            .entities
            .get_mut(&entity)
            .and_then(|c| c.remove(&component))
        else {
            return false;
        };
        self.bytes -= value.len();
        true
    }
    pub fn get(&self, entity: EntityId, component: ComponentId) -> Option<&[u8]> {
        self.entities
            .get(&entity)?
            .get(&component)
            .map(AsRef::as_ref)
    }
}

#[derive(Clone, Debug)]
pub struct ComponentChange {
    pub entity: EntityId,
    pub component: ComponentId,
    pub value: Option<Arc<[u8]>>,
}
#[derive(Clone, Debug)]
pub struct ReplicationDelta {
    pub tick: u64,
    pub base_tick: Option<u64>,
    pub created: Vec<EntityId>,
    pub removed: Vec<EntityId>,
    pub changes: Vec<ComponentChange>,
}

impl ReplicationDelta {
    /// Encode a bounded snapshot for transport. Large results need fragmentation.
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        if self.created.len() > MAX_ENTITIES
            || self.removed.len() > MAX_ENTITIES
            || self.changes.len() > MAX_ENTITIES * MAX_COMPONENTS
            || self.base_tick.is_some_and(|t| t >= self.tick)
        {
            return Err("Invalid replication delta".into());
        }
        let mut out = b"GRD1".to_vec();
        out.extend(self.tick.to_le_bytes());
        out.push(u8::from(self.base_tick.is_some()));
        out.extend(self.base_tick.unwrap_or(0).to_le_bytes());
        for count in [self.created.len(), self.removed.len(), self.changes.len()] {
            out.extend((count as u32).to_le_bytes());
        }
        for &id in self.created.iter().chain(&self.removed) {
            out.extend(id.to_le_bytes());
        }
        for change in &self.changes {
            if change
                .value
                .as_ref()
                .is_some_and(|v| v.len() > MAX_COMPONENT_BYTES)
            {
                return Err("Component exceeds size limit".into());
            }
            out.extend(change.entity.to_le_bytes());
            out.extend(change.component.to_le_bytes());
            out.extend(
                change
                    .value
                    .as_ref()
                    .map_or(u16::MAX, |v| v.len() as u16)
                    .to_le_bytes(),
            );
            if let Some(value) = &change.value {
                out.extend(value.as_ref());
            }
            if out.len() > 24 * 1024 * 1024 {
                return Err("Replication packet exceeds limit".into());
            }
        }
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 24 * 1024 * 1024 || bytes.get(..4) != Some(b"GRD1") {
            return Err("Invalid replication packet".into());
        }
        struct Reader<'a> {
            bytes: &'a [u8],
            at: usize,
        }
        impl Reader<'_> {
            fn take<const N: usize>(&mut self) -> Result<[u8; N], String> {
                let end = self.at.checked_add(N).ok_or("Packet overflow")?;
                let value = self
                    .bytes
                    .get(self.at..end)
                    .ok_or("Truncated replication packet")?;
                self.at = end;
                Ok(value.try_into().unwrap())
            }
        }
        let mut r = Reader { bytes, at: 4 };
        let tick = u64::from_le_bytes(r.take()?);
        let flag = r.take::<1>()?[0];
        let base = u64::from_le_bytes(r.take()?);
        if flag > 1 || (flag == 1 && base >= tick) {
            return Err("Invalid replication baseline".into());
        }
        let created = u32::from_le_bytes(r.take()?) as usize;
        let removed = u32::from_le_bytes(r.take()?) as usize;
        let changes = u32::from_le_bytes(r.take()?) as usize;
        if created > MAX_ENTITIES
            || removed > MAX_ENTITIES
            || changes > MAX_ENTITIES * MAX_COMPONENTS
        {
            return Err("Replication count exceeds limit".into());
        }
        let created = (0..created)
            .map(|_| Ok(u64::from_le_bytes(r.take()?)))
            .collect::<Result<Vec<_>, String>>()?;
        let removed = (0..removed)
            .map(|_| Ok(u64::from_le_bytes(r.take()?)))
            .collect::<Result<Vec<_>, String>>()?;
        let mut result = Vec::with_capacity(changes.min(bytes.len() / 12));
        for _ in 0..changes {
            let entity = u64::from_le_bytes(r.take()?);
            let component = u16::from_le_bytes(r.take()?);
            let size = u16::from_le_bytes(r.take()?);
            let value = if size == u16::MAX {
                None
            } else {
                if usize::from(size) > MAX_COMPONENT_BYTES {
                    return Err("Component exceeds size limit".into());
                }
                let end =
                    r.at.checked_add(usize::from(size))
                        .ok_or("Packet overflow")?;
                let data = r.bytes.get(r.at..end).ok_or("Truncated component")?;
                r.at = end;
                Some(Arc::from(data))
            };
            result.push(ComponentChange {
                entity,
                component,
                value,
            });
        }
        if r.at != bytes.len() {
            return Err("Trailing replication data".into());
        }
        Ok(Self {
            tick,
            base_tick: (flag == 1).then_some(base),
            created,
            removed,
            changes: result,
        })
    }
}

#[derive(Clone)]
struct Snapshot {
    tick: u64,
    entities: Entities,
}

/// Retains acknowledged baselines for one client.
#[derive(Default)]
pub struct ReplicationSender {
    history: VecDeque<Snapshot>,
    acknowledged: Option<u64>,
}
impl ReplicationSender {
    pub fn acknowledge(&mut self, tick: u64) -> Result<(), String> {
        if !self.history.iter().any(|s| s.tick == tick) {
            return Err("Unknown snapshot acknowledgement".into());
        }
        if self.acknowledged.is_none_or(|t| tick > t) {
            self.acknowledged = Some(tick);
        }
        Ok(())
    }
    pub fn snapshot(
        &mut self,
        world: &ReplicationWorld,
        tick: u64,
    ) -> Result<ReplicationDelta, String> {
        if self.history.back().is_some_and(|s| tick <= s.tick) {
            return Err("Snapshot ticks must increase".into());
        }
        let base = self
            .acknowledged
            .and_then(|t| self.history.iter().find(|s| s.tick == t));
        let empty = BTreeMap::new();
        let previous = base.map_or(&empty, |s| &s.entities);
        let mut delta = ReplicationDelta {
            tick,
            base_tick: base.map(|s| s.tick),
            created: Vec::new(),
            removed: Vec::new(),
            changes: Vec::new(),
        };
        for &id in previous.keys() {
            if !world.entities.contains_key(&id) {
                delta.removed.push(id);
            }
        }
        for (&id, components) in &world.entities {
            let old = previous.get(&id);
            if old.is_none() {
                delta.created.push(id);
            }
            for (&component, value) in components {
                if old
                    .and_then(|c| c.get(&component))
                    .is_none_or(|v| v != value)
                {
                    delta.changes.push(ComponentChange {
                        entity: id,
                        component,
                        value: Some(Arc::clone(value)),
                    });
                }
            }
            if let Some(old) = old {
                for &component in old.keys() {
                    if !components.contains_key(&component) {
                        delta.changes.push(ComponentChange {
                            entity: id,
                            component,
                            value: None,
                        });
                    }
                }
            }
        }
        self.history.push_back(Snapshot {
            tick,
            entities: world.entities.clone(),
        });
        if self.history.len() > HISTORY {
            self.history.pop_front();
        }
        Ok(delta)
    }
}

/// Applies deltas against their exact baseline, rejecting missing baselines atomically.
#[derive(Default)]
pub struct ReplicaStore {
    history: VecDeque<Snapshot>,
}
impl ReplicaStore {
    pub fn apply(&mut self, delta: &ReplicationDelta) -> Result<(), String> {
        if self.history.back().is_some_and(|s| delta.tick <= s.tick)
            || delta.base_tick.is_some_and(|t| t >= delta.tick)
            || delta.created.len() > MAX_ENTITIES
            || delta.removed.len() > MAX_ENTITIES
            || delta.changes.len() > MAX_ENTITIES * MAX_COMPONENTS
        {
            return Err("Invalid replication delta".into());
        }
        let mut seen = BTreeSet::new();
        if delta
            .changes
            .iter()
            .any(|c| !seen.insert((c.entity, c.component)))
        {
            return Err("Duplicate replication component".into());
        }
        let mut world = if let Some(tick) = delta.base_tick {
            let base = self
                .history
                .iter()
                .find(|s| s.tick == tick)
                .ok_or("Missing replication baseline")?;
            let bytes = base
                .entities
                .values()
                .flat_map(|c| c.values())
                .map(|v| v.len())
                .sum();
            ReplicationWorld {
                entities: base.entities.clone(),
                next: 1,
                bytes,
            }
        } else {
            ReplicationWorld::default()
        };
        for &id in &delta.removed {
            if !world.despawn(id) {
                return Err("Unknown removed entity".into());
            }
        }
        for &id in &delta.created {
            if id == 0
                || world.entities.len() >= MAX_ENTITIES
                || world.entities.insert(id, BTreeMap::new()).is_some()
            {
                return Err("Invalid created entity".into());
            }
        }
        for change in &delta.changes {
            match &change.value {
                Some(value) => world.set(change.entity, change.component, value)?,
                None if !world.remove(change.entity, change.component) => {
                    return Err("Unknown removed component".into())
                }
                None => {}
            }
        }
        self.history.push_back(Snapshot {
            tick: delta.tick,
            entities: world.entities,
        });
        if self.history.len() > HISTORY {
            self.history.pop_front();
        }
        Ok(())
    }
    pub fn get(&self, entity: EntityId, component: ComponentId) -> Option<&[u8]> {
        self.history
            .back()?
            .entities
            .get(&entity)?
            .get(&component)
            .map(AsRef::as_ref)
    }
    pub fn tick(&self) -> Option<u64> {
        self.history.back().map(|s| s.tick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deltas_use_acknowledged_baseline_and_apply_atomically() {
        let mut world = ReplicationWorld::default();
        let e = world.spawn().unwrap();
        world.set(e, 1, b"a").unwrap();
        let mut sender = ReplicationSender::default();
        let mut client = ReplicaStore::default();
        let first = sender.snapshot(&world, 1).unwrap();
        client.apply(&first).unwrap();
        sender.acknowledge(1).unwrap();
        let wire = first.encode().unwrap();
        let decoded = ReplicationDelta::decode(&wire).unwrap();
        let mut wire_client = ReplicaStore::default();
        wire_client.apply(&decoded).unwrap();
        assert_eq!(wire_client.get(e, 1), Some(b"a".as_slice()));
        assert!(ReplicationDelta::decode(&wire[..wire.len() - 1]).is_err());
        world.set(e, 1, b"b").unwrap();
        let lost = sender.snapshot(&world, 2).unwrap();
        assert_eq!(lost.base_tick, Some(1));
        world.set(e, 2, b"c").unwrap();
        let third = sender.snapshot(&world, 3).unwrap();
        client.apply(&third).unwrap();
        assert_eq!(client.get(e, 1), Some(b"b".as_slice()));
        assert_eq!(client.get(e, 2), Some(b"c".as_slice()));
        assert!(client.apply(&lost).is_err());
        world.despawn(e);
        sender.acknowledge(3).unwrap();
        client.apply(&sender.snapshot(&world, 4).unwrap()).unwrap();
        assert!(client.get(e, 1).is_none());
    }
}

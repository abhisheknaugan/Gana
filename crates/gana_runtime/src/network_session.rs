use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PlayerId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectionKey {
    pub player: PlayerId,
    pub generation: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    Joined(ConnectionKey),
    Disconnected(PlayerId),
    Reconnected(ConnectionKey),
    Left(PlayerId),
}

#[derive(Clone, Copy, Debug)]
pub struct SessionSettings {
    pub capacity: usize,
    pub timeout: f64,
    pub reconnect_grace: f64,
}
impl Default for SessionSettings {
    fn default() -> Self {
        Self {
            capacity: 32,
            timeout: 10.,
            reconnect_grace: 30.,
        }
    }
}
struct Member {
    identity: u64,
    key: ConnectionKey,
    last_seen: f64,
    disconnected_at: Option<f64>,
}

/// Authoritative membership. The caller must authenticate identities before joining.
pub struct SessionHost {
    settings: SessionSettings,
    members: BTreeMap<PlayerId, Member>,
    next_id: u64,
    time: f64,
}
impl SessionHost {
    pub fn new(settings: SessionSettings) -> Result<Self, String> {
        if !(1..=1024).contains(&settings.capacity)
            || !settings.timeout.is_finite()
            || settings.timeout <= 0.
            || !settings.reconnect_grace.is_finite()
            || settings.reconnect_grace < 0.
        {
            return Err("Invalid session settings".into());
        }
        Ok(Self {
            settings,
            members: BTreeMap::new(),
            next_id: 1,
            time: 0.,
        })
    }
    fn clock(&mut self, now: f64) -> Result<(), String> {
        if !now.is_finite() || now < self.time {
            return Err("Session time must be monotonic".into());
        }
        self.time = now;
        Ok(())
    }
    /// Identity is a stable, already authenticated account identifier.
    pub fn join(&mut self, identity: u64, now: f64) -> Result<SessionEvent, String> {
        if identity == 0 {
            return Err("Invalid player identity".into());
        }
        self.clock(now)?;
        if let Some(member) = self.members.values_mut().find(|m| m.identity == identity) {
            let Some(disconnected) = member.disconnected_at else {
                return Err("Player already connected".into());
            };
            if now - disconnected >= self.settings.reconnect_grace {
                return Err("Reconnect window expired; tick session first".into());
            }
            member.key.generation = member
                .key
                .generation
                .checked_add(1)
                .ok_or("Connection generation exhausted")?;
            member.disconnected_at = None;
            member.last_seen = now;
            return Ok(SessionEvent::Reconnected(member.key));
        }
        if self.members.len() >= self.settings.capacity {
            return Err("Session is full".into());
        }
        let id = PlayerId(self.next_id);
        self.next_id = self.next_id.checked_add(1).ok_or("Player ID exhausted")?;
        let key = ConnectionKey {
            player: id,
            generation: 1,
        };
        self.members.insert(
            id,
            Member {
                identity,
                key,
                last_seen: now,
                disconnected_at: None,
            },
        );
        Ok(SessionEvent::Joined(key))
    }
    pub fn heartbeat(&mut self, key: ConnectionKey, now: f64) -> Result<(), String> {
        self.clock(now)?;
        let member = self
            .members
            .get_mut(&key.player)
            .filter(|m| m.key == key && m.disconnected_at.is_none())
            .ok_or("Stale connection")?;
        if now - member.last_seen >= self.settings.timeout {
            return Err("Connection timed out; tick session first".into());
        }
        member.last_seen = now;
        Ok(())
    }
    pub fn disconnect(&mut self, key: ConnectionKey, now: f64) -> Result<SessionEvent, String> {
        self.clock(now)?;
        let member = self
            .members
            .get_mut(&key.player)
            .filter(|m| m.key == key && m.disconnected_at.is_none())
            .ok_or("Stale connection")?;
        member.disconnected_at = Some(now);
        Ok(SessionEvent::Disconnected(key.player))
    }
    pub fn leave(&mut self, key: ConnectionKey) -> Result<SessionEvent, String> {
        if self
            .members
            .get(&key.player)
            .is_none_or(|m| m.key != key || m.disconnected_at.is_some())
        {
            return Err("Stale connection".into());
        }
        self.members.remove(&key.player);
        Ok(SessionEvent::Left(key.player))
    }
    pub fn tick(&mut self, now: f64) -> Result<Vec<SessionEvent>, String> {
        self.clock(now)?;
        let mut events = Vec::new();
        self.members.retain(|&id, member| {
            if member.disconnected_at.is_none() && now - member.last_seen >= self.settings.timeout {
                member.disconnected_at = Some(member.last_seen + self.settings.timeout);
                events.push(SessionEvent::Disconnected(id));
            }
            if member
                .disconnected_at
                .is_some_and(|t| now - t >= self.settings.reconnect_grace)
            {
                events.push(SessionEvent::Left(id));
                false
            } else {
                true
            }
        });
        Ok(events)
    }
    pub fn connected(&self) -> impl Iterator<Item = ConnectionKey> + '_ {
        self.members
            .values()
            .filter(|m| m.disconnected_at.is_none())
            .map(|m| m.key)
    }
    pub fn reserved(&self) -> usize {
        self.members.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expired_connections_cannot_heartbeat_or_leave_reserved_slots() {
        let mut host = SessionHost::new(SessionSettings {
            capacity: 1,
            timeout: 2.,
            reconnect_grace: 3.,
        })
        .unwrap();
        let SessionEvent::Joined(key) = host.join(7, 0.).unwrap() else {
            panic!()
        };
        assert!(host.heartbeat(key, 2.).is_err());
        assert_eq!(
            host.tick(2.).unwrap(),
            [SessionEvent::Disconnected(key.player)]
        );
        assert!(host.leave(key).is_err());
        assert!(host.join(7, 5.).is_err());
        assert_eq!(host.tick(5.).unwrap(), [SessionEvent::Left(key.player)]);
        assert!(matches!(host.join(7, 5.).unwrap(), SessionEvent::Joined(_)));
    }
    #[test]
    fn reconnect_keeps_player_and_rejects_old_connection() {
        let mut host = SessionHost::new(SessionSettings {
            capacity: 1,
            timeout: 2.,
            reconnect_grace: 3.,
        })
        .unwrap();
        let SessionEvent::Joined(old) = host.join(42, 0.).unwrap() else {
            panic!()
        };
        assert_eq!(
            host.tick(2.).unwrap(),
            [SessionEvent::Disconnected(old.player)]
        );
        assert!(host.join(43, 2.).is_err());
        let SessionEvent::Reconnected(new) = host.join(42, 3.).unwrap() else {
            panic!()
        };
        assert_eq!(old.player, new.player);
        assert!(host.heartbeat(old, 3.).is_err());
        host.heartbeat(new, 4.).unwrap();
        assert_eq!(
            host.tick(9.).unwrap(),
            [
                SessionEvent::Disconnected(new.player),
                SessionEvent::Left(new.player)
            ]
        );
        assert_eq!(host.reserved(), 0);
    }
}

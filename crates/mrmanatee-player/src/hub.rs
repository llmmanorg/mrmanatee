use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mrmanatee_core::{Say, Track, Transport};
use serde::Serialize;
use tokio::sync::Notify;

use crate::protocol::{PageCommand, PlayerState, Report};
use crate::queue::Queue;

/// Pages that have not been heard from for this long are dropped.
pub const PAGE_TIMEOUT: Duration = Duration::from_secs(25);
/// How long a search result may be kept (the API terms allow 30 days).
pub const QUEUE_TTL: Duration = Duration::from_secs(30 * 24 * 3600);

#[derive(Debug, Clone, PartialEq)]
pub enum HubEvent {
    /// A command for one page.
    Command { target: String, cmd: PageCommand },
    /// Pages, the active page or the player state changed.
    Changed,
    /// The active page says the browser blocked playback.
    Blocked { reason: String },
    /// The player refused item `index` (the player's error code); playback
    /// moves on to the next item.
    ItemRefused { index: usize, code: i64 },
    /// Every item of the queue was refused by the player.
    NothingPlayable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayResult {
    /// The active page was told to play.
    Sent,
    /// No page is connected; the queue waits for one.
    NoPage,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ControlReply {
    pub say: Option<Say>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageView {
    pub id: String,
    pub active: bool,
    pub visible: bool,
    /// The browser says the user has interacted with the page (a click, a
    /// tap or a key press). False means every start so far was hands free.
    pub user_activated: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlayerSnapshot {
    pub pages: Vec<PageView>,
    pub active: Option<String>,
    pub state: PlayerState,
    pub title: Option<String>,
    pub index: usize,
    pub queue_len: usize,
    pub provider: Option<String>,
    pub volume: u8,
    pub muted: bool,
    pub blocked: bool,
    pub ducked: bool,
    pub tracks: Vec<Track>,
}

struct Page {
    last_seen: Instant,
    visible: bool,
    user_activated: bool,
}

struct Inner {
    pages: HashMap<String, Page>,
    order: Vec<String>,
    active: Option<String>,
    queue: Option<Queue>,
    queued_at: Option<Instant>,
    provider: String,
    want_playing: bool,
    state: PlayerState,
    title: Option<String>,
    volume: u8,
    muted: bool,
    blocked: bool,
    ducked: bool,
    /// Items that were already retried after a transient player error.
    retried: Vec<usize>,
}

/// The player's error 5 is "an error related to the HTML5 player", which a
/// busy machine can cause for an item that plays fine a moment afterwards. It is
/// retried once before the item is given up.
const TRANSIENT_PLAYER_ERROR: i64 = 5;

pub struct Hub {
    inner: Mutex<Inner>,
    /// Serialises `play` and `expire_queue` from their state change to the
    /// delivery of their events, so a late `Stop` cannot follow a new `Load`.
    queue_gate: Mutex<()>,
    emit: Arc<dyn Fn(HubEvent) + Send + Sync>,
    arrived: Notify,
    volume_step: AtomicU8,
    duck_percent: AtomicU8,
}

impl Hub {
    pub fn new(
        emit: Arc<dyn Fn(HubEvent) + Send + Sync>,
        volume_step: u8,
        duck_percent: u8,
    ) -> Hub {
        Hub {
            inner: Mutex::new(Inner {
                pages: HashMap::new(),
                order: Vec::new(),
                active: None,
                queue: None,
                queued_at: None,
                provider: String::new(),
                want_playing: false,
                state: PlayerState::Idle,
                title: None,
                volume: 100,
                muted: false,
                blocked: false,
                ducked: false,
                retried: Vec::new(),
            }),
            queue_gate: Mutex::new(()),
            emit,
            arrived: Notify::new(),
            volume_step: AtomicU8::new(volume_step.max(1)),
            duck_percent: AtomicU8::new(duck_percent.min(100)),
        }
    }

    /// Applies changed settings (the volume step and the ducking level).
    pub fn configure(&self, volume_step: u8, duck_percent: u8) {
        self.volume_step
            .store(volume_step.max(1), Ordering::Relaxed);
        self.duck_percent
            .store(duck_percent.min(100), Ordering::Relaxed);
    }

    fn fire(&self, events: Vec<HubEvent>) {
        for e in events {
            (self.emit)(e);
        }
    }

    fn load_command(i: &Inner, autoplay: bool, index: Option<usize>) -> Option<PageCommand> {
        let q = i.queue.as_ref()?;
        Some(PageCommand::Load {
            provider: i.provider.clone(),
            tracks: q.tracks().to_vec(),
            index: index.unwrap_or(q.index()),
            autoplay,
            volume: i.volume,
            muted: i.muted,
        })
    }

    /// Sends the queue to the active page (after it appeared or changed).
    fn push_load(i: &mut Inner, autoplay: bool, ev: &mut Vec<HubEvent>) {
        let (Some(target), Some(cmd)) = (i.active.clone(), Self::load_command(i, autoplay, None))
        else {
            return;
        };
        i.state = if autoplay {
            PlayerState::Buffering
        } else {
            PlayerState::Stopped
        };
        ev.push(HubEvent::Command { target, cmd });
    }

    /// Removes a page. Returns whether it was the active one.
    fn remove_page(i: &mut Inner, id: &str) -> bool {
        i.pages.remove(id);
        i.order.retain(|p| p != id);
        i.active.as_deref() == Some(id)
    }

    /// Hands playback to the first remaining page after the active one left.
    fn promote_first(i: &mut Inner, ev: &mut Vec<HubEvent>) {
        i.active = i.order.first().cloned();
        i.blocked = false;
        i.ducked = false;
        if i.active.is_some() {
            let resume = i.want_playing;
            Self::push_load(i, resume, ev);
        } else {
            i.state = PlayerState::Idle;
        }
    }

    fn drop_page(i: &mut Inner, id: &str, ev: &mut Vec<HubEvent>) {
        if Self::remove_page(i, id) {
            Self::promote_first(i, ev);
        }
    }

    /// A page announces itself. The first page becomes the active player.
    pub fn register(&self, page: &str, visible: bool) -> Registration {
        let mut ev = vec![HubEvent::Changed];
        let active = {
            let mut i = self.inner.lock().unwrap();
            if !i.pages.contains_key(page) {
                i.order.push(page.to_string());
            }
            i.pages.insert(
                page.to_string(),
                Page {
                    last_seen: Instant::now(),
                    visible,
                    user_activated: false,
                },
            );
            let first = i.active.is_none();
            if first {
                i.active = Some(page.to_string());
                let go = i.want_playing;
                Self::push_load(&mut i, go, &mut ev);
            }
            i.active.as_deref() == Some(page)
        };
        self.fire(ev);
        self.arrived.notify_waiters();
        Registration { active }
    }

    /// Keeps a page alive. False when the hub does not know the page (it was
    /// dropped); the page registers again.
    pub fn heartbeat(&self, page: &str, visible: bool) -> bool {
        let mut i = self.inner.lock().unwrap();
        let changed = match i.pages.get_mut(page) {
            Some(p) => {
                p.last_seen = Instant::now();
                let c = p.visible != visible;
                p.visible = visible;
                c
            }
            None => return false,
        };
        drop(i);
        if changed {
            self.fire(vec![HubEvent::Changed]);
        }
        true
    }

    /// What the page's browser says about user interaction (a boolean from
    /// `navigator.userActivation.hasBeenActive`).
    pub fn set_user_activated(&self, page: &str, activated: bool) {
        if let Some(p) = self.inner.lock().unwrap().pages.get_mut(page) {
            p.user_activated = activated;
        }
    }

    pub fn unregister(&self, page: &str) {
        let mut ev = vec![HubEvent::Changed];
        Self::drop_page(&mut self.inner.lock().unwrap(), page, &mut ev);
        self.fire(ev);
    }

    /// Drops pages that stopped sending heartbeats.
    pub fn prune(&self, max_age: Duration) {
        let mut ev = Vec::new();
        {
            let mut i = self.inner.lock().unwrap();
            let stale: Vec<String> = i
                .pages
                .iter()
                .filter(|(_, p)| p.last_seen.elapsed() > max_age)
                .map(|(k, _)| k.clone())
                .collect();
            let mut lost_active = false;
            for id in stale {
                lost_active |= Self::remove_page(&mut i, &id);
            }
            if lost_active {
                Self::promote_first(&mut i, &mut ev);
            }
        }
        if !ev.is_empty() {
            ev.push(HubEvent::Changed);
            self.fire(ev);
        }
    }

    /// Forgets a queue older than `max_age`, finished or not, and stops it.
    /// Returns whether a queue expired.
    pub fn expire_queue(&self, max_age: Duration) -> bool {
        let _gate = self.queue_gate.lock().unwrap();
        let mut ev = Vec::new();
        {
            let mut i = self.inner.lock().unwrap();
            if i.queued_at.is_none_or(|t| t.elapsed() <= max_age) {
                return false;
            }
            i.queue = None;
            i.queued_at = None;
            i.want_playing = false;
            i.title = None;
            i.state = PlayerState::Idle;
            i.retried.clear();
            if let Some(target) = i.active.clone() {
                ev.push(HubEvent::Command {
                    target,
                    cmd: PageCommand::Stop,
                });
            }
        }
        ev.push(HubEvent::Changed);
        self.fire(ev);
        true
    }

    /// The user asked, on this page, to take over playback.
    pub fn claim(&self, page: &str) -> bool {
        let mut ev = vec![HubEvent::Changed];
        {
            let mut i = self.inner.lock().unwrap();
            if !i.pages.contains_key(page) {
                return false;
            }
            if i.active.as_deref() == Some(page) {
                return true;
            }
            if let Some(old) = i.active.replace(page.to_string()) {
                ev.push(HubEvent::Command {
                    target: old,
                    cmd: PageCommand::Deactivate,
                });
            }
            i.blocked = false;
            i.ducked = false;
            let go = i.want_playing;
            Self::push_load(&mut i, go, &mut ev);
        }
        self.fire(ev);
        true
    }

    pub fn has_active_page(&self) -> bool {
        self.inner.lock().unwrap().active.is_some()
    }

    pub fn active_page(&self) -> Option<String> {
        self.inner.lock().unwrap().active.clone()
    }

    /// Waits until a page is connected, at most `timeout`.
    pub async fn wait_for_page(&self, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.arrived.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.has_active_page() {
                return true;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return self.has_active_page();
            }
        }
    }

    /// Starts a new queue. Without a page it waits for one.
    pub fn play(&self, provider: &str, tracks: Vec<Track>) -> PlayResult {
        let _gate = self.queue_gate.lock().unwrap();
        let mut ev = vec![HubEvent::Changed];
        let result = {
            let mut i = self.inner.lock().unwrap();
            i.provider = provider.to_string();
            i.queue = Some(Queue::new(tracks));
            i.queued_at = Some(Instant::now());
            i.want_playing = true;
            i.blocked = false;
            i.title = i
                .queue
                .as_ref()
                .and_then(|q| q.current())
                .map(|t| t.title.clone());
            if i.active.is_some() {
                Self::push_load(&mut i, true, &mut ev);
                PlayResult::Sent
            } else {
                i.state = PlayerState::Idle;
                PlayResult::NoPage
            }
        };
        self.fire(ev);
        result
    }

    /// What the active page reports. Reports from other pages are ignored.
    pub fn report(&self, page: &str, report: Report) -> bool {
        let mut ev = Vec::new();
        {
            let mut i = self.inner.lock().unwrap();
            if i.active.as_deref() != Some(page) {
                return false;
            }
            match report {
                Report::State {
                    state,
                    index,
                    title,
                    volume,
                    muted,
                } => {
                    if let Some(q) = i.queue.as_mut() {
                        q.set_index(index);
                    }
                    if i.queue.is_none() {
                        // No queue: a title would be expired search data.
                    } else if let Some(t) = title.filter(|t| !t.is_empty()) {
                        i.title = Some(t);
                    } else if let Some(t) = i.queue.as_ref().and_then(|q| q.current()) {
                        i.title = Some(t.title.clone());
                    }
                    if let Some(v) = volume {
                        if !i.ducked {
                            i.volume = v.min(100);
                        }
                    }
                    if let Some(m) = muted {
                        i.muted = m;
                    }
                    if state == PlayerState::Playing {
                        i.blocked = false;
                        i.retried.clear();
                    }
                    if state == PlayerState::Ended {
                        let next = i.queue.as_ref().and_then(|q| q.next_index());
                        match next {
                            Some(n) => {
                                if let (Some(target), Some(cmd)) =
                                    (i.active.clone(), Self::load_command(&i, true, Some(n)))
                                {
                                    i.state = PlayerState::Buffering;
                                    ev.push(HubEvent::Command { target, cmd });
                                }
                            }
                            None => {
                                i.state = PlayerState::Ended;
                                i.want_playing = false;
                            }
                        }
                    } else {
                        i.state = state;
                    }
                }
                Report::ItemError { index, code } => {
                    ev.push(HubEvent::ItemRefused { index, code });
                    if code == TRANSIENT_PLAYER_ERROR && !i.retried.contains(&index) {
                        i.retried.push(index);
                        if let (Some(target), Some(cmd)) =
                            (i.active.clone(), Self::load_command(&i, true, Some(index)))
                        {
                            i.state = PlayerState::Buffering;
                            ev.push(HubEvent::Command { target, cmd });
                            ev.push(HubEvent::Changed);
                            drop(i);
                            self.fire(ev);
                            return true;
                        }
                    }
                    let next = i.queue.as_mut().and_then(|q| q.refuse(index));
                    match next {
                        Some(n) => {
                            if let (Some(target), Some(cmd)) =
                                (i.active.clone(), Self::load_command(&i, true, Some(n)))
                            {
                                ev.push(HubEvent::Command { target, cmd });
                            }
                        }
                        None => {
                            i.state = PlayerState::Ended;
                            i.want_playing = false;
                            ev.push(HubEvent::NothingPlayable);
                        }
                    }
                }
                Report::Blocked { reason } => {
                    i.blocked = true;
                    ev.push(HubEvent::Blocked { reason });
                }
            }
            ev.push(HubEvent::Changed);
        }
        self.fire(ev);
        true
    }

    /// The embedded player is making sound (or is about to): a page is
    /// active and the player reports playing or buffering.
    pub fn is_playing(&self) -> bool {
        let i = self.inner.lock().unwrap();
        i.active.is_some()
            && !i.blocked
            && matches!(i.state, PlayerState::Playing | PlayerState::Buffering)
    }

    /// Lowers the player (or restores it) while the assistant listens or speaks.
    pub fn duck(&self, on: bool) {
        let mut ev = Vec::new();
        {
            let mut i = self.inner.lock().unwrap();
            let Some(target) = i.active.clone() else {
                return;
            };
            if i.ducked == on {
                return;
            }
            i.ducked = on;
            ev.push(HubEvent::Command {
                target,
                cmd: PageCommand::Duck {
                    on,
                    percent: self.duck_percent.load(Ordering::Relaxed),
                },
            });
        }
        self.fire(ev);
    }

    fn send(&self, cmd: PageCommand) {
        let target = self.inner.lock().unwrap().active.clone();
        if let Some(target) = target {
            self.fire(vec![HubEvent::Command { target, cmd }]);
        }
    }

    /// Carries out a spoken or typed player command.
    pub fn control(&self, t: Transport) -> ControlReply {
        let mut ev = Vec::new();
        let say;
        {
            let mut i = self.inner.lock().unwrap();
            let loaded = i.queue.is_some() && i.active.is_some();
            let target = i.active.clone().unwrap_or_default();
            let cmd = |ev: &mut Vec<HubEvent>, c: PageCommand| {
                ev.push(HubEvent::Command {
                    target: target.clone(),
                    cmd: c,
                })
            };
            if !loaded && t != Transport::WhatsPlaying {
                return ControlReply {
                    say: Some(Say::info("Nothing is playing.")),
                };
            }
            match t {
                Transport::Pause => {
                    i.want_playing = false;
                    cmd(&mut ev, PageCommand::Pause);
                    say = Some(Say::info("Paused."));
                }
                Transport::Resume => {
                    i.want_playing = true;
                    if matches!(i.state, PlayerState::Stopped | PlayerState::Ended) {
                        let index = if i.state == PlayerState::Ended {
                            Some(0)
                        } else {
                            None
                        };
                        if let Some(c) = Self::load_command(&i, true, index) {
                            i.state = PlayerState::Buffering;
                            cmd(&mut ev, c);
                        }
                    } else {
                        cmd(&mut ev, PageCommand::Resume);
                    }
                    say = None;
                }
                Transport::Stop => {
                    i.want_playing = false;
                    cmd(&mut ev, PageCommand::Stop);
                    say = Some(Say::info("Stopped."));
                }
                Transport::Next => {
                    let next = i.queue.as_ref().and_then(|q| q.next_index());
                    match next {
                        Some(n) => {
                            i.want_playing = true;
                            if let Some(c) = Self::load_command(&i, true, Some(n)) {
                                i.state = PlayerState::Buffering;
                                cmd(&mut ev, c);
                            }
                            say = None;
                        }
                        None => say = Some(Say::info("That was the last item.")),
                    }
                }
                Transport::Previous => {
                    let prev = i
                        .queue
                        .as_ref()
                        .map(|q| q.previous_index().unwrap_or(q.index()));
                    i.want_playing = true;
                    if let Some(c) = prev.and_then(|p| Self::load_command(&i, true, Some(p))) {
                        i.state = PlayerState::Buffering;
                        cmd(&mut ev, c);
                    }
                    say = None;
                }
                Transport::VolumeUp | Transport::VolumeDown => {
                    let step = self.volume_step.load(Ordering::Relaxed);
                    let v = if t == Transport::VolumeUp {
                        i.volume.saturating_add(step).min(100)
                    } else {
                        i.volume.saturating_sub(step)
                    };
                    i.volume = v;
                    i.muted = false;
                    cmd(&mut ev, PageCommand::SetVolume { level: v });
                    say = Some(Say::info(format!("Volume {v} percent.")));
                }
                Transport::SetVolume { level: Some(v) } => {
                    let v = v.min(100);
                    i.volume = v;
                    i.muted = false;
                    cmd(&mut ev, PageCommand::SetVolume { level: v });
                    say = Some(Say::info(format!("Volume {v} percent.")));
                }
                Transport::SetVolume { level: None } => {
                    say = Some(Say::info(
                        "Tell me the volume as a number, for example set the volume to forty.",
                    ));
                }
                Transport::Mute => {
                    i.muted = true;
                    cmd(&mut ev, PageCommand::Mute);
                    say = Some(Say::info("Muted."));
                }
                Transport::Unmute => {
                    i.muted = false;
                    cmd(&mut ev, PageCommand::Unmute);
                    say = Some(Say::info("Unmuted."));
                }
                Transport::WhatsPlaying => {
                    let playing = matches!(i.state, PlayerState::Playing | PlayerState::Buffering);
                    say = Some(match (&i.title, loaded, playing) {
                        (Some(t), true, true) => Say::info(format!("Now playing {t}.")),
                        (Some(t), true, false) => {
                            Say::info(format!("{t} is loaded but not playing."))
                        }
                        _ => Say::info("Nothing is playing."),
                    });
                }
            }
            ev.push(HubEvent::Changed);
        }
        self.fire(ev);
        ControlReply { say }
    }

    /// Sends a command straight to the active page (replies, tests).
    pub fn send_to_active(&self, cmd: PageCommand) {
        self.send(cmd);
    }

    pub fn snapshot(&self) -> PlayerSnapshot {
        let i = self.inner.lock().unwrap();
        PlayerSnapshot {
            pages: i
                .order
                .iter()
                .filter_map(|id| {
                    i.pages.get(id).map(|p| PageView {
                        id: id.clone(),
                        active: i.active.as_deref() == Some(id),
                        visible: p.visible,
                        user_activated: p.user_activated,
                    })
                })
                .collect(),
            active: i.active.clone(),
            state: i.state,
            title: i.title.clone(),
            index: i.queue.as_ref().map_or(0, Queue::index),
            queue_len: i.queue.as_ref().map_or(0, Queue::len),
            provider: i.queue.as_ref().map(|_| i.provider.clone()),
            volume: i.volume,
            muted: i.muted,
            blocked: i.blocked,
            ducked: i.ducked,
            tracks: i
                .queue
                .as_ref()
                .map(|q| q.tracks().to_vec())
                .unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Log = Arc<Mutex<Vec<HubEvent>>>;

    fn hub() -> (Hub, Log) {
        let log: Log = Arc::default();
        let l = log.clone();
        let hub = Hub::new(Arc::new(move |e| l.lock().unwrap().push(e)), 10, 20);
        (hub, log)
    }

    fn tracks(n: usize) -> Vec<Track> {
        (0..n)
            .map(|i| Track {
                id: format!("id{i}"),
                title: format!("Item {i}"),
            })
            .collect()
    }

    fn commands(log: &Log) -> Vec<(String, PageCommand)> {
        log.lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                HubEvent::Command { target, cmd } => Some((target.clone(), cmd.clone())),
                _ => None,
            })
            .collect()
    }

    fn state(state: PlayerState, index: usize) -> Report {
        Report::State {
            state,
            index,
            title: None,
            volume: None,
            muted: None,
        }
    }

    #[test]
    fn the_first_page_is_active_and_the_others_only_watch() {
        let (h, _) = hub();
        assert!(h.register("a", true).active);
        assert!(!h.register("b", true).active);
        assert!(!h.register("c", false).active);
        let s = h.snapshot();
        assert_eq!(s.active.as_deref(), Some("a"));
        assert_eq!(s.pages.iter().filter(|p| p.active).count(), 1);
    }

    #[test]
    fn only_the_active_page_may_report() {
        let (h, _) = hub();
        h.register("a", true);
        h.register("b", true);
        h.play("youtube", tracks(2));
        assert!(!h.report("b", state(PlayerState::Playing, 0)));
        assert_eq!(h.snapshot().state, PlayerState::Buffering);
        assert!(h.report("a", state(PlayerState::Playing, 0)));
        assert_eq!(h.snapshot().state, PlayerState::Playing);
    }

    #[test]
    fn a_queue_waits_for_the_first_page_and_starts_when_it_arrives() {
        let (h, log) = hub();
        assert_eq!(h.play("youtube", tracks(3)), PlayResult::NoPage);
        assert!(commands(&log).is_empty());
        h.register("late", true);
        let c = commands(&log);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].0, "late");
        assert!(matches!(
            &c[0].1,
            PageCommand::Load { autoplay: true, index: 0, tracks, .. } if tracks.len() == 3
        ));
    }

    #[test]
    fn taking_over_stops_the_old_page_and_continues_on_the_new_one() {
        let (h, log) = hub();
        h.register("a", true);
        h.register("b", true);
        h.play("youtube", tracks(3));
        h.report("a", state(PlayerState::Playing, 1));
        log.lock().unwrap().clear();
        assert!(h.claim("b"));
        let c = commands(&log);
        assert_eq!(c[0], ("a".to_string(), PageCommand::Deactivate));
        assert_eq!(c[1].0, "b");
        assert!(matches!(
            c[1].1,
            PageCommand::Load {
                index: 1,
                autoplay: true,
                ..
            }
        ));
        assert_eq!(h.snapshot().active.as_deref(), Some("b"));
        assert!(!h.claim("unknown"));
    }

    #[test]
    fn when_the_active_page_goes_away_the_next_one_takes_over() {
        let (h, log) = hub();
        h.register("a", true);
        h.register("b", true);
        h.play("youtube", tracks(2));
        log.lock().unwrap().clear();
        h.unregister("a");
        assert_eq!(h.snapshot().active.as_deref(), Some("b"));
        assert!(matches!(commands(&log)[0].1, PageCommand::Load { .. }));
        h.unregister("b");
        assert_eq!(h.snapshot().active, None);
        assert_eq!(h.snapshot().state, PlayerState::Idle);
    }

    #[test]
    fn an_old_queue_is_forgotten() {
        let (h, log) = hub();
        h.register("a", true);
        h.play("youtube", tracks(2));
        log.lock().unwrap().clear();
        assert!(!h.expire_queue(Duration::from_secs(60)));
        assert!(log.lock().unwrap().is_empty());
        std::thread::sleep(Duration::from_millis(30));
        assert!(h.expire_queue(Duration::from_millis(5)));
        assert_eq!(commands(&log)[0].1, PageCommand::Stop);
        let snap = h.snapshot();
        assert_eq!(snap.state, PlayerState::Idle);
        assert_eq!(snap.queue_len, 0);
    }

    #[test]
    fn a_new_queue_waits_until_the_expiry_events_are_delivered() {
        let log: Log = Arc::default();
        let slot: Arc<std::sync::OnceLock<Arc<Hub>>> = Arc::default();
        let player: Arc<Mutex<Option<std::thread::JoinHandle<()>>>> = Arc::default();
        let (l, s, p) = (log.clone(), slot.clone(), player.clone());
        let hub = Arc::new(Hub::new(
            Arc::new(move |e| {
                let is_stop = matches!(
                    e,
                    HubEvent::Command {
                        cmd: PageCommand::Stop,
                        ..
                    }
                );
                l.lock().unwrap().push(e);
                if is_stop {
                    let h = s.get().unwrap().clone();
                    *p.lock().unwrap() = Some(std::thread::spawn(move || {
                        h.play("youtube", tracks(1));
                    }));
                    std::thread::sleep(Duration::from_millis(100));
                }
            }),
            10,
            20,
        ));
        slot.set(hub.clone()).ok();
        hub.register("a", true);
        hub.play("youtube", tracks(2));
        std::thread::sleep(Duration::from_millis(30));
        log.lock().unwrap().clear();
        assert!(hub.expire_queue(Duration::from_millis(5)));
        player.lock().unwrap().take().unwrap().join().unwrap();
        let events = log.lock().unwrap().clone();
        assert_eq!(events[1], HubEvent::Changed, "{events:?}");
        let load = events.iter().position(|e| {
            matches!(
                e,
                HubEvent::Command {
                    cmd: PageCommand::Load { .. },
                    ..
                }
            )
        });
        assert!(load.is_some_and(|n| n > 1), "{events:?}");
    }

    #[test]
    fn silent_pages_are_pruned() {
        let (h, _) = hub();
        h.register("a", true);
        std::thread::sleep(Duration::from_millis(30));
        h.prune(Duration::from_millis(5));
        assert!(!h.has_active_page());
        assert!(!h.heartbeat("a", true));
    }

    #[test]
    fn a_stale_page_is_not_promoted_while_pruning() {
        let (h, log) = hub();
        h.register("a", true);
        h.register("b", true);
        h.play("youtube", tracks(2));
        std::thread::sleep(Duration::from_millis(30));
        h.register("c", true);
        log.lock().unwrap().clear();
        h.prune(Duration::from_millis(15));
        let loads: Vec<_> = commands(&log).into_iter().map(|c| c.0).collect();
        assert_eq!(loads, vec!["c".to_string()]);
    }

    #[test]
    fn an_expired_queue_ignores_the_title_a_page_reports() {
        let (h, _) = hub();
        h.register("a", true);
        h.play("youtube", tracks(2));
        std::thread::sleep(Duration::from_millis(30));
        h.expire_queue(Duration::from_millis(5));
        h.report(
            "a",
            Report::State {
                state: PlayerState::Stopped,
                index: 0,
                title: Some("old".into()),
                volume: None,
                muted: None,
            },
        );
        assert_eq!(h.snapshot().title, None);
    }

    #[test]
    fn a_finished_item_starts_the_next_and_the_last_ends_the_queue() {
        let (h, log) = hub();
        h.register("a", true);
        h.play("youtube", tracks(2));
        log.lock().unwrap().clear();
        h.report("a", state(PlayerState::Ended, 0));
        assert!(matches!(
            commands(&log)[0].1,
            PageCommand::Load { index: 1, .. }
        ));
        h.report("a", state(PlayerState::Ended, 1));
        assert_eq!(h.snapshot().state, PlayerState::Ended);
    }

    #[test]
    fn an_item_the_player_refuses_is_skipped_and_all_refused_is_reported() {
        let (h, log) = hub();
        h.register("a", true);
        h.play("youtube", tracks(2));
        log.lock().unwrap().clear();
        h.report(
            "a",
            Report::ItemError {
                index: 0,
                code: 101,
            },
        );
        assert!(matches!(
            commands(&log)[0].1,
            PageCommand::Load {
                index: 1,
                autoplay: true,
                ..
            }
        ));
        h.report(
            "a",
            Report::ItemError {
                index: 1,
                code: 150,
            },
        );
        assert!(log.lock().unwrap().contains(&HubEvent::NothingPlayable));
        assert_eq!(h.snapshot().state, PlayerState::Ended);
    }

    #[test]
    fn a_transient_player_error_is_retried_once_before_the_item_is_skipped() {
        let (h, log) = hub();
        h.register("a", true);
        h.play("youtube", tracks(3));
        log.lock().unwrap().clear();
        h.report("a", Report::ItemError { index: 0, code: 5 });
        assert!(matches!(
            commands(&log)[0].1,
            PageCommand::Load {
                index: 0,
                autoplay: true,
                ..
            }
        ));
        h.report("a", Report::ItemError { index: 0, code: 5 });
        assert!(matches!(
            commands(&log)[1].1,
            PageCommand::Load { index: 1, .. }
        ));
        // Once the item plays, a new error gets its retry again.
        h.report("a", state(PlayerState::Playing, 1));
        h.report("a", Report::ItemError { index: 1, code: 5 });
        assert!(matches!(
            commands(&log)[2].1,
            PageCommand::Load { index: 1, .. }
        ));
        // An item that the owner does not allow embedded is never retried.
        h.report(
            "a",
            Report::ItemError {
                index: 1,
                code: 150,
            },
        );
        assert!(matches!(
            commands(&log)[3].1,
            PageCommand::Load { index: 2, .. }
        ));
    }

    #[test]
    fn a_blocked_start_is_announced_and_cleared_when_playing_begins() {
        let (h, log) = hub();
        h.register("a", true);
        h.play("youtube", tracks(1));
        h.report(
            "a",
            Report::Blocked {
                reason: "autoplay".into(),
            },
        );
        assert!(h.snapshot().blocked);
        assert!(log.lock().unwrap().contains(&HubEvent::Blocked {
            reason: "autoplay".into()
        }));
        h.report("a", state(PlayerState::Playing, 0));
        assert!(!h.snapshot().blocked);
    }

    #[test]
    fn transport_commands_reach_the_active_page() {
        let (h, log) = hub();
        h.register("a", true);
        h.play("youtube", tracks(3));
        h.report("a", state(PlayerState::Playing, 0));
        log.lock().unwrap().clear();

        assert_eq!(h.control(Transport::Pause).say.unwrap().text, "Paused.");
        assert_eq!(commands(&log)[0].1, PageCommand::Pause);
        assert_eq!(h.control(Transport::Resume).say, None);
        assert_eq!(commands(&log)[1].1, PageCommand::Resume);
        h.control(Transport::Next);
        assert!(matches!(
            commands(&log)[2].1,
            PageCommand::Load { index: 1, .. }
        ));
        h.report("a", state(PlayerState::Playing, 1));
        h.control(Transport::Previous);
        assert!(matches!(
            commands(&log)[3].1,
            PageCommand::Load { index: 0, .. }
        ));
        h.report("a", state(PlayerState::Playing, 0));
        h.control(Transport::Previous);
        assert!(matches!(
            commands(&log)[4].1,
            PageCommand::Load { index: 0, .. }
        ));
        h.control(Transport::Stop);
        assert_eq!(commands(&log)[5].1, PageCommand::Stop);
    }

    #[test]
    fn volume_commands_are_absolute_and_clamped() {
        let (h, log) = hub();
        h.register("a", true);
        h.play("youtube", tracks(1));
        h.control(Transport::SetVolume { level: Some(50) });
        let r = h.control(Transport::VolumeUp);
        assert_eq!(r.say.unwrap().text, "Volume 60 percent.");
        h.control(Transport::SetVolume { level: Some(5) });
        h.control(Transport::VolumeDown);
        assert_eq!(h.snapshot().volume, 0);
        let c = commands(&log);
        assert!(c
            .iter()
            .any(|(_, c)| *c == PageCommand::SetVolume { level: 60 }));
        h.control(Transport::SetVolume { level: Some(200) });
        assert_eq!(h.snapshot().volume, 100);
        assert!(h
            .control(Transport::SetVolume { level: None })
            .say
            .unwrap()
            .text
            .contains("number"));
        assert_eq!(h.control(Transport::Mute).say.unwrap().text, "Muted.");
        assert!(h.snapshot().muted);
        h.control(Transport::Unmute);
        assert!(!h.snapshot().muted);
    }

    #[test]
    fn whats_playing_names_the_title_and_nothing_playing_is_honest() {
        let (h, _) = hub();
        assert_eq!(
            h.control(Transport::WhatsPlaying).say.unwrap().text,
            "Nothing is playing."
        );
        assert_eq!(
            h.control(Transport::Pause).say.unwrap().text,
            "Nothing is playing."
        );
        h.register("a", true);
        h.play("youtube", tracks(2));
        h.report(
            "a",
            Report::State {
                state: PlayerState::Playing,
                index: 1,
                title: Some("Reported Title".into()),
                volume: None,
                muted: None,
            },
        );
        assert_eq!(
            h.control(Transport::WhatsPlaying).say.unwrap().text,
            "Now playing Reported Title."
        );
    }

    #[test]
    fn resume_after_stop_reloads_the_item() {
        let (h, log) = hub();
        h.register("a", true);
        h.play("youtube", tracks(2));
        h.report("a", state(PlayerState::Playing, 1));
        h.control(Transport::Stop);
        h.report("a", state(PlayerState::Stopped, 1));
        log.lock().unwrap().clear();
        h.control(Transport::Resume);
        assert!(matches!(
            commands(&log)[0].1,
            PageCommand::Load {
                index: 1,
                autoplay: true,
                ..
            }
        ));
    }

    #[test]
    fn next_at_the_end_says_so() {
        let (h, _) = hub();
        h.register("a", true);
        h.play("youtube", tracks(1));
        assert_eq!(
            h.control(Transport::Next).say.unwrap().text,
            "That was the last item."
        );
    }

    #[test]
    fn ducking_is_sent_once_and_restored() {
        let (h, log) = hub();
        h.register("a", true);
        h.duck(true);
        h.duck(true);
        h.duck(false);
        let c = commands(&log);
        assert_eq!(c.len(), 2);
        assert_eq!(
            c[0].1,
            PageCommand::Duck {
                on: true,
                percent: 20
            }
        );
        assert_eq!(
            c[1].1,
            PageCommand::Duck {
                on: false,
                percent: 20
            }
        );
    }

    #[tokio::test]
    async fn waiting_for_a_page_returns_when_one_registers() {
        let (h, _) = hub();
        let h = Arc::new(h);
        let h2 = h.clone();
        let waiter = tokio::spawn(async move { h2.wait_for_page(Duration::from_secs(5)).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        h.register("a", true);
        assert!(waiter.await.unwrap());
        let (h, _) = hub();
        assert!(!h.wait_for_page(Duration::from_millis(50)).await);
    }
}

//! Coalesce routine notifications and retain each completion that needs confirmation.
use super::{Event, Source, State};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const MAX_QUEUE: usize = 32;

impl Event {
    fn same_turn(&self, other: &Self) -> bool {
        self.source == other.source
            && self.session_id == other.session_id
            && self.turn_id == other.turn_id
    }

    fn priority(&self) -> u8 {
        match self.state {
            State::WaitingApproval | State::WaitingQuestion => 3,
            State::Failed => 2,
            State::Completed => 1,
            _ => 0,
        }
    }

    fn waiting(&self) -> bool {
        matches!(self.state, State::WaitingApproval | State::WaitingQuestion)
    }

    pub fn requires_confirmation(&self) -> bool {
        self.needs_attention && self.state == State::Completed && self.source != Source::Hub
    }

    pub fn bubble(&self) -> String {
        let source = match self.source {
            Source::Codex => "Codex",
            Source::Dsh => "DSH",
            Source::Hub => "Hub",
        };
        let state = match self.state {
            State::Working => "执行中",
            State::WaitingApproval => "等待授权",
            State::WaitingQuestion => "等待回答",
            State::Completed if self.requires_confirmation() => "本轮已结束 · 待处理",
            State::Completed => "本轮已结束",
            State::Failed => "执行失败",
            State::Interrupted => "已中断",
            State::Resolved => "已处理",
        };
        if self.summary.is_empty() {
            format!("{source} · {state}")
        } else {
            format!("{source} · {state}\n{}", self.summary)
        }
    }
}

/// Display preferences stay on the client, independent of device credentials.
#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
pub struct BubbleTiming {
    pub task: u64,
    pub reminder: u64,
}

impl Default for BubbleTiming {
    fn default() -> Self {
        Self {
            task: 8,
            reminder: 10,
        }
    }
}
impl BubbleTiming {
    pub fn valid(&self) -> bool {
        [self.task, self.reminder]
            .iter()
            .all(|s| (3..=60).contains(s))
    }
}

#[derive(Default)]
pub struct Alerts {
    seen: VecDeque<String>,
    pending: VecDeque<Event>,
    active: Option<(Event, Instant)>,
    attention: Vec<Event>,
    attention_changed: bool,
    local_until: Option<Instant>,
    hide: bool,
    duration: BubbleTiming,
}

pub enum Change {
    Show(Event),
    ShowAttention(Vec<Event>),
    Hide,
    None,
}

impl Alerts {
    pub fn set_timing(&mut self, value: BubbleTiming) {
        if value.valid() {
            self.duration = value;
        }
    }

    pub fn timing(&self) -> BubbleTiming {
        self.duration
    }

    fn admit(&mut self, event: Event) {
        if self.pending.len() == MAX_QUEUE {
            let Some(index) = self
                .pending
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.priority())
                .and_then(|(i, e)| (e.priority() <= event.priority()).then_some(i))
            else {
                return;
            };
            self.pending.remove(index);
        }
        self.pending.push_back(event);
    }

    pub fn observe(&mut self, event: Event) {
        if self.seen.contains(&event.id)
            || self.attention.iter().any(|pinned| pinned.id == event.id)
        {
            return;
        }
        if self.seen.len() == 512 {
            self.seen.pop_front();
        }
        self.seen.push_back(event.id.clone());
        let dismiss = matches!(event.state, State::Resolved | State::Interrupted);
        let replace = |existing: &Event| {
            existing.same_turn(&event)
                && match event.state {
                    State::Resolved => existing.waiting(),
                    State::Working => existing.state == State::Working,
                    _ => true,
                }
        };
        // A delayed progress update cannot implicitly resolve a request.
        if event.state == State::Working
            && self
                .active
                .iter()
                .map(|(e, _)| e)
                .chain(self.pending.iter())
                .chain(self.attention.iter())
                .any(|e| e.same_turn(&event) && e.state != State::Working)
        {
            return;
        }
        self.pending.retain(|e| !replace(e));
        if let Some((e, _)) = &self.active {
            if replace(e) {
                self.active = None;
                self.hide = true;
            } else if !dismiss && event.priority() > e.priority() {
                if let Some((previous, _)) = self.active.take() {
                    if previous.state != State::Working {
                        self.admit(previous);
                    }
                }
            }
        }
        if event.requires_confirmation() {
            if let Some((previous, _)) = self.active.take() {
                if previous.state != State::Working {
                    self.admit(previous);
                }
            }
            self.attention.push(event);
            self.attention_changed = true;
        } else if !dismiss {
            self.admit(event);
        }
    }

    /// Reserve the local reminder window without changing the speech interval.
    pub fn local_reminder(&mut self, now: Instant) {
        if let Some((e, _)) = self.active.take() {
            if e.waiting() {
                self.admit(e);
            }
        }
        self.hide = false;
        self.local_until = Some(now + Duration::from_millis(self.duration.reminder * 1000 + 200));
    }

    pub fn attention(&self) -> &[Event] {
        &self.attention
    }

    pub fn acknowledge(&mut self, id: &str) -> bool {
        let Some(index) = self.attention.iter().position(|event| event.id == id) else {
            return false;
        };
        self.attention.remove(index);
        self.attention_changed = true;
        self.hide = self.attention.is_empty();
        true
    }

    pub fn disconnected(&mut self) {
        self.pending.clear();
        self.hide |= self.active.take().is_some();
    }

    pub fn clear(&mut self) {
        self.pending.clear();
        self.hide |= self.active.take().is_some() || !self.attention.is_empty();
        self.attention.clear();
        self.attention_changed = false;
    }

    pub fn advance(&mut self, now: Instant) -> Change {
        let local_visible = self.local_until.is_some_and(|until| now < until);
        if std::mem::take(&mut self.attention_changed) {
            if !self.attention.is_empty() || local_visible {
                self.hide = false;
                return Change::ShowAttention(self.attention.clone());
            }
        }
        if local_visible || !self.attention.is_empty()
            || self.active.as_ref().is_some_and(|(_, until)| now < *until) {
            return Change::None;
        }
        if let Some((previous, _)) = self.active.take() {
            if previous.waiting() {
                self.admit(previous);
            } else {
                self.hide = true;
            }
        }
        if self.pending.is_empty() {
            return if std::mem::take(&mut self.hide) {
                Change::Hide
            } else {
                Change::None
            };
        }
        // Stable order for equal priorities. Waiting items rotate, and cannot be displaced by progress.
        let index = self
            .pending
            .iter()
            .enumerate()
            .rev()
            .max_by_key(|(_, e)| e.priority())
            .unwrap()
            .0;
        let next = self.pending.remove(index).unwrap();
        let hold = match next.state {
            State::Working => 3,
            State::WaitingApproval | State::WaitingQuestion => 8,
            _ => self.duration.task,
        };
        self.active = Some((next.clone(), now + Duration::from_secs(hold)));
        self.hide = false;
        Change::Show(next)
    }
}

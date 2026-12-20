//! A single ordered, bounded queue for the active hierarchy. Only publication
//! and draining need the lock. Guest calls never run while the queue is locked.
use super::*;
use std::{collections::VecDeque, sync::Mutex};

const CAPACITY: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginAudioEvent {
    pub path: Vec<Id>,
    pub component: Id,
    pub command: api::audio::Command,
}

#[derive(Default)]
pub(crate) struct AudioQueue {
    path: Vec<Id>,
    events: Arc<Mutex<VecDeque<PluginAudioEvent>>>,
}

impl AudioQueue {
    pub(crate) fn at(&self, path: &[Id]) -> Self {
        Self {
            path: path.to_vec(),
            events: self.events.clone(),
        }
    }

    pub(crate) fn drain(&mut self) -> Vec<PluginAudioEvent> {
        self.events.lock().unwrap().drain(..).collect()
    }

    pub(crate) fn clear(&mut self) {
        self.events.lock().unwrap().clear();
    }

    pub(super) fn publish(&mut self, component: Id, state: &mut State, batch: AudioBatch) {
        let Some((latest, commands)) = batch else {
            return;
        };
        state.audio_seq = latest;
        let mut events = self.events.lock().unwrap();
        for command in commands {
            if events.len() == CAPACITY {
                events.pop_front();
            }
            events.push_back(PluginAudioEvent {
                path: self.path.clone(),
                component,
                command,
            });
        }
    }
}

pub(super) type AudioBatch = Option<(u64, Vec<api::audio::Command>)>;

impl State {
    pub(super) fn stage_audio(&mut self, next: &[u8]) -> Result<AudioBatch, String> {
        let vm = self.instance.as_mut().expect("valid plugin instance");
        if self.rebase_audio {
            // Restored, retained or muted history predates this presentation.
            // Learn its cursor without replaying those commands.
            self.audio_seq = vm.drain_audio(&self.state, 0)?.map_or(0, |(seq, _)| seq);
            self.rebase_audio = false;
        }
        vm.drain_audio(next, self.audio_seq)
    }

    pub(super) fn invalidate_audio(&mut self) {
        self.audio_seq = 0;
        self.rebase_audio = true;
    }
}

impl Simulator {
    pub fn drain_audio(&mut self) -> Vec<PluginAudioEvent> {
        self.audio_events.drain()
    }
}

//! Pinned Unicode pattern engine, with explicit memory and work admission.
use super::{RuntimeError, string_unicode::Meter};
use regex_automata::{
    Anchored, Input, MatchKind,
    hybrid::dfa::{Cache, DFA},
    nfa::thompson::{NFA, State},
};
use std::{mem::size_of, ops::Range};
mod compile;
mod pike;
mod template;
pub(super) use compile::{Issue, compile};
pub(super) use template::{Part, Replacement};

pub(super) const NONE: usize = usize::MAX;
pub(super) struct Work<'a, 'b> {
    pub memory: &'a mut Meter<'b>,
    pub used: &'a mut usize,
    pub maximum: usize,
}
impl Work<'_, '_> {
    pub fn ticks(&mut self, n: usize) -> Result<(), RuntimeError> {
        let next = self
            .used
            .checked_add(n)
            .ok_or_else(|| RuntimeError::budget("Pattern work", self.maximum as u64, None))?;
        if next > self.maximum {
            return Err(RuntimeError::budget(
                "Pattern work",
                self.maximum as u64,
                Some(next as u64),
            ));
        }
        self.memory.ticks(n)?;
        *self.used = next;
        Ok(())
    }
    pub fn poll(&self) -> Result<(), RuntimeError> {
        if self.memory.cancellation.is_some_and(|c| c.is_cancelled()) {
            Err(RuntimeError::TaskCancelled)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug)]
pub(super) struct Program {
    forward: DFA,
    reverse: DFA,
    pub names: Vec<Option<String>>,
    pub charge: usize,
}
impl Program {
    pub fn groups(&self) -> usize {
        self.names.len()
    }
    fn cache_scratch(&self) -> usize {
        [self.forward.get_nfa(), self.reverse.get_nfa()]
            .iter()
            .map(|nfa| 8 * 1_048_576 + 64 * nfa.states().len() + 65_536)
            .sum()
    }
    pub fn search_scratch(&self) -> usize {
        self.cache_scratch() + pike::Pike::scratch_size(self.forward.get_nfa())
    }
    pub fn searcher(&self, work: &mut Work<'_, '_>) -> Result<Searcher<'_>, RuntimeError> {
        let initial = work.memory.scratch;
        // Check the complete reservation before constructing either cache or Pike array.
        work.memory.reserve(self.search_scratch())?;
        work.memory.scratch = initial;
        work.memory.reserve(self.cache_scratch())?;
        let pike = pike::Pike::new(self.forward.get_nfa(), work)?;
        Ok(Searcher {
            program: self,
            forward: self.forward.create_cache(),
            reverse: self.reverse.create_cache(),
            pike,
        })
    }
}

pub(super) struct Searcher<'a> {
    program: &'a Program,
    forward: Cache,
    reverse: Cache,
    pike: pike::Pike<'a>,
}
impl Searcher<'_> {
    fn end(
        &mut self,
        hay: &[u8],
        start: usize,
        earliest: bool,
        work: &mut Work<'_, '_>,
    ) -> Result<Result<Option<usize>, ()>, RuntimeError> {
        self.forward.search_start(start);
        let dfa = &self.program.forward;
        let Ok(mut state) =
            dfa.start_state_forward(&mut self.forward, &Input::new(hay).range(start..))
        else {
            return Ok(Err(()));
        };
        let mut found = None;
        for (at, byte) in hay.iter().enumerate().skip(start) {
            work.ticks(1)?;
            self.forward.search_update(at + 1);
            let Ok(next) = dfa.next_state(&mut self.forward, state, *byte) else {
                return Ok(Err(()));
            };
            state = next;
            if state.is_match() {
                found = Some(at);
                if earliest {
                    return Ok(Ok(found));
                }
            } else if state.is_dead() {
                return Ok(Ok(found));
            } else if state.is_quit() {
                return Ok(Err(()));
            }
        }
        let Ok(state) = dfa.next_eoi_state(&mut self.forward, state) else {
            return Ok(Err(()));
        };
        if state.is_match() {
            found = Some(hay.len());
        }
        Ok(Ok(found))
    }
    fn start(
        &mut self,
        hay: &[u8],
        start: usize,
        end: usize,
        work: &mut Work<'_, '_>,
    ) -> Result<Result<usize, ()>, RuntimeError> {
        self.reverse.search_start(end);
        let dfa = &self.program.reverse;
        let input = Input::new(hay).range(start..end).anchored(Anchored::Yes);
        let Ok(mut state) = dfa.start_state_reverse(&mut self.reverse, &input) else {
            return Ok(Err(()));
        };
        let mut found = None;
        for at in (start..end).rev() {
            work.ticks(1)?;
            self.reverse.search_update(at);
            let Ok(next) = dfa.next_state(&mut self.reverse, state, hay[at]) else {
                return Ok(Err(()));
            };
            state = next;
            if state.is_match() {
                found = Some(at + 1);
            } else if state.is_dead() {
                break;
            } else if state.is_quit() {
                return Ok(Err(()));
            }
        }
        if !state.is_dead() {
            let next = if start > 0 {
                work.ticks(1)?;
                self.reverse.search_update(start - 1);
                dfa.next_state(&mut self.reverse, state, hay[start - 1])
            } else {
                dfa.next_eoi_state(&mut self.reverse, state)
            };
            let Ok(state) = next else {
                return Ok(Err(()));
            };
            if state.is_match() {
                found = Some(start);
            } else if state.is_quit() {
                return Ok(Err(()));
            }
        }
        Ok(found.ok_or(()))
    }
    /// Returned slots remain valid until this searcher performs its next search.
    pub fn find(
        &mut self,
        hay: &str,
        start: usize,
        captures: bool,
        work: &mut Work<'_, '_>,
    ) -> Result<Option<Range<usize>>, RuntimeError> {
        work.poll()?;
        if start > hay.len() || !hay.is_char_boundary(start) {
            return Err(RuntimeError::InvalidKind);
        }
        let bytes = hay.as_bytes();
        if let Ok(end) = self.end(bytes, start, false, work)? {
            let Some(end) = end else {
                return Ok(None);
            };
            if let Ok(begin) = self.start(bytes, start, end, work)? {
                if !captures || self.program.groups() == 1 {
                    self.pike.whole(begin, end);
                    return Ok(Some(begin..end));
                }
                let found = self.pike.search(bytes, begin, end, true, false, work)?;
                if found != Some(begin..end) {
                    return Err(RuntimeError::InvalidKind);
                }
                return Ok(found);
            }
        }
        self.pike
            .search(bytes, start, hay.len(), false, false, work)
    }
    pub fn has(&mut self, hay: &str, work: &mut Work<'_, '_>) -> Result<bool, RuntimeError> {
        work.poll()?;
        if let Ok(found) = self.end(hay.as_bytes(), 0, true, work)? {
            return Ok(found.is_some());
        }
        Ok(self
            .pike
            .search(hay.as_bytes(), 0, hay.len(), false, true, work)?
            .is_some())
    }
    pub fn slots(&self) -> &[usize] {
        &self.pike.answer
    }
}

pub(super) fn next(hay: &str, found: &Range<usize>) -> Option<usize> {
    if found.start != found.end {
        Some(found.end)
    } else {
        hay[found.end..]
            .chars()
            .next()
            .map(|c| found.end + c.len_utf8())
    }
}

#[cfg(test)]
mod tests;

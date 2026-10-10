use super::*;
struct Active {
    dense: Vec<u32>,
    sparse: Vec<u32>,
    len: usize,
    slots: Vec<usize>,
}
impl Active {
    fn new(states: usize, slots: usize, work: &mut Work<'_, '_>) -> Result<Self, RuntimeError> {
        let mut dense = work.memory.vector(states)?;
        dense.resize(states, 0);
        let mut sparse = work.memory.vector(states)?;
        sparse.resize(states, 0);
        let mut values = work.memory.vector(states * slots)?;
        values.resize(states * slots, NONE);
        Ok(Self {
            dense,
            sparse,
            len: 0,
            slots: values,
        })
    }
    fn insert(&mut self, id: usize) -> bool {
        let at = self.sparse[id] as usize;
        if at < self.len && self.dense[at] as usize == id {
            return false;
        }
        self.dense[self.len] = id as u32;
        self.sparse[id] = self.len as u32;
        self.len += 1;
        true
    }
}
enum Frame {
    Explore(usize),
    Restore(usize, usize),
}
pub(super) struct Pike<'a> {
    nfa: &'a NFA,
    curr: Active,
    next: Active,
    stack: Vec<Frame>,
    scratch: Vec<usize>,
    pub answer: Vec<usize>,
}
impl<'a> Pike<'a> {
    fn frames(nfa: &NFA) -> usize {
        1 + nfa
            .states()
            .iter()
            .map(|s| match s {
                State::Union { alternates } => alternates.len().saturating_sub(1),
                State::BinaryUnion { .. } | State::Capture { .. } => 1,
                _ => 0,
            })
            .sum::<usize>()
    }
    pub fn scratch_size(nfa: &NFA) -> usize {
        let states = nfa.states().len();
        let slots = nfa.group_info().slot_len();
        Self::frames(nfa) * size_of::<Frame>()
            + 4 * states * size_of::<u32>()
            + (2 * states * slots + 2 * slots) * size_of::<usize>()
    }

    pub fn new(nfa: &'a NFA, work: &mut Work<'_, '_>) -> Result<Self, RuntimeError> {
        let states = nfa.states().len();
        let slots = nfa.group_info().slot_len();
        let frames = Self::frames(nfa);
        let stack = work.memory.vector(frames)?;
        let curr = Active::new(states, slots, work)?;
        let next = Active::new(states, slots, work)?;
        let mut scratch = work.memory.vector(slots)?;
        scratch.resize(slots, NONE);
        let mut answer = work.memory.vector(slots)?;
        answer.resize(slots, NONE);
        Ok(Self {
            nfa,
            curr,
            next,
            stack,
            scratch,
            answer,
        })
    }
    pub fn whole(&mut self, start: usize, end: usize) {
        self.answer.fill(NONE);
        self.answer[0] = start;
        self.answer[1] = end;
    }
    fn closure(
        stack: &mut Vec<Frame>,
        nfa: &NFA,
        active: &mut Active,
        scratch: &mut [usize],
        hay: &[u8],
        initial: usize,
        at: usize,
    ) -> Result<(), RuntimeError> {
        let slots = scratch.len();
        stack.push(Frame::Explore(initial));
        while let Some(frame) = stack.pop() {
            let mut id = match frame {
                Frame::Explore(id) => id,
                Frame::Restore(slot, old) => {
                    scratch[slot] = old;
                    continue;
                }
            };
            loop {
                if !active.insert(id) {
                    break;
                }
                match &nfa.states()[id] {
                    State::Fail
                    | State::Match { .. }
                    | State::ByteRange { .. }
                    | State::Sparse(_)
                    | State::Dense(_) => {
                        active.slots[id * slots..(id + 1) * slots].copy_from_slice(scratch);
                        break;
                    }
                    State::Look { look, next } => {
                        if !nfa.look_matcher().matches(*look, hay, at) {
                            break;
                        }
                        id = next.as_usize();
                    }
                    State::Union { alternates } => {
                        let Some(first) = alternates.first() else {
                            break;
                        };
                        if stack.len() + alternates.len() - 1 > stack.capacity() {
                            return Err(RuntimeError::InvalidKind);
                        }
                        for alt in alternates[1..].iter().rev() {
                            stack.push(Frame::Explore(alt.as_usize()));
                        }
                        id = first.as_usize();
                    }
                    State::BinaryUnion { alt1, alt2 } => {
                        if stack.len() == stack.capacity() {
                            return Err(RuntimeError::InvalidKind);
                        }
                        stack.push(Frame::Explore(alt2.as_usize()));
                        id = alt1.as_usize();
                    }
                    State::Capture { next, slot, .. } => {
                        let slot = slot.as_usize();
                        if slot < slots {
                            if stack.len() == stack.capacity() {
                                return Err(RuntimeError::InvalidKind);
                            }
                            stack.push(Frame::Restore(slot, scratch[slot]));
                            scratch[slot] = at;
                        }
                        id = next.as_usize();
                    }
                }
            }
        }
        Ok(())
    }
    pub fn search(
        &mut self,
        hay: &[u8],
        start: usize,
        end: usize,
        anchored: bool,
        earliest: bool,
        work: &mut Work<'_, '_>,
    ) -> Result<Option<Range<usize>>, RuntimeError> {
        let nfa = self.nfa;
        let slots = self.scratch.len();
        self.curr.len = 0;
        self.next.len = 0;
        self.answer.fill(NONE);
        let mut found = None;
        for at in start..=end {
            if self.curr.len == 0 && (found.is_some() || anchored && at > start) {
                break;
            }
            if found.is_none() && (!anchored || at == start) {
                self.scratch.fill(NONE);
                Self::closure(
                    &mut self.stack,
                    nfa,
                    &mut self.curr,
                    &mut self.scratch,
                    hay,
                    nfa.start_anchored().as_usize(),
                    at,
                )?;
            }
            work.ticks(1 + self.curr.len)?;
            for i in 0..self.curr.len {
                let id = self.curr.dense[i] as usize;
                let to = match &nfa.states()[id] {
                    State::Match { .. } => {
                        // UTF-8 NFA empty matches must start and end at scalar boundaries.
                        let begin = self.curr.slots[id * slots];
                        if begin == NONE {
                            return Err(RuntimeError::InvalidKind);
                        }
                        if begin == at && at < hay.len() && hay[at] & 0xc0 == 0x80 {
                            continue;
                        }
                        self.answer
                            .copy_from_slice(&self.curr.slots[id * slots..(id + 1) * slots]);
                        found = Some(begin..at);
                        if earliest {
                            return Ok(found);
                        }
                        break;
                    }
                    State::ByteRange { trans } => {
                        if at < end && trans.matches_byte(hay[at]) {
                            Some(trans.next)
                        } else {
                            None
                        }
                    }
                    State::Sparse(t) => {
                        if at < end {
                            t.matches_byte(hay[at])
                        } else {
                            None
                        }
                    }
                    State::Dense(t) => {
                        if at < end {
                            t.matches_byte(hay[at])
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(to) = to {
                    self.scratch
                        .copy_from_slice(&self.curr.slots[id * slots..(id + 1) * slots]);
                    Self::closure(
                        &mut self.stack,
                        nfa,
                        &mut self.next,
                        &mut self.scratch,
                        hay,
                        to.as_usize(),
                        at + 1,
                    )?;
                }
            }
            std::mem::swap(&mut self.curr, &mut self.next);
            self.next.len = 0;
        }
        Ok(found)
    }
}

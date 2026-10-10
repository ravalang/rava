//! Bounded active-register roots for mutable managed graphs.
use super::*;
impl Runtime {
    pub fn live_enter(&mut self) -> Result<(), RuntimeError> {
        if !self.mutable_program() {
            return Ok(());
        }
        if self.live_frames.len() >= self.limits.frames {
            return Err(RuntimeError::budget(
                "resource root frames",
                self.limits.frames as u64,
                Some(self.live_frames.len() as u64 + 1),
            ));
        }
        self.revised_charge(0, 64)?;
        self.root_bytes += 64;
        self.charged_bytes += 64;
        self.live_frames.push(Default::default());
        Ok(())
    }
    pub fn live_set(&mut self, register: usize, value: u64, kind: u32) -> Result<(), RuntimeError> {
        if !self.mutable_program() {
            return Ok(());
        }
        if register >= 65536 {
            return Err(RuntimeError::budget(
                "resource root registers",
                65536,
                (register as u64).checked_add(1),
            ));
        }
        self.validate_value(value, kind)?;
        let added = records::managed(kind)
            && !self
                .live_frames
                .last()
                .ok_or(RuntimeError::MissingFrame)?
                .contains_key(&register);
        if added {
            self.revised_charge(0, 64)?;
            self.charged_bytes += 64;
            self.root_bytes += 64;
        }
        let roots = self
            .live_frames
            .last_mut()
            .ok_or(RuntimeError::MissingFrame)?;
        if records::managed(kind) {
            roots.insert(register, value);
        } else {
            if roots.remove(&register).is_some() {
                self.charged_bytes -= 64;
                self.root_bytes -= 64;
            }
        }
        Ok(())
    }
    pub fn live_exit(&mut self) -> Result<(), RuntimeError> {
        if self.mutable_program() {
            let old = self.live_frames.pop().ok_or(RuntimeError::MissingFrame)?;
            let charge = 64 + old.len() * 64;
            self.charged_bytes -= charge;
            self.root_bytes -= charge;
        }
        Ok(())
    }
    fn mutable_program(&self) -> bool {
        self.mutable
    }
    pub(super) fn active_reachable(&mut self) -> Result<BTreeSet<u64>, RuntimeError> {
        if !self.mutable_program() {
            return Ok(BTreeSet::new());
        }
        let count = self.live_frames.iter().map(|f| f.len()).sum::<usize>()
            + self.pending.len()
            + self.roots.len();
        self.revised_charge(0, count.saturating_mul(24))?;
        let roots = self
            .live_frames
            .iter()
            .flat_map(|f| f.values().copied())
            .chain(self.pending.iter().copied())
            .chain(self.roots.iter().copied())
            .collect::<Vec<_>>();
        self.reachable_roots(&roots, None)
    }
    pub(super) fn sweep_active(&mut self, extra: &BTreeSet<u64>) -> Result<(), RuntimeError> {
        if !self.mutable_program() {
            return Ok(());
        }
        let mut retained = self.active_reachable()?;
        retained.extend(extra);
        retained.extend(&self.pending);
        retained.extend(&self.roots);
        for i in 0..self.frames.len() {
            let owned = std::mem::take(&mut self.frames[i].owned);
            for handle in owned {
                if retained.contains(&handle) {
                    self.frames[i].owned.push(handle);
                } else {
                    self.release(handle)?;
                }
            }
        }
        Ok(())
    }
    pub(super) fn leaving_reachable(
        &mut self,
        result: u64,
        kind: u32,
        owner: u64,
    ) -> Result<BTreeSet<u64>, RuntimeError> {
        let mut retained = if records::managed(kind) {
            self.reachable(
                result,
                if self.mutable_program() {
                    None
                } else {
                    Some(owner)
                },
            )?
        } else {
            BTreeSet::new()
        };
        if self.mutable_program() {
            retained.extend(self.active_reachable()?);
        }
        Ok(retained)
    }
}

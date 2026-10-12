//! Retained bounded descriptor pulls; tokens are local to their granting host.
use super::*;
use std::io::Read;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamToken {
    host: u64,
    id: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PullIssue {
    Closed,
    Interrupted,
    Denied,
}
#[derive(Debug)]
pub(super) struct Input {
    grant: Grant,
    input: InputData,
    read: usize,
    maximum: usize,
    /// The read totals of the grant's lineage.
    totals: crate::ledger::Ledgers,
    closed: bool,
    ended: bool,
    read_fault: Option<usize>,
}
impl Input {
    /// The registry slot and generation of the grant the stream was opened under.
    pub(super) fn grant_slot(&self) -> (usize, u64) {
        (self.grant.index, self.grant.generation)
    }
}
#[derive(Debug)]
enum InputData {
    File(std::fs::File),
    Memory { data: Arc<Vec<u8>>, offset: usize },
}
impl Host {
    pub fn open_stream(&mut self, g: Grant, path: &str) -> Result<StreamToken, ReadIssue> {
        let path = self.scoped_whole(g, Kind::FileRead, files::Actions::READ, path)?;
        let allowance = self.read_allowance(g)?;
        let e = self
            .entry(g, Kind::FileRead)
            .map_err(|_| ReadIssue::Denied)?;
        let policy = e.request.file_policy.unwrap_or_default();
        // Legacy grants bound each stream by their maximum; launch policies by
        // `maximum_stream_bytes` when they set it, and by the read totals.
        let maximum = if policy.bounded_streams {
            e.request.maximum
        } else {
            policy
                .maximum_stream_bytes
                .map_or(usize::MAX, |n| usize::try_from(n).unwrap_or(usize::MAX))
        }
        .min(allowance);
        let totals = e.read_totals.clone();
        if self.streams.len() >= 256 {
            return Err(ReadIssue::TooLarge);
        }
        let input = match &e.storage {
            Storage::Real(root) => InputData::File(unix::open_stream(root, &path, maximum)?),
            Storage::Memory(files, root) => {
                let _namespace = self
                    .file_nodes
                    .lock()
                    .map_err(|_| ReadIssue::Other("memory-lock"))?;
                let root = files_memory::current(root).map_err(|_| ReadIssue::Missing)?;
                let files = files.lock().map_err(|_| ReadIssue::Other("memory-lock"))?;
                let data = files.get(&root.join(&path)).ok_or(ReadIssue::Missing)?;
                if data.len() > maximum {
                    return Err(ReadIssue::TooLarge);
                }
                InputData::Memory {
                    data: Arc::clone(data),
                    offset: 0,
                }
            }
            Storage::None => return Err(ReadIssue::Denied),
        };
        let id = self.next_stream;
        self.next_stream = self.next_stream.checked_add(1).ok_or(ReadIssue::TooLarge)?;
        self.streams.insert(
            id,
            Input {
                grant: g,
                input,
                read: 0,
                maximum,
                totals,
                closed: false,
                ended: false,
                read_fault: None,
            },
        );
        Ok(StreamToken { host: self.id, id })
    }
    pub fn next(&mut self, t: StreamToken) -> Result<Option<Vec<u8>>, PullIssue> {
        self.next_bounded(t, 8192)
    }
    /// Limits the allocation before reading; a zero allowance interrupts the stream.
    pub fn next_bounded(
        &mut self,
        t: StreamToken,
        maximum: usize,
    ) -> Result<Option<Vec<u8>>, PullIssue> {
        if t.host != self.id {
            return Err(PullIssue::Denied);
        }
        let input = self.streams.get(&t.id).ok_or(PullIssue::Closed)?;
        self.entry(input.grant, Kind::FileRead)
            .map_err(|_| PullIssue::Denied)?;
        if input.closed {
            return Err(PullIssue::Closed);
        }
        if input.ended {
            return Ok(None);
        }
        let fault = if matches!(self.fault, Some(Fault::ReadAfter(_))) {
            self.fault.take()
        } else {
            None
        };
        let input = self.streams.get_mut(&t.id).ok_or(PullIssue::Closed)?;
        if let Some(Fault::ReadAfter(n)) = fault {
            input.read_fault = Some(n);
        }
        if let Some(n) = input.read_fault
            && input.read >= n
        {
            input.closed = true;
            return Err(PullIssue::Interrupted);
        }
        // The read totals are reserved before reading; the reservation returns what is not
        // delivered. When a total is what limits this read, one byte more is read to tell a
        // stream that ends there from one that goes past it.
        let per_stream = input.maximum.saturating_sub(input.read);
        let wanted = maximum.min(8192).min(per_stream);
        let mut reservation = input.totals.reserve(wanted as u64);
        let reserved = usize::try_from(reservation.remaining()).unwrap_or(usize::MAX);
        let remaining = if reserved < wanted {
            reserved
        } else {
            per_stream
        };
        let length = maximum.min(8192).min(remaining.saturating_add(1));
        let mut buffer = Vec::new();
        if length == 0 || buffer.try_reserve_exact(length).is_err() {
            input.closed = true;
            return Err(PullIssue::Interrupted);
        }
        buffer.resize(length, 0);
        let count = match match &mut input.input {
            InputData::File(file) => file.read(&mut buffer),
            InputData::Memory { data, offset } => {
                let count = buffer.len().min(data.len().saturating_sub(*offset));
                buffer[..count].copy_from_slice(&data[*offset..*offset + count]);
                *offset += count;
                Ok(count)
            }
        } {
            Ok(count) => count,
            Err(_) => {
                input.closed = true;
                return Err(PullIssue::Interrupted);
            }
        };
        if count > remaining {
            input.closed = true;
            return Err(PullIssue::Interrupted);
        }
        reservation.commit(count as u64);
        if count == 0 {
            input.ended = true;
            return Ok(None);
        }
        input.read += count;
        buffer.truncate(count);
        if let Some(n) = input.read_fault
            && input.read > n
        {
            input.closed = true;
            return Err(PullIssue::Interrupted);
        }
        Ok(Some(buffer))
    }
    pub fn close_stream(&mut self, t: StreamToken) -> Result<(), PullIssue> {
        if t.host != self.id {
            return Err(PullIssue::Denied);
        }
        let input = self.streams.remove(&t.id).ok_or(PullIssue::Closed)?;
        let eligible = self.entry(input.grant, Kind::FileRead).is_ok();
        let closed = match input.input {
            InputData::File(file) => unix::close(file).is_ok(),
            InputData::Memory { .. } => true,
        };
        // A released grant gives its slot back once its last stream closes.
        if input.grant.index < self.entries.len() {
            self.reclaim_if_unused(input.grant.index);
        }
        if !eligible {
            return Err(PullIssue::Denied);
        }
        if !closed {
            return Err(PullIssue::Interrupted);
        }
        if self.fault == Some(Fault::Close) {
            self.fault = None;
            return Err(PullIssue::Interrupted);
        }
        Ok(())
    }
    pub fn close_memory_stream(&mut self) -> Result<(), PullIssue> {
        if self.fault == Some(Fault::Close) {
            self.fault = None;
            Err(PullIssue::Interrupted)
        } else {
            Ok(())
        }
    }
    pub fn external_close(&mut self, t: StreamToken) -> Result<(), crate::HostError> {
        if !self.test || t.host != self.id {
            return Err(crate::HostError::state(
                "externally close stream",
                "the stream does not belong to this test host",
                "Use the memory test host that opened this stream.",
            ));
        }
        self.streams
            .get_mut(&t.id)
            .ok_or_else(|| {
                crate::HostError::internal(
                    "externally close stream",
                    "The stream is not registered with this host.",
                )
            })?
            .closed = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opening_memory_files_shares_the_owned_buffer() {
        let mut host = Host::memory();
        let grant = host
            .grant(Request {
                file_policy: None,
                provider: None,
                name: "input".into(),
                kind: Kind::FileRead,
                root: None,
                maximum: 1024 * 1024,
                persistence: Persistence::Written,
            })
            .unwrap();
        host.seed(grant, "input", vec![7; 1024 * 1024]).unwrap();
        let snapshot = Arc::clone(
            host.files
                .lock()
                .unwrap()
                .get(&PathBuf::from("input"))
                .unwrap(),
        );
        let token = host.open_stream(grant, "input").unwrap();
        assert_eq!(Arc::strong_count(&snapshot), 3);
        assert_eq!(host.next_bounded(token, 17).unwrap().unwrap(), vec![7; 17]);
        host.close_stream(token).unwrap();
        assert_eq!(Arc::strong_count(&snapshot), 2);
    }
}
